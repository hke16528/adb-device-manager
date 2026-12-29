use std::fs::File;
use std::io::{Read, Seek};
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
	ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};
use windows::Win32::System::JobObjects::{
	AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
	JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
	JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::UI::HiDpi::{
	DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GetClientRect, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
	IsWindowVisible, IsZoomed, PostMessageW, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
	SetWindowPos, WM_CLOSE,
};
use windows::core::{BOOL, PCWSTR};

use crate::inventory::DeviceKey;

use super::hotkey::Registration as HotkeyRegistration;
use super::{Launch, Placement, Update};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const START_TIMEOUT: Duration = Duration::from_secs(16);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(800);
const SAVE_DELAY: Duration = Duration::from_millis(450);

pub(super) struct Process {
	key: DeviceKey,
	child: Child,
	_job: OwnedHandle,
	diagnostics: Option<File>,
	title: Vec<u16>,
	startup_deadline: Instant,
	close_deadline: Option<Instant>,
	announced: bool,
	restore: Option<Placement>,
	restore_attempts: u8,
	last_sample: Option<(Placement, Instant)>,
	last_saved: Option<Placement>,
	hotkey: Option<HotkeyRegistration>,
	hotkey_failed: bool,
}

struct WindowSearch<'a> {
	pid: u32,
	title: &'a [u16],
	found: Option<HWND>,
}

impl Process {
	pub(super) fn start(launch: Launch) -> Result<Self, String> {
		let diagnostics = tempfile::tempfile()
			.map_err(|error| format!("미러링 진단 파일을 만들 수 없습니다. {error}"))?;
		let stderr = diagnostics
			.try_clone()
			.map_err(|error| format!("미러링 진단 파일을 열 수 없습니다. {error}"))?;
		let mut command = Self::command(&launch);
		command.stdout(Stdio::null()).stderr(stderr);

		Self::spawn(launch, command, Some(diagnostics))
	}

	fn command(launch: &Launch) -> Command {
		let mut command = Command::new(&launch.executable);
		command
			.args(launch.args())
			.env("ADB", &launch.adb_path)
			.stdin(Stdio::null())
			.creation_flags(CREATE_NO_WINDOW);

		command
	}

	fn spawn(
		launch: Launch,
		mut command: Command,
		diagnostics: Option<File>,
	) -> Result<Self, String> {
		let job = create_job().map_err(|error| {
			format!("미러링 프로세스의 종료 관리를 시작할 수 없습니다. {error}")
		})?;
		let mut child = command
			.spawn()
			.map_err(|error| format!("scrcpy를 실행할 수 없습니다. {error}"))?;

		// 두 핸들은 유효하며 Job은 이 scrcpy 프로세스의 수명 동안 유지된다.
		if let Err(error) = unsafe {
			AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
		} {
			drop(child.kill());
			drop(child.wait());

			return Err(format!(
				"미러링 프로세스의 종료 관리를 시작할 수 없습니다. {error}"
			));
		}

		// 미러링 전용 스레드에서만 실제 픽셀 좌표로 Win32 창을 조회한다.
		unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

		Ok(Self {
			key: launch.key,
			child,
			_job: job,
			diagnostics,
			title: launch.title.encode_utf16().collect(),
			startup_deadline: Instant::now() + START_TIMEOUT,
			close_deadline: None,
			announced: false,
			restore: launch.placement.filter(|placement| placement.valid()),
			restore_attempts: 0,
			last_sample: None,
			last_saved: launch.placement,
			hotkey: None,
			hotkey_failed: false,
		})
	}

	pub(super) fn key(&self) -> &DeviceKey {
		&self.key
	}

