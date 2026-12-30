use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Weak};
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
	MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VIRTUAL_KEY, VK_HANGUL, VK_LCONTROL, VK_LSHIFT,
	VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
	EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, MSG,
	PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW, WINEVENT_OUTOFCONTEXT, WM_APP,
	WM_HOTKEY, WM_KEYDOWN, WM_KEYUP,
};

use super::{LanguageShortcut, Update};

const MAX_HOTKEY_ID: i32 = 0xbfff;
const WAKE_MESSAGE: u32 = WM_APP + 1;
const HOTKEY_UNAVAILABLE: &str = "한/영 키를 등록할 수 없습니다.";
static NEXT_HOTKEY_ID: AtomicI32 = AtomicI32::new(0);

thread_local! {
	static THREAD: RefCell<Weak<HotkeyThread>> = const { RefCell::new(Weak::new()) };
	static STATE: RefCell<Option<HotkeyState>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Target {
	window: usize,
	pid: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TrackedWindow {
	target: Target,
	shortcut: LanguageShortcut,
	hotkey_id: i32,
}

pub(super) struct Registration {
	thread: Arc<HotkeyThread>,
	window: TrackedWindow,
}

struct HotkeyThread {
	id: u32,
	commands: Sender<Action>,
}

enum Action {
	Track(TrackedWindow),
	Untrack(TrackedWindow),
	Shutdown,
}

struct HotkeyState {
	windows: Vec<TrackedWindow>,
	registered: Option<TrackedWindow>,
	failed: Option<TrackedWindow>,
	updates: Sender<Update>,
}

impl Registration {
	pub(super) fn new(
		window: HWND,
		pid: u32,
		shortcut: LanguageShortcut,
		updates: &Sender<Update>,
	) -> Result<Self, String> {
		let thread = THREAD.with(|slot| {
			if let Some(thread) = slot.borrow().upgrade() {
				return Ok(thread);
			}

			let thread = Arc::new(HotkeyThread::start(updates.clone())?);
			*slot.borrow_mut() = Arc::downgrade(&thread);

			Ok::<_, String>(thread)
		})?;
		// 전경 창이 바뀐 뒤 큐에 남은 키 메시지가 새 창으로 전달되지 않도록 창마다 ID를 사용한다.
		let hotkey_id = NEXT_HOTKEY_ID
			.fetch_add(1, Ordering::Relaxed)
			.rem_euclid(MAX_HOTKEY_ID)
			+ 1;
		let window = TrackedWindow {
			target: Target {
				window: window.0 as usize,
				pid,
			},
			shortcut,
			hotkey_id,
		};
		thread.send(Action::Track(window))?;

		Ok(Self { thread, window })
	}

	pub(super) fn matches(&self, window: HWND, pid: u32) -> bool {
		self.window.target
			== (Target {
				window: window.0 as usize,
				pid,
			})
	}

	#[cfg(test)]
	pub(super) fn trigger_for_test(&self) -> Result<bool, String> {
		if foreground() != Some(self.window.target) {
			return Ok(false);
		}

		let key = LPARAM(isize::try_from(u32::from(VK_HANGUL.0) << 16).unwrap_or_default());
		// 실제 키보드에는 입력을 주입하지 않고 전용 테스트 스레드의 메시지 큐만 사용한다.
		unsafe {
			PostThreadMessageW(
				self.thread.id,
				WM_HOTKEY,
				WPARAM(self.window.hotkey_id as usize),
				key,
			)
		}
		.map_err(|error| format!("한/영 테스트 메시지 전송 실패. {error}"))?;

		Ok(true)
	}
}

impl Drop for Registration {
	fn drop(&mut self) {
		drop(self.thread.send(Action::Untrack(self.window)));
	}
}

impl HotkeyThread {
	fn start(updates: Sender<Update>) -> Result<Self, String> {
		let (commands, pending) = mpsc::channel();
		let (ready, startup) = mpsc::sync_channel(1);
		thread::Builder::new()
			.name("scrcpy-focus".into())
			.spawn(move || {
				let mut message = MSG::default();

				// 스레드 메시지를 보내기 전에 Win32 메시지 큐를 생성한다.
				let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
				// 이 콜백은 포커스 변경 알림만 받고 다른 프로세스에 코드를 주입하지 않는다.
				let hook = unsafe {
					SetWinEventHook(
						EVENT_SYSTEM_FOREGROUND,
						EVENT_SYSTEM_FOREGROUND,
						None,
						Some(foreground_changed),
						0,
						0,
						WINEVENT_OUTOFCONTEXT,
					)
				};

				if hook.0.is_null() {
					return;
				}

				STATE.with(|state| {
					*state.borrow_mut() = Some(HotkeyState {
						windows: Vec::new(),
						registered: None,
						failed: None,
						updates,
					})
				});

				// 메시지 큐가 만들어진 현재 스레드의 ID를 전달한다.
				if ready.send(unsafe { GetCurrentThreadId() }).is_ok() {
					run(pending);
				}

				with_state(|state| state.unregister());
				// 현재 스레드가 등록했던 포커스 이벤트 구독을 해제한다.
				let _ = unsafe { UnhookWinEvent(hook) };
			})
			.map_err(|error| format!("한/영 키 처리 작업을 시작할 수 없습니다. {error}"))?;
		let id = startup
			.recv_timeout(std::time::Duration::from_secs(1))
			.map_err(|_| HOTKEY_UNAVAILABLE.to_owned())?;

		Ok(Self { id, commands })
	}

	fn send(&self, action: Action) -> Result<(), String> {
		self.commands
			.send(action)
			.map_err(|_| HOTKEY_UNAVAILABLE.to_owned())?;

		// 시작 시 확인한 전용 스레드의 메시지 큐를 깨워 등록 상태를 반영한다.
		unsafe { PostThreadMessageW(self.id, WAKE_MESSAGE, WPARAM(0), LPARAM(0)) }
			.map_err(|_| HOTKEY_UNAVAILABLE.to_owned())
	}
}

impl Drop for HotkeyThread {
	fn drop(&mut self) {
		drop(self.send(Action::Shutdown));
	}
}

impl HotkeyState {
	fn synchronize(&mut self) {
		let target = foreground().and_then(|target| {
			self.windows
				.iter()
				.find(|window| window.target == target)
				.copied()
		});

		if target == self.registered && self.failed.is_none()
			|| target.is_some() && target == self.failed
		{
			return;
		}

		self.unregister();
		self.failed = None;

		if let Some(target) = target {
			// 포커스가 앱이 연 미러링 창에 있을 때만 현재 스레드에서 등록한다.
			if unsafe {
				RegisterHotKey(None, target.hotkey_id, MOD_NOREPEAT, u32::from(VK_HANGUL.0))
			}
			.is_ok()
			{
				self.registered = Some(target);
			} else {
				self.failed = Some(target);
				let message = format!(
					"{HOTKEY_UNAVAILABLE} 미러링 창에서 {}를 사용하세요.",
					target.shortcut.label(),
				);
				drop(self.updates.send(Update::HotkeyUnavailable(message)));
			}
		}
	}

	fn unregister(&mut self) {
		if let Some(window) = self.registered.take() {
			// 등록한 스레드와 키 ID가 동일하다.
			drop(unsafe { UnregisterHotKey(None, window.hotkey_id) });
		}
	}

	fn forward(&mut self, hotkey_id: usize) {
		let Some(target) = self
			.registered
			.filter(|window| window.hotkey_id as usize == hotkey_id)
		else {
			return;
		};

		if foreground() != Some(target.target) || !self.windows.contains(&target) {
			self.synchronize();

			return;
		}

		let window = HWND(target.target.window as *mut core::ffi::c_void);

		for (message, key) in key_messages(target.shortcut) {
			let flags = if message == WM_KEYUP { -0x3fff_ffff } else { 1 };

			// 스캔 코드 0을 사용하면 SDL이 가상 키로 처리한다. 대상 창은 직전에 HWND와 PID를 함께 확인했다.
			if unsafe {
				PostMessageW(
					Some(window),
					message,
					WPARAM(usize::from(key.0)),
					LPARAM(flags),
				)
			}
			.is_err()
			{
				let message = format!(
					"미러링 창에 한/영 전환 입력을 전달하지 못했습니다. 미러링 창에서 {}를 사용하세요.",
					target.shortcut.label(),
				);
				drop(self.updates.send(Update::HotkeyUnavailable(message)));

				return;
			}
		}
	}
}

fn key_messages(shortcut: LanguageShortcut) -> [(u32, VIRTUAL_KEY); 4] {
	let modifier = match shortcut {
		LanguageShortcut::ShiftSpace => VK_LSHIFT,
		LanguageShortcut::CtrlSpace => VK_LCONTROL,
	};

	[
		(WM_KEYDOWN, modifier),
		(WM_KEYDOWN, VK_SPACE),
		(WM_KEYUP, VK_SPACE),
		(WM_KEYUP, modifier),
	]
}

fn run(commands: Receiver<Action>) {
	let mut message = MSG::default();

	// 스레드 전용 큐에서 Windows 단축키 및 제어 메시지만 받는다.
	while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
		if message.message == WAKE_MESSAGE {
			for action in commands.try_iter() {
				match action {
					Action::Track(target) => with_state(|state| state.windows.push(target)),
					Action::Untrack(target) => {
						with_state(|state| state.windows.retain(|window| *window != target))
					}
					Action::Shutdown => return,
				}
			}

			with_state(HotkeyState::synchronize);
		}

		if message.message == WM_HOTKEY
			&& ((message.lParam.0 >> 16) & 0xffff) == isize::from(VK_HANGUL.0 as i16)
		{
			with_state(|state| state.forward(message.wParam.0));
		}
	}
}

fn with_state(action: impl FnOnce(&mut HotkeyState)) {
	STATE.with(|slot| {
		if let Ok(mut state) = slot.try_borrow_mut()
			&& let Some(state) = &mut *state
		{
			action(state);
		}
	});
}

unsafe extern "system" fn foreground_changed(
	_: HWINEVENTHOOK,
	_: u32,
	_: HWND,
	_: i32,
	_: i32,
	_: u32,
	_: u32,
) {
	with_state(HotkeyState::synchronize);
}

fn foreground() -> Option<Target> {
	let mut pid = 0;

	// 전경 창과 그 창의 프로세스를 함께 확인한다. HWND는 조회 용도로만 사용한다.
	let window = unsafe { GetForegroundWindow() };
	let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };

	(!window.0.is_null() && thread != 0 && pid != 0).then_some(Target {
		window: window.0 as usize,
		pid,
	})
}

#[cfg(test)]
mod tests {
	use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LCONTROL, VK_LSHIFT, VK_SPACE};
	use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_KEYUP};

	use super::{LanguageShortcut, key_messages};

	#[test]
	fn sends_the_selected_modifier_before_and_after_space() {
		assert_eq!(
			key_messages(LanguageShortcut::ShiftSpace),
			[
				(WM_KEYDOWN, VK_LSHIFT),
				(WM_KEYDOWN, VK_SPACE),
				(WM_KEYUP, VK_SPACE),
				(WM_KEYUP, VK_LSHIFT),
			],
		);
		assert_eq!(
			key_messages(LanguageShortcut::CtrlSpace),
			[
				(WM_KEYDOWN, VK_LCONTROL),
				(WM_KEYDOWN, VK_SPACE),
				(WM_KEYUP, VK_SPACE),
				(WM_KEYUP, VK_LCONTROL),
			],
		);
	}
}
