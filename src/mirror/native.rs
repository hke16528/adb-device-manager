use std::fs::File;
use std::io::{Read, Seek};
use std::mem::{ManuallyDrop, size_of};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
	ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::{
	PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::JobObjects::{
	AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
	JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
	JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::HiDpi::{
	DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::SHStrDupW;
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GetClientRect, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
	IsWindowVisible, IsZoomed, PostMessageW, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
	SetWindowPos, WM_CLOSE,
};
use windows::core::{BOOL, PCWSTR};

use crate::APP_USER_MODEL_ID;
use crate::inventory::DeviceKey;

use super::hotkey::Registration as HotkeyRegistration;
use super::screen_keyboard::Session as ScreenKeyboardSession;
use super::{LanguageShortcut, Launch, Placement, Update};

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
	taskbar_window: Option<(HWND, bool)>,
	restore: Option<Placement>,
	restore_attempts: u8,
	last_sample: Option<(Placement, Instant)>,
	last_saved: Option<Placement>,
	language_shortcut: LanguageShortcut,
	hotkey: Option<HotkeyRegistration>,
	hotkey_failed: bool,
	screen_keyboard_device: Option<(PathBuf, String)>,
	screen_keyboard: Option<ScreenKeyboardSession>,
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

		let device = (launch.adb_path.clone(), launch.serial.clone());
		let mut process = Self::spawn(launch, command, Some(diagnostics))?;
		process.screen_keyboard_device = Some(device);

		Ok(process)
	}

	fn command(launch: &Launch) -> Command {
		let mut command = Command::new(&launch.executable);
		command
			.args(launch.args())
			.env("ADB", &launch.adb_path)
			.stdin(Stdio::null())
			.creation_flags(CREATE_NO_WINDOW);

		let server = launch.executable.with_file_name("scrcpy-server");

		if server.is_file() {
			command.env("SCRCPY_SERVER_PATH", server);
		}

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
			taskbar_window: None,
			restore: launch.placement.filter(|placement| placement.valid()),
			restore_attempts: 0,
			last_sample: None,
			last_saved: launch.placement,
			language_shortcut: launch.language_shortcut,
			hotkey: None,
			hotkey_failed: false,
			screen_keyboard_device: None,
			screen_keyboard: None,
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
		self.stop_screen_keyboard();
		self.clear_taskbar_group();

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
			self.update_taskbar_group(window);

			if !self.announced {
				self.announced = true;

				if updates.send(Update::Started(self.key.clone())).is_err() {
					return false;
				}
			}

			self.update_hotkey(window, updates);
			self.update_screen_keyboard(Some(window), updates);
			self.track_window(window, now, updates);
		} else if !self.announced && now >= self.startup_deadline {
			return self.finished(
				updates,
				Some("scrcpy 미러링 창을 여는 시간이 초과되었습니다.".into()),
			);
		} else {
			self.hotkey = None;
			self.update_screen_keyboard(None, updates);
		}

		true
	}

	fn update_screen_keyboard(&mut self, window: Option<HWND>, updates: &Sender<Update>) {
		if let Some(session) = &self.screen_keyboard {
			session.bind(window);

			return;
		}

		if let Some(window) = window
			&& let Some((adb_path, serial)) = self.screen_keyboard_device.take()
		{
			match ScreenKeyboardSession::start(adb_path, serial, window, self.child.id(), updates) {
				Ok(session) => self.screen_keyboard = Some(session),
				Err(_) => drop(updates.send(Update::ScreenKeyboardUnavailable)),
			}
		}
	}

	fn stop_screen_keyboard(&self) -> bool {
		self.screen_keyboard.as_ref().is_none_or(|session| {
			session.stop();

			session.is_finished()
		})
	}

	fn update_taskbar_group(&mut self, window: HWND) {
		if self
			.taskbar_window
			.is_some_and(|(current, _)| current == window)
		{
			return;
		}

		self.clear_taskbar_group();

		let grouped = match set_window_taskbar_group(window, self.child.id(), true) {
			Ok(grouped) => grouped,
			Err(error) => {
				eprintln!("scrcpy 창의 작업 표시줄 ID를 지정할 수 없습니다. {error}");

				false
			}
		};

		self.taskbar_window = Some((window, grouped));
	}

	fn clear_taskbar_group(&mut self) {
		if let Some((window, true)) = self.taskbar_window.take()
			&& let Err(error) = set_window_taskbar_group(window, self.child.id(), false)
		{
			eprintln!("scrcpy 창의 작업 표시줄 ID를 해제할 수 없습니다. {error}");
		}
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

		match HotkeyRegistration::new(window, pid, self.language_shortcut, updates) {
			Ok(hotkey) => self.hotkey = Some(hotkey),
			Err(error) => {
				self.hotkey_failed = true;
				let message = format!(
					"{error} 미러링 창에서 {}를 사용하세요.",
					self.language_shortcut.label(),
				);
				drop(updates.send(Update::HotkeyUnavailable(message)));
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
		if !self.stop_screen_keyboard() {
			return true;
		}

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
		self.stop_screen_keyboard();
		self.clear_taskbar_group();

		if !matches!(self.child.try_wait(), Ok(Some(_))) {
			drop(self.child.kill());
			drop(self.child.wait());
		}
	}
}

fn set_window_taskbar_group(window: HWND, pid: u32, grouped: bool) -> windows::core::Result<bool> {
	let mut owner = 0;
	// PID를 기록할 공간은 유효하며 이미 닫혔거나 다른 프로세스가 소유한 창은 건너뛴다.
	if unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) } == 0 || owner != pid {
		return Ok(false);
	}

	let value = if grouped {
		// ID는 NUL로 끝나는 정적 UTF-16 문자열이며 복제본은 PROPVARIANT가 해제한다.
		let string = unsafe { SHStrDupW(APP_USER_MODEL_ID)? };

		PROPVARIANT {
			Anonymous: PROPVARIANT_0 {
				Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
					vt: VT_LPWSTR,
					Anonymous: PROPVARIANT_0_0_0 { pwszVal: string },
					..Default::default()
				}),
			},
		}
	} else {
		PROPVARIANT::default()
	};

	// 현재 스레드에서 COM을 초기화하고 이 함수에서 속성 저장소를 해제한 뒤 초기화를 정리한다.
	unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };

	// 확인된 PID가 소유한 창에만 값을 쓴다. 창 속성은 SetValue에서 즉시 반영된다.
	let result = unsafe {
		SHGetPropertyStoreForWindow::<IPropertyStore>(window).and_then(|store| {
			let owner_thread = GetWindowThreadProcessId(window, Some(&mut owner));

			if owner_thread == 0 || owner != pid {
				return Ok(false);
			}

			store.SetValue(&PKEY_AppUserModel_ID, &value)?;

			Ok(true)
		})
	};

	// 앞에서 성공한 초기화 호출과 대응하며 속성 저장소는 이미 해제됐다.
	unsafe { CoUninitialize() };

	result
}