	pub(super) fn close(&mut self) {
		if self.close_deadline.is_some() {
			return;
		}

		self.hotkey = None;

		if let Some(window) = find_window(self.child.id(), &self.title) {
			if let Some(placement) = read_placement(window) {
				self.last_sample = Some((placement, Instant::now()));
			}

			// 직전에 확인한 scrcpy 소유 창에만 표준 닫기 메시지를 보낸다.
			drop(unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) });
		}

		self.close_deadline = Some(Instant::now() + CLOSE_TIMEOUT);
	}

	pub(super) fn poll(&mut self, updates: &Sender<Update>) -> bool {
		let now = Instant::now();
		let exit = match self.child.try_wait() {
			Ok(status) => status,
			Err(error) => {
				return self.finished(
					updates,
					Some(format!("미러링 상태를 확인할 수 없습니다. {error}")),
				);
			}
		};

		if let Some(status) = exit {
			let failed = !status.success() && self.close_deadline.is_none();
			let error = if failed {
				Some(self.exit_error())
			} else {
				None
			};

			return self.finished(updates, error);
		}

		if let Some(deadline) = self.close_deadline {
			self.flush_placement(updates);

			return now < deadline || self.finished(updates, None);
		}

		if let Some(window) = find_window(self.child.id(), &self.title) {
			if !self.announced {
				self.announced = true;

				if updates.send(Update::Started(self.key.clone())).is_err() {
					return false;
				}
			}

			self.update_hotkey(window, updates);
			self.track_window(window, now, updates);
		} else if !self.announced && now >= self.startup_deadline {
			return self.finished(
				updates,
				Some("scrcpy 미러링 창을 여는 시간이 초과되었습니다.".into()),
			);
		} else {
			self.hotkey = None;
		}

		true
	}

	fn update_hotkey(&mut self, window: HWND, updates: &Sender<Update>) {
		let pid = self.child.id();

		if self.hotkey_failed
			|| self
				.hotkey
				.as_ref()
				.is_some_and(|hotkey| hotkey.matches(window, pid))
		{
			return;
		}

		self.hotkey = None;

		match HotkeyRegistration::new(window, pid, updates) {
			Ok(hotkey) => self.hotkey = Some(hotkey),
			Err(error) => {
				self.hotkey_failed = true;
				drop(updates.send(Update::HotkeyUnavailable(error)));
			}
		}
	}

	fn track_window(&mut self, window: HWND, now: Instant, updates: &Sender<Update>) {
		let Some(actual) = read_placement(window) else {
			return;
		};

		if let Some(placement) = self.restore.take()
			&& self.restore_attempts < 2
			&& actual != placement
		{
			self.restore_attempts += 1;

			if restore_placement(window, actual, placement) {
				self.restore = Some(placement);
				return;
			}
		}

		match self.last_sample {
			Some((previous, since)) if previous == actual => {
				if now.duration_since(since) >= SAVE_DELAY {
					self.flush_placement(updates);
				}
			}
			_ => self.last_sample = Some((actual, now)),
		}
	}

	fn flush_placement(&mut self, updates: &Sender<Update>) {
		if let Some((placement, _)) = self.last_sample
			&& self.last_saved != Some(placement)
		{
			self.last_saved = Some(placement);
			drop(updates.send(Update::Placement(self.key.clone(), placement)));
		}
	}

	fn finished(&mut self, updates: &Sender<Update>, error: Option<String>) -> bool {
		self.flush_placement(updates);
		drop(updates.send(Update::Closed(self.key.clone(), error)));

		false
	}

	fn exit_error(&mut self) -> String {
		let mut output = Vec::new();

		if let Some(diagnostics) = self.diagnostics.as_mut()
			&& diagnostics
				.rewind()
				.and_then(|()| diagnostics.take(4096).read_to_end(&mut output))
				.is_ok()
		{
			let output = String::from_utf8_lossy(&output);

			if let Some(line) = output.lines().rev().find(|line| !line.trim().is_empty()) {
				return format!("scrcpy 미러링이 종료되었습니다. {line}");
			}
		}

		"scrcpy 미러링이 종료되었습니다. 실행 파일과 기기 연결 상태를 확인해 주세요.".into()
	}
}

impl Drop for Process {
	fn drop(&mut self) {
		self.hotkey = None;

		if !matches!(self.child.try_wait(), Ok(Some(_))) {
			drop(self.child.kill());
			drop(self.child.wait());
		}
	}
}

