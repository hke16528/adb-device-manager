use std::io::{self, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::JobObjects::AssignProcessToJobObject;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
	GA_ROOT, GetAncestor, GetClientRect, GetCursorPos, GetForegroundWindow,
	GetWindowThreadProcessId, WindowFromPoint,
};

use super::Update;
use super::native::create_job;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const INPUT_POLL: Duration = Duration::from_millis(8);
const RESTORE_TIMEOUT: Duration = Duration::from_secs(2);
const SCRIPT: &str = include_str!("screen_keyboard.sh");

pub(super) struct Session {
	control: Arc<Control>,
	worker: JoinHandle<()>,
}

struct Control {
	window: AtomicUsize,
	stopping: AtomicBool,
}

#[derive(Default)]
struct PcActivity {
	window: usize,
	foreground: bool,
	left_down: bool,
}

impl Session {
	pub(super) fn start(
		adb_path: PathBuf,
		serial: String,
		window: HWND,
		pid: u32,
		updates: &Sender<Update>,
	) -> io::Result<Self> {
		let control = Arc::new(Control {
			window: AtomicUsize::new(window.0 as usize),
			stopping: AtomicBool::new(false),
		});
		let worker_control = Arc::clone(&control);
		let updates = updates.clone();

		let worker = thread::Builder::new()
			.name("scrcpy-screen-keyboard".into())
			.spawn(move || {
				if !run(&adb_path, &serial, pid, &worker_control) {
					drop(updates.send(Update::ScreenKeyboardUnavailable));
				}
			})?;

		Ok(Self { control, worker })
	}

	pub(super) fn bind(&self, window: Option<HWND>) {
		self.control.window.store(
			window.map_or(0, |window| window.0 as usize),
			Ordering::Release,
		);
	}

	pub(super) fn stop(&self) {
		self.control.stopping.store(true, Ordering::Release);
	}

	pub(super) fn is_finished(&self) -> bool {
		self.worker.is_finished()
	}
}

impl Drop for Session {
	fn drop(&mut self) {
		self.stop();
	}
}

impl PcActivity {
	fn observe(
		&mut self,
		window: usize,
		foreground: bool,
		left_down: bool,
		in_client: bool,
	) -> bool {
		let gained_focus = foreground && (!self.foreground || self.window != window);
		let clicked = foreground && in_client && left_down && !self.left_down;

		self.window = window;
		self.foreground = foreground;
		self.left_down = foreground && left_down;

		gained_focus || clicked
	}
}

fn shell_command(adb_path: &Path, serial: &str) -> Command {
	let script = SCRIPT.replace("\r\n", "\n");
	let mut command = Command::new(adb_path);
	command
		.args(["-s", serial, "shell", "-T", &script])
		.stdin(Stdio::piped())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.creation_flags(CREATE_NO_WINDOW);

	command
}

fn run(adb_path: &Path, serial: &str, pid: u32, control: &Arc<Control>) -> bool {
	if control.stopping.load(Ordering::Acquire) {
		return true;
	}

	let Ok(job) = create_job() else {
		return false;
	};
	let Ok(mut child) = shell_command(adb_path, serial).spawn() else {
		return false;
	};

	// 두 핸들은 유효하다. 정상 종료는 파이프로 요청하고, 앱 강제 종료에는 Job이 ADB를 정리한다.
	if unsafe {
		AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
	}
	.is_err()
	{
		drop(child.stdin.take());
		wait_for_restore(&mut child);

		return false;
	}
	let Some(stdin) = child.stdin.take() else {
		return wait_for_restore(&mut child);
	};

	// 한 번의 전환 요청만 대기시켜 기기 응답이 지연돼도 오래된 PC 입력을 쌓지 않는다.
	let (events, pending) = mpsc::sync_channel(1);
	let writer_control = Arc::clone(control);
	let Ok(writer) = thread::Builder::new()
		.name("scrcpy-screen-keyboard-input".into())
		.spawn(move || write_commands(stdin, pending, &writer_control))
	else {
		wait_for_restore(&mut child);
		return false;
	};

	let mut activity = PcActivity::default();
	let result = loop {
		match child.try_wait() {
			Ok(Some(status)) => break Some(status.success()),
			Ok(None) => {}
			Err(_) => break None,
		}

		if control.stopping.load(Ordering::Acquire) || writer.is_finished() {
			break None;
		}

		let window = control.window.load(Ordering::Acquire);
		let (foreground, left_down, in_client) = observe_window(window, pid);

		// 큐가 이미 찼다면 대기 중인 요청과 합쳐 같은 PC 모드로 전환한다.
		if activity.observe(window, foreground, left_down, in_client)
			&& matches!(events.try_send(()), Err(TrySendError::Disconnected(_)))
		{
			break None;
		}

		thread::sleep(INPUT_POLL);
	};

	// 큐를 닫으면 쓰기 작업이 복구 명령을 전달하고 파이프를 닫는다.
	drop(events);

	let restored = result.unwrap_or_else(|| wait_for_restore(&mut child));

	if writer.is_finished() {
		drop(writer.join());
	}

	restored
}

