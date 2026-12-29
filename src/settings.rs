use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::inventory::Registration;
use crate::mirror::MirrorSettings;
use crate::reverse::ReverseSettings;

const SETTINGS_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
	version: u32,
	pub(crate) adb_path: String,
	pub(crate) auto_reconnect: bool,
	pub(crate) devices: Vec<Registration>,
	pub(crate) mirror: MirrorSettings,
	pub(crate) reverse: ReverseSettings,
}

pub(crate) struct SettingsStore {
	path: PathBuf,
	_lock: File,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			version: SETTINGS_VERSION,
			adb_path: String::new(),
			auto_reconnect: true,
			devices: Vec::new(),
			mirror: MirrorSettings::default(),
			reverse: ReverseSettings::default(),
		}
	}
}

impl Settings {
	pub(crate) fn adb_executable(&self) -> &str {
		if self.adb_path.is_empty() {
			"adb"
		} else {
			&self.adb_path
		}
	}
}

impl SettingsStore {
	pub(crate) fn open() -> Result<(Self, Settings), String> {
		let directory = settings_directory().ok_or("설정 저장 폴더를 찾을 수 없습니다.")?;
		fs::create_dir_all(&directory).map_err(|error| format!("설정 폴더 생성 실패. {error}"))?;

		let lock = OpenOptions::new()
			.read(true)
			.write(true)
			.create(true)
			.truncate(false)
			.open(directory.join("settings.lock"))
			.map_err(|error| format!("설정 잠금 파일 열기 실패. {error}"))?;
		lock.try_lock()
			.map_err(|error| format!("설정 잠금 실패. {error}"))?;

		let store = Self {
			path: directory.join("settings.json"),
			_lock: lock,
		};
		let settings = store.load()?;

		Ok((store, settings))
	}

	pub(crate) fn save(&self, settings: &Settings) -> Result<(), String> {
		let directory = self
			.path
			.parent()
			.ok_or("설정 부모 폴더를 찾을 수 없습니다.")?;
		let mut file = tempfile::NamedTempFile::new_in(directory)
			.map_err(|error| format!("임시 설정 파일 생성 실패. {error}"))?;
		serde_json::to_writer_pretty(&mut file, settings)
			.map_err(|error| format!("설정 JSON 생성 실패. {error}"))?;
		file.write_all(b"\n")
			.and_then(|()| file.as_file().sync_all())
			.map_err(|error| format!("설정 파일 기록 실패. {error}"))?;
		file.persist(&self.path)
			.map_err(|error| format!("설정 파일 교체 실패. {}", error.error))?;

		Ok(())
	}

	fn load(&self) -> Result<Settings, String> {
		let file = match File::open(&self.path) {
			Ok(file) => file,
			Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
			Err(error) => return Err(format!("설정 파일 열기 실패. {error}")),
		};
		let settings: Settings = serde_json::from_reader(io::BufReader::new(file))
			.map_err(|error| format!("설정 JSON을 읽을 수 없습니다. {error}"))?;

		if settings.version != SETTINGS_VERSION {
			return Err(format!(
				"지원하지 않는 설정 형식입니다. 버전 {}",
				settings.version
			));
		}

		Ok(settings)
	}
}

fn settings_directory() -> Option<PathBuf> {
	#[cfg(windows)]
	let directory = env::var_os("LOCALAPPDATA").map(PathBuf::from);
	#[cfg(not(windows))]
	let directory = env::var_os("XDG_CONFIG_HOME")
		.map(PathBuf::from)
		.or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));

	directory.map(|path| path.join("ADB Device Manager"))
}

#[cfg(test)]
mod tests {
	use crate::inventory::{DeviceKey, Registration};
	use crate::mirror::Placement;
	use crate::reverse::Rule;

	use super::Settings;

	#[test]
	fn preserves_korean_alias_connection_intent_window_and_reverse_rules_in_json() {
		let key = DeviceKey::Wifi("adb-example".into());
		let mut expected = Settings::default();
		expected.devices.push(Registration {
			key: key.clone(),
			alias: "테스트 태블릿".into(),
			model: Some("SM-T510".into()),
			product_name: Some("갤럭시 탭 A 10.1 (2019)".into()),
			endpoint: Some("192.0.2.1:33333".parse().unwrap()),
			manually_disconnected: true,
			reconnect_authorized: true,
		});
		expected.mirror.always_on_top = true;
		expected.mirror.remember(
			key.clone(),
			Placement {
				x: -460,
				y: 120,
				width: 400,
				height: 600,
			},
		);
		expected
			.reverse
			.replace(&key, None, Rule::parse("8080", "8081").unwrap());

		let json = serde_json::to_string_pretty(&expected).unwrap();
		let loaded: Settings = serde_json::from_str(&json).unwrap();

		assert!(json.contains("테스트 태블릿"));
		assert_eq!(loaded, expected);
	}
}
