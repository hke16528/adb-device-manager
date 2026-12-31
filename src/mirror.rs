#[cfg(windows)]
mod hotkey;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod screen_keyboard;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::inventory::DeviceKey;

const WINDOW_POLL: Duration = Duration::from_millis(120);

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MirrorSettings {
	pub(crate) executable: String,
	pub(crate) always_on_top: bool,
	placements: Vec<SavedPlacement>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Placement {
	pub(crate) x: i32,
	pub(crate) y: i32,
	pub(crate) width: i32,
	pub(crate) height: i32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct SavedPlacement {
	key: DeviceKey,
	placement: Placement,
}

pub(crate) struct Launch {
	pub(crate) key: DeviceKey,
	pub(crate) serial: String,
	pub(crate) title: String,
	pub(crate) adb_path: PathBuf,
	pub(crate) executable: PathBuf,
	pub(crate) always_on_top: bool,
	pub(crate) placement: Option<Placement>,
	pub(crate) language_shortcut: LanguageShortcut,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum LanguageShortcut {
	#[default]
	ShiftSpace,
	CtrlSpace,
}

pub(crate) enum Update {
	Started(DeviceKey),
	Placement(DeviceKey, Placement),
	Closed(DeviceKey, Option<String>),
	#[cfg(windows)]
	HotkeyUnavailable(String),
	#[cfg(windows)]
	ScreenKeyboardUnavailable,
}

pub(crate) struct Controller {
	commands: Sender<Command>,
	pub(crate) updates: Receiver<Update>,
}

pub(crate) enum Command {
	Launch(Launch),
	Close(DeviceKey),
	Shutdown(async_channel::Sender<()>),
}

impl MirrorSettings {
	pub(crate) fn placement(&self, key: &DeviceKey) -> Option<Placement> {
		self.placements
			.iter()
			.find(|saved| saved.key == *key)
			.map(|saved| saved.placement)
	}

	pub(crate) fn remember(&mut self, key: DeviceKey, placement: Placement) -> bool {
		match self.placements.iter_mut().find(|saved| saved.key == key) {
			Some(saved) if saved.placement == placement => return false,
			Some(saved) => saved.placement = placement,
			None => self.placements.push(SavedPlacement { key, placement }),
		}

		true
	}
}

impl Placement {
	pub(crate) fn valid(self) -> bool {
		(80..=16_384).contains(&self.width) && (80..=16_384).contains(&self.height)
	}
}

impl Launch {
	fn args(&self) -> Vec<OsString> {
		let mut args = vec![
			"--serial".into(),
			self.serial.as_str().into(),
			"--keyboard=uhid".into(),
			format!("--window-title={}", self.title).into(),
		];

		if self.always_on_top {
			args.push("--always-on-top".into());
		}

		if let Some(placement) = self.placement.filter(|placement| placement.valid()) {
			args.push(format!("--window-width={}", placement.width).into());
			args.push(format!("--window-height={}", placement.height).into());
		}

		args
	}
}

impl LanguageShortcut {
	pub(crate) fn from_input_method(component: &str) -> Self {
		let Some(service) = component
			.trim()
			.strip_prefix("com.google.android.inputmethod.latin/")
		else {
			return Self::ShiftSpace;
		};
		let class = service.strip_prefix('.').unwrap_or(service);

		if class.split('.').all(|part| {
			let mut bytes = part.bytes();

			bytes
				.next()
				.is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$'))
				&& bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$'))
		}) {
			return Self::CtrlSpace;
		}

		Self::ShiftSpace
	}

	pub(crate) fn label(self) -> &'static str {
		match self {
			Self::ShiftSpace => "Shift+Space",
			Self::CtrlSpace => "Ctrl+Space",
		}
	}
}

impl Controller {
	pub(crate) fn start() -> std::io::Result<Self> {
		let (command_tx, command_rx) = mpsc::channel();
		let (update_tx, update_rx) = mpsc::channel();
		thread::Builder::new()
			.name("scrcpy-worker".into())
			.spawn(move || run(command_rx, update_tx))?;

		Ok(Self {
			commands: command_tx,
			updates: update_rx,
		})
	}

	pub(crate) fn sender(&self) -> Sender<Command> {
		self.commands.clone()
	}

	pub(crate) fn send(&self, command: Command) -> Result<(), String> {
		self.commands
			.send(command)
			.map_err(|_| "미러링 작업을 시작할 수 없습니다.".into())
	}
}

fn run(commands: Receiver<Command>, updates: Sender<Update>) {
	let mut processes = Vec::<native::Process>::new();

	loop {
		let command = if processes.is_empty() {
			commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
		} else {
			commands.recv_timeout(WINDOW_POLL)
		};

		match command {
			Ok(Command::Launch(launch)) => {
				let key = launch.key.clone();

				if processes.iter().any(|process| process.key() == &key) {
					continue;
				}

				match native::Process::start(launch) {
					Ok(process) => processes.push(process),
					Err(error) => {
						if updates.send(Update::Closed(key, Some(error))).is_err() {
							return;
						}
					}
				}
			}
			Ok(Command::Close(key)) => {
				if let Some(process) = processes.iter_mut().find(|process| process.key() == &key) {
					process.close();
				}
			}
			Ok(Command::Shutdown(done)) => {
				for process in &mut processes {
					process.close();
				}

				let deadline = Instant::now() + Duration::from_millis(110);

				while !processes.is_empty() && Instant::now() < deadline {
					processes.retain_mut(|process| process.poll(&updates));
					thread::sleep(Duration::from_millis(10));
				}

				processes.clear();
				let _ = done.send_blocking(());

				return;
			}
			Err(RecvTimeoutError::Timeout) => {}
			Err(RecvTimeoutError::Disconnected) => return,
		}

		processes.retain_mut(|process| process.poll(&updates));
	}
}

#[cfg(not(windows))]
mod native {
	use std::sync::mpsc::Sender;

	use super::{DeviceKey, Launch, Update};

	pub(super) enum Process {}

	impl Process {
		pub(super) fn start(_launch: Launch) -> Result<Self, String> {
			Err("이 운영체제의 미러링 창 제어는 지원하지 않습니다.".into())
		}

		pub(super) fn key(&self) -> &DeviceKey {
			match *self {}
		}

		pub(super) fn close(&mut self) {
			match *self {}
		}

		pub(super) fn poll(&mut self, _updates: &Sender<Update>) -> bool {
			match *self {}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{DeviceKey, LanguageShortcut, Launch, MirrorSettings, PathBuf, Placement};

	#[test]
	fn selects_ctrl_space_only_for_the_gboard_input_method() {
		for component in [
			"com.google.android.inputmethod.latin/.LatinIME",
			"com.google.android.inputmethod.latin/com.android.inputmethod.latin.LatinIME\r\n",
		] {
			assert_eq!(
				LanguageShortcut::from_input_method(component),
				LanguageShortcut::CtrlSpace
			);
		}

		for component in [
			"com.samsung.android.honeyboard/.service.HoneyBoardService",
			"com.example.other/.LatinIME",
			"com.google.android.inputmethod.latin.debug/.LatinIME",
			"com.google.android.inputmethod.latin",
			"com.google.android.inputmethod.latin/",
			"com.google.android.inputmethod.latin/.bad/service",
			"com.google.android.inputmethod.latin/.Broken..Service",
			"com.google.android.inputmethod.latin/.9Service",
			"com.google.android.inputmethod.latin/.Bad Service",
			"null",
			"",
		] {
			assert_eq!(
				LanguageShortcut::from_input_method(component),
				LanguageShortcut::ShiftSpace
			);
		}

		assert_eq!(LanguageShortcut::default().label(), "Shift+Space");
		assert_eq!(LanguageShortcut::CtrlSpace.label(), "Ctrl+Space");
	}

	#[test]
	fn starts_scrcpy_for_one_serial_with_uhid_and_default_clipboard() {
		let launch = Launch {
			key: DeviceKey::Usb("usb-1".into()),
			serial: "usb-1".into(),
			title: "기기 미러링".into(),
			adb_path: PathBuf::from("adb.exe"),
			executable: PathBuf::from("scrcpy.exe"),
			always_on_top: true,
			placement: Some(Placement {
				x: -200,
				y: 100,
				width: 500,
				height: 900,
			}),
			language_shortcut: LanguageShortcut::default(),
		};
		let args = launch.args();

		assert_eq!(
			args,
			[
				"--serial",
				"usb-1",
				"--keyboard=uhid",
				"--window-title=기기 미러링",
				"--always-on-top",
				"--window-width=500",
				"--window-height=900",
			]
		);
	}

	#[test]
	fn stores_client_placement_per_transport_key() {
		let mut settings = MirrorSettings::default();
		let first = DeviceKey::Usb("first".into());
		let second = DeviceKey::Usb("second".into());
		let placement = Placement {
			x: -200,
			y: 100,
			width: 500,
			height: 900,
		};

		assert!(settings.remember(first.clone(), placement));
		assert!(!settings.remember(first.clone(), placement));
		assert_eq!(settings.placement(&first), Some(placement));
		assert_eq!(settings.placement(&second), None);
	}
}