pub(super) fn create_job() -> windows::core::Result<OwnedHandle> {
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
	use std::ffi::OsStr;
	use std::fs::{self, File};
	use std::io::{BufRead, BufReader, pipe};
	use std::process::{Command, Stdio};
	use std::sync::mpsc;
	use std::thread;
	use std::time::{Duration, Instant};

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
	use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToString};
	use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
	use windows::Win32::UI::Shell::PropertiesSystem::{
		IPropertyStore, SHGetPropertyStoreForWindow,
	};
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, MSG, SW_SHOWNOACTIVATE,
		SetForegroundWindow, ShowWindow, WM_CLOSE, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
	};
	use windows::core::{PCWSTR, w};

	use crate::APP_USER_MODEL_ID;
	use crate::adb::{Adb, DeviceState};
	use crate::inventory::DeviceKey;
	use crate::mirror::{LanguageShortcut, Launch, Placement, Update};
	use crate::tool_path::resolve_executable;

	use super::{Process, find_window, read_placement, set_window_taskbar_group};

	const TEST_WINDOW_TITLE: &str = "ADB_DEVICE_MANAGER_TEST_TASKBAR_WINDOW_TITLE";

	#[test]
	fn sets_the_selected_adb_and_adjacent_scrcpy_server_as_absolute_paths() {
		let directory = tempfile::tempdir().unwrap();
		let tools = directory.path().join("설치 도구");
		fs::create_dir(&tools).unwrap();

		let server = tools.join("scrcpy-server");
		File::create(&server).unwrap();

		let launch = Launch {
			key: DeviceKey::Usb("usb-1".into()),
			serial: "usb-1".into(),
			title: "기기 미러링".into(),
			adb_path: directory.path().join("별도 ADB").join("adb.exe"),
			executable: tools.join("scrcpy.exe"),
			always_on_top: false,
			placement: None,
			language_shortcut: LanguageShortcut::default(),
		};
		let command = Process::command(&launch);

		assert_eq!(command.get_program(), launch.executable.as_os_str());
		assert!(command.get_envs().any(|(key, value)| {
			key == OsStr::new("ADB") && value == Some(launch.adb_path.as_os_str())
		}));
		assert!(command.get_envs().any(|(key, value)| {
			key == OsStr::new("SCRCPY_SERVER_PATH") && value == Some(server.as_os_str())
		}));
	}

	#[test]
	#[ignore = "Windows 데스크톱에서 검증 전용 자식 프로세스의 창을 열어야 함"]
	fn groups_owned_window_on_taskbar() {
		let executable = env::current_exe().unwrap();
		let title = format!("작업 표시줄 검증 {}", std::process::id());
		let (_, fixture) = concat!(module_path!(), "::taskbar_window_fixture")
			.split_once("::")
			.unwrap();

		let mut command = Command::new(&executable);
		command
			.args(["--ignored", "--exact", fixture])
			.env(TEST_WINDOW_TITLE, &title);

		let launch = Launch {
			key: DeviceKey::Usb("taskbar-test".into()),
			serial: "taskbar-test".into(),
			title,
			adb_path: Default::default(),
			executable,
			always_on_top: false,
			placement: None,
			language_shortcut: LanguageShortcut::default(),
		};
		let mut process = Process::spawn(launch, command, None).unwrap();
		let pid = process.child.id();
		let deadline = Instant::now() + Duration::from_secs(5);
		let window = loop {
			if let Some(window) = find_window(pid, &process.title) {
				break window;
			}

			assert!(Instant::now() < deadline, "검증 창을 열지 못했습니다.");
			thread::sleep(Duration::from_millis(20));
		};

		assert!(!set_window_taskbar_group(window, std::process::id(), true).unwrap());
		assert!(read_test_window_app_id(window).is_empty());

		process.update_taskbar_group(window);

		let mut id = [0; 128];
		let property = read_test_window_app_id(window);
		// 조회에 성공한 속성값을 초기화된 UTF-16 버퍼로 복사한다.
		unsafe { PropVariantToString(&property, &mut id) }.unwrap();
		let length = id.iter().position(|&code_unit| code_unit == 0).unwrap();

		// APP_USER_MODEL_ID는 정적이며 끝에 NUL이 있다.
		assert_eq!(&id[..length], unsafe { APP_USER_MODEL_ID.as_wide() });

		process.clear_taskbar_group();

		assert!(read_test_window_app_id(window).is_empty());
		process.close();
	}

	#[test]
	#[ignore = "작업 표시줄 검증에서 생성하는 자식 프로세스 전용"]
	fn taskbar_window_fixture() {
		let Ok(title) = env::var(TEST_WINDOW_TITLE) else {
			return;
		};
		let title: Vec<_> = title.encode_utf16().chain([0]).collect();

		// 시스템 STATIC 클래스로 검증 프로세스가 소유할 최상위 창을 만든다.
		let window = unsafe {
			CreateWindowExW(
				WS_EX_NOACTIVATE,
				w!("STATIC"),
				PCWSTR(title.as_ptr()),
				WS_OVERLAPPEDWINDOW,
				0,
				0,
				180,
				100,
				None,
				None,
				None,
				None,
			)
		}
		.unwrap();
		let mut message = MSG::default();

		// 이 스레드가 생성한 창을 활성화 없이 표시하고 해당 창의 메시지를 처리한다.
		unsafe {
			let _ = ShowWindow(window, SW_SHOWNOACTIVATE);

			while GetMessageW(&mut message, Some(window), 0, 0).0 > 0 {
				if message.message == WM_CLOSE {
					break;
				}

				DispatchMessageW(&message);
			}

			DestroyWindow(window).unwrap();
		}
	}

	fn read_test_window_app_id(window: HWND) -> PROPVARIANT {
		// 이 스레드에서 COM을 초기화하고 검증 창의 속성 저장소를 반환 전에 해제한다.
		unsafe {
			CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
			let property = SHGetPropertyStoreForWindow::<IPropertyStore>(window)
				.and_then(|store| store.GetValue(&PKEY_AppUserModel_ID));
			CoUninitialize();

			property.unwrap()
		}
	}

	#[test]
	#[ignore = "연결된 지정 기기와 scrcpy 실행 파일이 필요한 실기기 검증"]
	fn opens_tracks_and_closes_owned_scrcpy_window() {
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL")
			.expect("검증할 기기 serial 환경 변수가 필요합니다.");
		let adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_default();
		let scrcpy = env::var("ADB_DEVICE_MANAGER_TEST_SCRCPY_PATH").unwrap_or_default();
		let adb = Adb::new(&adb);
		let adb_path = adb
			.executable()
			.expect("ADB 실행 파일이 필요합니다.")
			.to_path_buf();
		let executable =
			resolve_executable(&scrcpy, "scrcpy").expect("scrcpy 실행 파일이 필요합니다.");
		let devices = adb.devices().expect("ADB 기기 목록 조회에 실패했습니다.");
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
		let launch = Launch {
			key: DeviceKey::Usb(serial.clone()),
			serial,
			title,
			adb_path,
			executable,
			always_on_top: false,
			placement: Some(placement),
			language_shortcut: LanguageShortcut::default(),
		};
		let command = Process::command(&launch);
		let mut process =
			Process::spawn(launch, command, None).expect("scrcpy 실행에 실패했습니다.");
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
		check_hangul_forwarding(LanguageShortcut::ShiftSpace);
	}

	#[test]
	#[ignore = "전경의 전용 scrcpy 창과 Gboard가 기본 입력기인 지정 기기가 필요한 검증"]
	fn forwards_hangul_to_scrcpy_as_ctrl_space() {
		check_hangul_forwarding(LanguageShortcut::CtrlSpace);
	}

	fn check_hangul_forwarding(expected: LanguageShortcut) {
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL")
			.expect("검증할 기기 serial 환경 변수가 필요합니다.");
		let adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_default();
		let scrcpy = env::var("ADB_DEVICE_MANAGER_TEST_SCRCPY_PATH").unwrap_or_default();
		let adb = Adb::new(&adb);
		let adb_path = adb
			.executable()
			.expect("ADB 실행 파일이 필요합니다.")
			.to_path_buf();
		let executable =
			resolve_executable(&scrcpy, "scrcpy").expect("scrcpy 실행 파일이 필요합니다.");
		let devices = adb.devices().expect("ADB 기기 목록 조회에 실패했습니다.");
		assert!(
			devices
				.iter()
				.any(|device| device.serial == serial && device.state == DeviceState::Online)
		);
		let language_shortcut = adb.default_input_method(&serial).as_deref().map_or_else(
			LanguageShortcut::default,
			LanguageShortcut::from_input_method,
		);
		assert_eq!(
			language_shortcut, expected,
			"지정 기기의 기본 입력기를 확인해 주세요."
		);

		let launch = Launch {
			key: DeviceKey::Usb(serial.clone()),
			serial,
			title: "한영 키 검증 - 이 창을 클릭하세요".into(),
			adb_path,
			executable,
			always_on_top: true,
			placement: None,
			language_shortcut,
		};
		let (reader, writer) = pipe().expect("테스트 진단 파이프를 만들 수 없습니다.");
		let stderr = writer
			.try_clone()
			.expect("테스트 진단 파이프를 복제할 수 없습니다.");
		let (reports, received) = mpsc::channel();
		let capture = thread::spawn(move || {
			for line in BufReader::new(reader).lines().map_while(Result::ok) {
				if is_language_shortcut_report(&line, language_shortcut)
					&& reports.send(()).is_err()
				{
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
			"scrcpy에서 {} UHID 보고서 두 건을 확인하지 못했습니다.",
			language_shortcut.label(),
		);
	}

	#[test]
	#[ignore = "명시적으로 승인한 기기와 이미 열린 scrcpy 창에서만 화면 키보드 설정을 바꾸는 검증"]
	fn switches_screen_keyboard_for_an_explicit_scrcpy_window() {
		assert_eq!(
			env::var_os("ADB_DEVICE_MANAGER_TEST_SCREEN_KEYBOARD").as_deref(),
			Some(OsStr::new("allow-settings-change")),
			"선택한 기기의 화면 키보드 설정 변경을 명시적으로 허용해야 합니다."
		);
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL")
			.expect("검증을 승인한 기기의 serial 환경 변수가 필요합니다.");
		let pid = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_PID")
			.ok()
			.and_then(|value| value.parse::<u32>().ok())
			.filter(|pid| *pid != 0)
			.expect("기존 scrcpy 창의 프로세스 ID가 필요합니다.");
		let title: Vec<u16> = env::var("ADB_DEVICE_MANAGER_TEST_MIRROR_WINDOW_TITLE")
			.ok()
			.filter(|value| !value.is_empty())
			.expect("기존 scrcpy 창의 정확한 제목이 필요합니다.")
			.encode_utf16()
			.collect();
		let _target_process =
			open_scrcpy_for_test(pid).expect("기존 scrcpy 실행 파일을 확인할 수 없습니다.");
		let window = find_window(pid, &title).expect("지정한 프로세스에서만 테스트 창을 찾습니다.");

		let configured_adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_default();
		let adb = Adb::new(&configured_adb);
		let adb_path = adb
			.executable()
			.expect("ADB 실행 파일이 필요합니다.")
			.to_path_buf();
		let devices = adb
			.devices()
			.expect("지정 기기의 ADB 연결 상태를 확인하지 못했습니다.");

		assert!(
			devices
				.iter()
				.any(|device| device.serial == serial && device.state == DeviceState::Online),
			"지정 기기가 연결되어 있어야 합니다."
		);

		let user = adb
			.device_command(&serial, &["shell", "am", "get-current-user"])
			.ok()
			.map(|value| value.trim().to_owned())
			.filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
			.expect("현재 Android 사용자를 확인할 수 없습니다.");
		let read_setting = || {
			adb.device_command(
				&serial,
				&[
					"shell",
					"settings",
					"--user",
					&user,
					"get",
					"secure",
					"show_ime_with_hard_keyboard",
				],
			)
			.ok()
			.map(|value| value.trim().to_owned())
			.filter(|value| matches!(value.as_str(), "0" | "1" | "null"))
		};
		let original = read_setting().expect("화면 키보드 설정의 원래 값을 읽지 못했습니다.");
		let (updates, received) = mpsc::channel();
		let keyboard =
			super::ScreenKeyboardSession::start(adb_path, serial.clone(), window, pid, &updates)
				.expect("화면 키보드 전환을 시작하지 못했습니다.");

		let result = (|| {
			let deadline = Instant::now() + Duration::from_secs(90);
			let wait_for = |expected: &str| {
				while Instant::now() < deadline {
					if keyboard.is_finished() {
						return Err("화면 키보드 전환 작업이 먼저 종료됐습니다.");
					}

					if read_setting().as_deref() == Some(expected) {
						return Ok(());
					}

					thread::sleep(Duration::from_millis(250));
				}

				Err("지정한 화면 키보드 상태로 바뀌지 않았습니다.")
			};

			wait_for("0")?;
			eprintln!("화면 키보드 숨김 설정을 확인했습니다. 이제 기기 화면을 직접 터치하세요.");
			wait_for("1")?;
			eprintln!(
				"기기 직접 터치 후 화면 키보드 표시 설정을 확인했습니다. 이제 PC의 미러링 창 안을 클릭하세요."
			);
			wait_for("0")?;
			eprintln!(
				"PC 클릭 후 다시 숨김 설정이 적용됐습니다. 12초 동안 미러링 창에서 입력을 확인하세요."
			);
			thread::sleep(Duration::from_secs(12));

			if keyboard.is_finished() || read_setting().as_deref() != Some("0") {
				return Err("12초 뒤 화면 키보드 숨김 설정이 유지되지 않았습니다.");
			}

			eprintln!(
				"12초 뒤에도 숨김 설정이 유지되는 것을 확인했습니다. 기기 설정을 복구합니다."
			);

			Ok::<_, &str>(())
		})();

		keyboard.stop();
		let stop_deadline = Instant::now() + Duration::from_secs(3);

		while !keyboard.is_finished() && Instant::now() < stop_deadline {
			thread::sleep(Duration::from_millis(20));
		}

		assert!(
			keyboard.is_finished(),
			"화면 키보드 작업이 정리되지 않았습니다."
		);
		assert!(
			read_setting().as_deref() == Some(original.as_str()),
			"화면 키보드 원래 설정이 복원되지 않았습니다."
		);
		eprintln!("화면 키보드 원래 설정을 확인했습니다.");
		assert!(
			!received
				.try_iter()
				.any(|update| matches!(update, Update::ScreenKeyboardUnavailable)),
			"화면 키보드 자동 전환 프로세스가 실패했습니다."
		);
		result.expect("화면 키보드 상태 전환 검증 실패");
	}

	fn open_scrcpy_for_test(pid: u32) -> Option<std::os::windows::io::OwnedHandle> {
		use std::os::windows::io::FromRawHandle;
		use std::path::Path;

		use windows::Win32::System::Threading::{
			OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
			QueryFullProcessImageNameW,
		};
		use windows::core::PWSTR;

		// 유효한 PID를 조회하고 성공하면 테스트가 소유하는 프로세스 핸들로 변환한다.
		let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;

		// OpenProcess가 넘긴 유효한 핸들의 소유권을 테스트로 이전한다.
		let process = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(handle.0) };
		let mut path = vec![0u16; 32_768];
		let mut len = u32::try_from(path.len()).ok()?;

		// 핸들을 유지하고 길이가 명시된 버퍼에 실행 파일 경로를 받는다.
		unsafe {
			QueryFullProcessImageNameW(
				handle,
				PROCESS_NAME_WIN32,
				PWSTR(path.as_mut_ptr()),
				&mut len,
			)
		}
		.ok()?;
		let path = String::from_utf16_lossy(path.get(..usize::try_from(len).ok()?)?);
		let name = Path::new(&path).file_name()?.to_str()?;

		name.eq_ignore_ascii_case("scrcpy.exe").then_some(process)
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

	fn is_language_shortcut_report(line: &str, shortcut: LanguageShortcut) -> bool {
		let Some((_, report)) = line
			.split_once("UHID input [")
			.and_then(|(_, data)| data.split_once(']'))
		else {
			return false;
		};
		let expected = match shortcut {
			LanguageShortcut::ShiftSpace => b"02002c0000000000",
			LanguageShortcut::CtrlSpace => b"01002c0000000000",
		};

		report
			.bytes()
			.filter(|byte| byte.is_ascii_hexdigit())
			.map(|byte| byte.to_ascii_lowercase())
			.eq(expected.iter().copied())
	}
}