fn create_job() -> windows::core::Result<OwnedHandle> {
	// 이름 없는 Job은 이 앱의 scrcpy 프로세스만 직접 관리한다.
	let job = unsafe { CreateJobObjectW(None, PCWSTR::null())? };
	// CreateJobObjectW 성공 시 반환 핸들의 소유권이 호출자에게 이전된다.
	let handle = unsafe { OwnedHandle::from_raw_handle(job.0) };
	let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
	limits.BasicLimitInformation.LimitFlags =
		JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;

	// 자식 프로세스는 Job에 편입하지 않아 scrcpy가 사용하는 공유 ADB 서버를 종료하지 않는다.
	unsafe {
		SetInformationJobObject(
			job,
			JobObjectExtendedLimitInformation,
			(&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
			size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
		)?;
	}

	Ok(handle)
}

fn find_window(pid: u32, title: &[u16]) -> Option<HWND> {
	let mut search = WindowSearch {
		pid,
		title,
		found: None,
	};
	let context = (&mut search as *mut WindowSearch<'_>) as isize;

	// EnumWindows는 콜백을 동기 호출하므로 탐색 상태가 반환까지 유효하다.
	drop(unsafe { EnumWindows(Some(match_window), LPARAM(context)) });

	search.found
}

unsafe extern "system" fn match_window(window: HWND, context: LPARAM) -> BOOL {
	// context는 find_window가 EnumWindows에 준 가변 포인터이며 콜백 동안 유효하다.
	let search = unsafe { &mut *(context.0 as *mut WindowSearch<'_>) };
	let mut pid = 0;

	// 콜백 인자의 창 핸들과 초기화된 PID 저장 공간을 사용한다.
	let visible = unsafe {
		GetWindowThreadProcessId(window, Some(&mut pid));
		IsWindowVisible(window).as_bool()
	};

	if pid == search.pid && visible {
		let mut title = [0; 256];
		// GetWindowTextW는 지정한 버퍼 길이 이내에만 쓴다.
		let length = unsafe { GetWindowTextW(window, &mut title) };

		if usize::try_from(length)
			.ok()
			.and_then(|length| title.get(..length))
			== Some(search.title)
		{
			search.found = Some(window);
		}
	}

	BOOL(1)
}

fn read_placement(window: HWND) -> Option<Placement> {
	let mut client = RECT::default();
	let mut origin = POINT::default();

	// 구조체 저장 공간이 초기화되어 있으며 모든 호출의 결과를 검사한다.
	unsafe {
		if IsIconic(window).as_bool() || IsZoomed(window).as_bool() {
			return None;
		}

		GetClientRect(window, &mut client).ok()?;
		ClientToScreen(window, &mut origin).ok().ok()?;
	}

	let placement = Placement {
		x: origin.x,
		y: origin.y,
		width: client.right.saturating_sub(client.left),
		height: client.bottom.saturating_sub(client.top),
	};

	placement.valid().then_some(placement)
}

fn restore_placement(window: HWND, actual: Placement, requested: Placement) -> bool {
	let mut frame = RECT::default();

	// 직전에 찾은 scrcpy 창의 프레임 두께를 계산한다.
	if unsafe { GetWindowRect(window, &mut frame) }.is_err() {
		return false;
	}

	let left = actual.x.saturating_sub(frame.left);
	let top = actual.y.saturating_sub(frame.top);
	let border_width = frame
		.right
		.saturating_sub(frame.left)
		.saturating_sub(actual.width);
	let border_height = frame
		.bottom
		.saturating_sub(frame.top)
		.saturating_sub(actual.height);
	let requested_frame = RECT {
		left: requested.x.saturating_sub(left),
		top: requested.y.saturating_sub(top),
		right: requested
			.x
			.saturating_sub(left)
			.saturating_add(requested.width)
			.saturating_add(border_width),
		bottom: requested
			.y
			.saturating_sub(top)
			.saturating_add(requested.height)
			.saturating_add(border_height),
	};
	let mut monitor_info = MONITORINFO {
		cbSize: size_of::<MONITORINFO>() as u32,
		..Default::default()
	};

	// 저장한 모니터가 사라졌으면 현재 가장 가까운 모니터의 작업 영역을 사용한다.
	let work_area = unsafe {
		let monitor = MonitorFromRect(&requested_frame, MONITOR_DEFAULTTONEAREST);

		if !GetMonitorInfoW(monitor, &mut monitor_info).as_bool() {
			return false;
		}

		monitor_info.rcWork
	};
	let width = requested_frame
		.right
		.saturating_sub(requested_frame.left)
		.min(work_area.right.saturating_sub(work_area.left));
	let height = requested_frame
		.bottom
		.saturating_sub(requested_frame.top)
		.min(work_area.bottom.saturating_sub(work_area.top));
	let x = requested_frame
		.left
		.max(work_area.left)
		.min(work_area.right.saturating_sub(width));
	let y = requested_frame
		.top
		.max(work_area.top)
		.min(work_area.bottom.saturating_sub(height));

	// 대상은 PID와 제목을 검사한 scrcpy 창이며 활성화, 순서 및 소유자에 영향 주지 않는다.
	unsafe {
		SetWindowPos(
			window,
			None,
			x,
			y,
			width,
			height,
			SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
		)
	}
	.is_ok()
}

#[cfg(test)]
mod tests {
	use std::env;
	use std::io::{BufRead, BufReader, pipe};
	use std::process::Stdio;
	use std::sync::mpsc;
	use std::thread;
	use std::time::{Duration, Instant};

	use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

	use crate::adb::{Adb, DeviceState};
	use crate::inventory::DeviceKey;
	use crate::mirror::{Launch, Placement, Update, resolve_executable};

	use super::{Process, find_window, read_placement};

	#[test]
	#[ignore = "연결된 지정 기기와 scrcpy 실행 파일이 필요한 실기기 검증"]
	fn opens_tracks_and_closes_owned_scrcpy_window() {
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL")
			.expect("검증할 기기 serial 환경 변수가 필요합니다.");
		let adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_default();
		let scrcpy = env::var("ADB_DEVICE_MANAGER_TEST_SCRCPY_PATH").unwrap_or_default();
		let adb_path = resolve_executable(&adb, "adb").expect("ADB 실행 파일이 필요합니다.");
		let executable =
			resolve_executable(&scrcpy, "scrcpy").expect("scrcpy 실행 파일이 필요합니다.");
		let devices = Adb::new(adb_path.to_str().expect("ADB 경로를 읽을 수 없습니다."))
			.devices()
			.expect("ADB 기기 목록 조회에 실패했습니다.");
		assert!(
			devices
				.iter()
				.any(|device| device.serial == serial && device.state == DeviceState::Online)
		);

		let title = format!("ADB 기기 관리자 미러링 검증 {}", std::process::id());
		let placement = Placement {
			x: 90,
			y: 110,
			width: 345,
			height: 630,
		};
		let mut process = Process::start(Launch {
			key: DeviceKey::Usb(serial.clone()),
			serial,
			title,
			adb_path,
			executable,
			always_on_top: false,
			placement: Some(placement),
		})
		.expect("scrcpy 실행에 실패했습니다.");
		let pid = process.child.id();
		let (updates, received) = mpsc::channel();
		let until = Instant::now() + Duration::from_secs(14);

		while Instant::now() < until && (!process.announced || process.last_sample.is_none()) {
			assert!(process.poll(&updates), "미러링 창을 찾지 못했습니다.");
			thread::sleep(Duration::from_millis(120));
		}

		assert!(
			received
				.try_iter()
				.any(|event| matches!(event, Update::Started(_)))
		);
		let window =
			find_window(pid, &process.title).expect("scrcpy PID에 해당하는 창이 필요합니다.");
		let actual = read_placement(window).expect("클라이언트 영역을 읽지 못했습니다.");
		assert!(actual.valid());
		assert!(
			actual.x.abs_diff(placement.x) <= 20 && actual.y.abs_diff(placement.y) <= 20,
			"복원된 창 위치 {actual:?}"
		);

		process.close();
		let until = Instant::now() + Duration::from_millis(750);

		while Instant::now() < until
			&& process
				.child
				.try_wait()
				.expect("scrcpy 종료 상태 조회에 실패했습니다.")
				.is_none()
		{
			thread::sleep(Duration::from_millis(20));
		}

		assert!(
			process
				.child
				.try_wait()
				.expect("scrcpy 종료 상태 조회에 실패했습니다.")
				.is_some()
		);
		assert!(find_window(pid, &process.title).is_none());
	}

	#[test]
	#[ignore = "전경의 전용 scrcpy 창과 지정 기기가 필요한 한/영 입력 전달 검증"]
	fn forwards_hangul_to_scrcpy_as_shift_space() {
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL")
			.expect("검증할 기기 serial 환경 변수가 필요합니다.");
		let adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_default();
		let scrcpy = env::var("ADB_DEVICE_MANAGER_TEST_SCRCPY_PATH").unwrap_or_default();
		let adb_path = resolve_executable(&adb, "adb").expect("ADB 실행 파일이 필요합니다.");
		let executable =
			resolve_executable(&scrcpy, "scrcpy").expect("scrcpy 실행 파일이 필요합니다.");
		let devices = Adb::new(adb_path.to_str().expect("ADB 경로를 읽을 수 없습니다."))
			.devices()
			.expect("ADB 기기 목록 조회에 실패했습니다.");
		assert!(
			devices
				.iter()
				.any(|device| device.serial == serial && device.state == DeviceState::Online)
		);

		let launch = Launch {
			key: DeviceKey::Usb(serial.clone()),
			serial,
			title: "한영 키 검증 - 이 창을 클릭하세요".into(),
			adb_path,
			executable,
			always_on_top: true,
			placement: None,
		};
		let (reader, writer) = pipe().expect("테스트 진단 파이프를 만들 수 없습니다.");
		let stderr = writer
			.try_clone()
			.expect("테스트 진단 파이프를 복제할 수 없습니다.");
		let (reports, received) = mpsc::channel();
		let capture = thread::spawn(move || {
			for line in BufReader::new(reader).lines().map_while(Result::ok) {
				if is_shift_space_report(&line) && reports.send(()).is_err() {
					break;
				}
			}
		});
		let mut command = Process::command(&launch);
		command
			.arg("--verbosity=verbose")
			.stdout(Stdio::from(writer))
			.stderr(Stdio::from(stderr));
		let mut process =
			Process::spawn(launch, command, None).expect("테스트 scrcpy 실행에 실패했습니다.");
		let (updates, _events) = mpsc::channel();
		let deadline = Instant::now() + Duration::from_secs(12);

		while Instant::now() < deadline && process.hotkey.is_none() {
			assert!(
				process.poll(&updates),
				"테스트 미러링 창을 열지 못했습니다."
			);
			thread::sleep(Duration::from_millis(120));
		}

		let hotkey = process
			.hotkey
			.as_ref()
			.expect("테스트 창의 한/영 처리기가 열리지 않았습니다.");
		let window =
			find_window(process.child.id(), &process.title).expect("한영 키 검증 창이 필요합니다.");
		// 테스트가 시작한 전용 창에만 표준 Windows 포커스 요청을 한 번 보낸다.
		let _ = unsafe { SetForegroundWindow(window) };
		eprintln!("한영 키 검증 창을 클릭해 주세요. 최대 60초 대기합니다.");
		wait_for_test_key(hotkey);
		thread::sleep(Duration::from_millis(250));
		wait_for_test_key(hotkey);
		let first = received.recv_timeout(Duration::from_secs(2)).is_ok();
		let second = received.recv_timeout(Duration::from_secs(2)).is_ok();

		process.close();
		let deadline = Instant::now() + Duration::from_millis(800);

		while Instant::now() < deadline && process.poll(&updates) {
			thread::sleep(Duration::from_millis(20));
		}

		drop(process);
		capture
			.join()
			.expect("테스트 진단 파이프를 정리하지 못했습니다.");

		assert!(
			first && second,
			"scrcpy에서 Shift+Space UHID 보고서 두 건을 확인하지 못했습니다."
		);
	}

	fn wait_for_test_key(hotkey: &super::HotkeyRegistration) {
		let deadline = Instant::now() + Duration::from_secs(60);

		while Instant::now() < deadline {
			if hotkey
				.trigger_for_test()
				.expect("한영 테스트 키를 보내지 못했습니다.")
			{
				return;
			}

			thread::sleep(Duration::from_millis(50));
		}

		panic!("테스트 미러링 창을 전경에서 확인하지 못했습니다.");
	}

	fn is_shift_space_report(line: &str) -> bool {
		let Some((_, report)) = line
			.split_once("UHID input [")
			.and_then(|(_, data)| data.split_once(']'))
		else {
			return false;
		};

		report
			.bytes()
			.filter(|byte| byte.is_ascii_hexdigit())
			.map(|byte| byte.to_ascii_lowercase())
			.eq(b"02002c0000000000".iter().copied())
	}
}