fn write_commands(mut stdin: ChildStdin, pending: Receiver<()>, control: &Control) {
	while pending.recv().is_ok() && !control.stopping.load(Ordering::Acquire) {
		if stdin.write_all(b"pc\n").is_err() {
			return;
		}
	}

	drop(stdin.write_all(b"stop\n"));
}

fn wait_for_restore(child: &mut Child) -> bool {
	let deadline = Instant::now() + RESTORE_TIMEOUT;

	loop {
		match child.try_wait() {
			Ok(Some(status)) => return status.success(),
			Ok(None) if Instant::now() < deadline => thread::sleep(INPUT_POLL),
			_ => break,
		}
	}

	// 기기 연결이 끊겼거나 복구 응답이 없는 경우에도 로컬 ADB를 남기지 않는다.
	drop(child.kill());
	drop(child.try_wait());

	false
}

fn observe_window(window: usize, pid: u32) -> (bool, bool, bool) {
	let window = HWND(window as *mut _);
	let mut owner = 0;

	// 미러링 프로세스 소유의 전경 창을 확인한 경우에만 왼쪽 버튼 상태를 읽는다.
	unsafe {
		if window.0.is_null()
			|| GetForegroundWindow() != window
			|| GetWindowThreadProcessId(window, Some(&mut owner)) == 0
			|| owner != pid
		{
			return (false, false, false);
		}

		let left_down = GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0;

		(true, left_down, left_down && cursor_over_client(window))
	}
}

fn cursor_over_client(window: HWND) -> bool {
	let mut point = POINT::default();
	let mut client = RECT::default();

	// 유효한 Win32 구조체에만 쓰도록 하며 가려진 영역이나 제목 표시줄의 클릭을 제외한다.
	unsafe {
		GetCursorPos(&mut point).is_ok()
			&& GetAncestor(WindowFromPoint(point), GA_ROOT) == window
			&& ScreenToClient(window, &mut point).as_bool()
			&& GetClientRect(window, &mut client).is_ok()
			&& (client.left..client.right).contains(&point.x)
			&& (client.top..client.bottom).contains(&point.y)
	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::{PcActivity, shell_command};

	#[test]
	fn sends_pc_on_focus_and_new_client_click_without_repeating() {
		let mut activity = PcActivity::default();

		assert!(activity.observe(1, true, false, false));
		assert!(!activity.observe(1, true, false, false));
		assert!(activity.observe(1, true, true, true));
		assert!(!activity.observe(1, true, true, true));
		assert!(!activity.observe(1, true, false, false));
		assert!(activity.observe(1, true, true, true));
	}

	#[test]
	fn ignores_background_and_clicks_outside_client() {
		let mut activity = PcActivity::default();

		assert!(!activity.observe(1, false, true, true));
		assert!(activity.observe(1, true, false, false));
		assert!(!activity.observe(1, true, true, false));
		assert!(!activity.observe(1, true, true, true));
		assert!(!activity.observe(1, false, false, false));
		assert!(activity.observe(1, true, true, true));
		assert!(activity.observe(2, true, true, true));
	}

	#[test]
	fn sends_the_lf_script_as_one_argument_to_the_selected_device() {
		let command = shell_command(Path::new("adb.exe"), "selected-serial");
		let args: Vec<_> = command.get_args().collect();

		assert_eq!(args.len(), 5);
		assert_eq!(args[..4], ["-s", "selected-serial", "shell", "-T"]);
		assert!(!args[4].to_string_lossy().contains('\r'));
	}
}
