use std::num::NonZeroU16;

use serde::{Deserialize, Serialize};

use crate::adb::Adb;
use crate::inventory::DeviceKey;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rule {
	pub(crate) device_port: NonZeroU16,
	pub(crate) pc_port: NonZeroU16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct ReverseSettings {
	devices: Vec<SavedRules>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct SavedRules {
	key: DeviceKey,
	rules: Vec<Rule>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Mapping {
	pub(crate) device_port: NonZeroU16,
	target: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct ReversePanel {
	pub(crate) device: Option<DeviceKey>,
	pub(crate) active: Vec<Mapping>,
	pub(crate) error: Option<String>,
	pub(crate) restore_issue: Option<String>,
}

pub(crate) struct DeviceReverse<'a> {
	adb: Adb<'a>,
	serial: &'a str,
}

impl Rule {
	pub(crate) fn parse(device_port: &str, pc_port: &str) -> Result<Self, String> {
		let device_port = device_port
			.trim()
			.parse()
			.map_err(|_| "기기 포트를 1~65535 사이 숫자로 입력해 주세요.")?;
		let pc_port = pc_port
			.trim()
			.parse()
			.map_err(|_| "PC 포트를 1~65535 사이 숫자로 입력해 주세요.")?;

		Ok(Self {
			device_port,
			pc_port,
		})
	}
}

impl ReverseSettings {
	pub(crate) fn rules(&self, key: &DeviceKey) -> &[Rule] {
		self.devices
			.iter()
			.find(|record| record.key == *key)
			.map_or(&[], |record| record.rules.as_slice())
	}

	pub(crate) fn replace(&mut self, key: &DeviceKey, original: Option<Rule>, rule: Rule) {
		let record = if let Some(index) = self.devices.iter().position(|record| record.key == *key)
		{
			&mut self.devices[index]
		} else {
			self.devices.push(SavedRules {
				key: key.clone(),
				rules: Vec::new(),
			});
			let index = self.devices.len() - 1;

			&mut self.devices[index]
		};
		record
			.rules
			.retain(|entry| entry.device_port != rule.device_port && Some(*entry) != original);
		record.rules.push(rule);
		record.rules.sort_by_key(|rule| rule.device_port);
	}

	pub(crate) fn remove(&mut self, key: &DeviceKey, rule: Rule) {
		if let Some(record) = self.devices.iter_mut().find(|record| record.key == *key) {
			record.rules.retain(|entry| *entry != rule);
		}

		self.devices.retain(|record| !record.rules.is_empty());
	}
}

impl Mapping {
	pub(crate) fn tcp_rule(&self) -> Option<Rule> {
		let pc_port = self.target.strip_prefix("tcp:")?.parse().ok()?;

		Some(Rule {
			device_port: self.device_port,
			pc_port,
		})
	}

	pub(crate) fn target(&self) -> &str {
		&self.target
	}
}

impl<'a> DeviceReverse<'a> {
	pub(crate) fn new(adb: Adb<'a>, serial: &'a str) -> Self {
		Self { adb, serial }
	}

	pub(crate) fn list(&self) -> Result<Vec<Mapping>, String> {
		let output = self
			.adb
			.device_command(self.serial, &["reverse", "--list"])?;

		Ok(parse_mappings(&output))
	}

	pub(crate) fn add(&self, rule: Rule) -> Result<(), String> {
		let active = self.list()?;
		self.ensure(rule, &active)?;

		Ok(())
	}

	pub(crate) fn restore(&self, rules: &[Rule]) -> Result<Vec<String>, String> {
		let active = self.list()?;
		let issues = rules
			.iter()
			.filter_map(|rule| self.ensure(*rule, &active).err())
			.collect();

		Ok(issues)
	}

	pub(crate) fn delete(&self, rule: Rule) -> Result<(), String> {
		self.remove_matching(rule)?;

		Ok(())
	}

	pub(crate) fn edit(&self, original: Rule, rule: Rule) -> Result<(), String> {
		let active = self.list()?;
		let original_mapping = mapping_for(original.device_port, &active);

		if rule == original || original_mapping.is_none() {
			self.ensure(rule, &active)?;

			return Ok(());
		}

		if rule.device_port == original.device_port {
			if !self.remove_matching(original)? {
				let active = self.list()?;
				self.ensure(rule, &active)?;

				return Ok(());
			}

			if let Err(error) = self.create(rule) {
				let restored = self
					.list()
					.and_then(|active| self.ensure(original, &active));

				return Err(rollback_notice(
					error,
					restored,
					"이전 매핑을 복원했습니다.",
				));
			}

			return Ok(());
		}

		let created = self.ensure(rule, &active)?;

		if let Err(error) = self.remove_matching(original) {
			if created {
				return Err(rollback_notice(
					error,
					self.remove_matching(rule),
					"새로 추가한 매핑을 되돌렸습니다.",
				));
			}

			return Err(error);
		}

		Ok(())
	}

	fn ensure(&self, rule: Rule, active: &[Mapping]) -> Result<bool, String> {
		if let Some(mapping) = mapping_for(rule.device_port, active) {
			if mapping.tcp_rule() == Some(rule) {
				return Ok(false);
			}

			return Err(format!(
				"기기 포트 {}는 {}에 연결되어 있습니다.",
				rule.device_port,
				mapping.target()
			));
		}

		self.create(rule)
	}

	fn create(&self, rule: Rule) -> Result<bool, String> {
		let device = format!("tcp:{}", rule.device_port);
		let target = format!("tcp:{}", rule.pc_port);
		let result = self
			.adb
			.device_command(self.serial, &["reverse", "--no-rebind", &device, &target]);

		match result {
			Ok(_) => Ok(true),
			Err(error) => {
				let active = self
					.list()
					.map_err(|query_error| format!("{error} 매핑 재조회 실패. {query_error}"))?;

				if mapping_for(rule.device_port, &active).and_then(Mapping::tcp_rule) == Some(rule)
				{
					// 실패 응답 뒤 발견된 매핑의 생성 주체는 알 수 없으므로 되돌리지 않는다.
					return Ok(false);
				}

				Err(error)
			}
		}
	}

	fn remove_matching(&self, rule: Rule) -> Result<bool, String> {
		let active = self.list()?;

		if mapping_for(rule.device_port, &active).and_then(Mapping::tcp_rule) != Some(rule) {
			return Ok(false);
		}

		let device = format!("tcp:{}", rule.device_port);
		let result = self
			.adb
			.device_command(self.serial, &["reverse", "--remove", &device]);

		if let Err(error) = result {
			let current = self
				.list()
				.map_err(|query_error| format!("{error} 매핑 재조회 실패. {query_error}"))?;

			if mapping_for(rule.device_port, &current).and_then(Mapping::tcp_rule) == Some(rule) {
				return Err(error);
			}
		}

		Ok(true)
	}
}

fn mapping_for(port: NonZeroU16, mappings: &[Mapping]) -> Option<&Mapping> {
	mappings.iter().find(|mapping| mapping.device_port == port)
}

fn parse_mappings(output: &str) -> Vec<Mapping> {
	output
		.lines()
		.filter_map(|line| {
			let mut fields = line.split_whitespace().rev();
			let target = fields.next()?.to_owned();
			let device_port = fields.next()?.strip_prefix("tcp:")?.parse().ok()?;

			Some(Mapping {
				device_port,
				target,
			})
		})
		.collect()
}

fn rollback_notice<T>(error: String, result: Result<T, String>, restored: &str) -> String {
	match result {
		Ok(_) => format!("매핑 변경에 실패했습니다. {restored} {error}"),
		Err(rollback) => {
			format!("매핑 변경과 복원에 실패했습니다. 변경 오류 {error} 복원 오류 {rollback}")
		}
	}
}

#[cfg(test)]
mod tests {
	use std::env;
	use std::net::TcpListener;

	use super::{DeviceKey, DeviceReverse, ReverseSettings, Rule, parse_mappings};
	use crate::adb::{Adb, DeviceState};

	#[test]
	fn parses_tcp_and_keeps_conflicts_with_non_tcp_targets() {
		let list = parse_mappings(
			"UsbFfs tcp:8080 tcp:18080\nUsbFfs tcp:8888 localabstract:other\nUsbFfs localabstract:scrcpy tcp:27183\n",
		);

		assert_eq!(list.len(), 2);
		assert_eq!(list[0].tcp_rule(), Rule::parse("8080", "18080").ok());
		assert_eq!(list[1].target(), "localabstract:other");
		assert_eq!(list[1].tcp_rule(), None);
	}

	#[test]
	fn validates_port_range_and_isolates_saved_rules_by_device() {
		assert!(Rule::parse("0", "443").is_err());
		assert!(Rule::parse("1", "65536").is_err());
		let key = DeviceKey::Usb("one".into());
		let other = DeviceKey::Usb("two".into());
		let original = Rule::parse("1", "65535").unwrap();
		let changed = Rule::parse("2", "65534").unwrap();
		let mut settings = ReverseSettings::default();
		settings.replace(&key, None, original);
		settings.replace(&other, None, original);
		settings.replace(&key, Some(original), changed);

		assert_eq!(settings.rules(&key), &[changed]);
		assert_eq!(settings.rules(&other), &[original]);
		settings.remove(&key, changed);
		assert!(settings.rules(&key).is_empty());
	}

	#[test]
	#[ignore = "실기기와 지정 포트가 필요한 검증"]
	fn applies_edits_restores_and_removes_reverse_on_selected_device() {
		let serial = env::var("ADB_DEVICE_MANAGER_TEST_REVERSE_SERIAL")
			.expect("검증할 기기 serial 환경 변수가 필요합니다.");
		let adb = env::var("ADB_DEVICE_MANAGER_TEST_ADB_PATH").unwrap_or_else(|_| "adb".into());
		let port = env::var("ADB_DEVICE_MANAGER_TEST_REVERSE_PORT")
			.expect("사용 가능한 테스트용 기기 포트를 지정해 주세요.");
		let device = Adb::new(&adb);
		assert!(
			device
				.devices()
				.expect("ADB 기기 목록을 읽을 수 없습니다.")
				.iter()
				.any(|device| device.serial == serial && device.state == DeviceState::Online)
		);

		let first_host =
			TcpListener::bind(("127.0.0.1", 0)).expect("임시 PC 포트를 열지 못했습니다.");
		let second_host =
			TcpListener::bind(("127.0.0.1", 0)).expect("두 번째 임시 PC 포트를 열지 못했습니다.");
		let first =
			Rule::parse(&port, &first_host.local_addr().unwrap().port().to_string()).unwrap();
		let second =
			Rule::parse(&port, &second_host.local_addr().unwrap().port().to_string()).unwrap();
		let operations = DeviceReverse::new(device, &serial);
		assert!(
			operations
				.list()
				.unwrap()
				.iter()
				.all(|mapping| mapping.device_port != first.device_port)
		);

		let exercise = || -> Result<(), String> {
			operations.add(first)?;
			assert!(operations.add(second).is_err());
			operations.edit(first, second)?;
			operations.delete(second)?;
			assert!(operations.restore(&[first])?.is_empty());
			assert!(
				operations
					.list()?
					.iter()
					.any(|mapping| mapping.tcp_rule() == Some(first))
			);

			Ok(())
		};
		let outcome = std::panic::catch_unwind(exercise);
		operations
			.delete(first)
			.expect("테스트의 첫 매핑을 정리하지 못했습니다.");
		operations
			.delete(second)
			.expect("테스트의 둘째 매핑을 정리하지 못했습니다.");
		assert!(
			operations
				.list()
				.unwrap()
				.iter()
				.all(|mapping| mapping.device_port != first.device_port)
		);
		outcome.expect("테스트 중 오류가 발생했습니다.").unwrap();
	}
}
