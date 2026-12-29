use std::collections::HashMap;

use crate::adb::DeviceState;
use crate::inventory::{DeviceKey, DeviceRow, RowStatus};
use crate::reverse::{DeviceReverse, ReversePanel, ReverseSettings, Rule};

use super::Worker;

#[derive(Clone, Debug, Eq, PartialEq)]
struct TransportSession {
	serial: String,
	id: Option<u64>,
}

#[derive(Default)]
pub(super) struct ReverseState {
	pub(super) panel: ReversePanel,
	restored: HashMap<DeviceKey, TransportSession>,
	issues: HashMap<DeviceKey, String>,
}

impl ReverseState {
	fn next_restore(
		&mut self,
		candidates: Vec<(DeviceKey, TransportSession)>,
		settings: &ReverseSettings,
	) -> Option<(DeviceKey, TransportSession)> {
		self.restored.retain(|key, session| {
			candidates
				.iter()
				.any(|(candidate, current)| candidate == key && current == session)
		});

		candidates.into_iter().find(|(key, session)| {
			!settings.rules(key).is_empty() && self.restored.get(key) != Some(session)
		})
	}
}

impl Worker {
	pub(super) fn observe_reverse(&mut self, device: Option<DeviceKey>) {
		self.reverse.panel = ReversePanel {
			device,
			..Default::default()
		};
		self.refresh_reverse_panel();
	}

	pub(super) fn refresh_reverse(&mut self) -> Result<String, String> {
		self.refresh_devices();
		self.refresh_reverse_panel();

		self.reverse
			.panel
			.error
			.clone()
			.map_or_else(|| Ok("포트 매핑 조회를 완료했습니다.".into()), Err)
	}

	pub(super) fn restore_reverse(&mut self, key: &DeviceKey) -> Result<String, String> {
		self.refresh_devices();

		let session = self
			.find_row(key)
			.and_then(|row| self.reverse_transport(&row))
			.ok_or("포트 매핑을 복원할 기기가 연결되어 있지 않습니다.")?;
		let result = self.apply_reverse_rules(key, session);
		self.refresh_reverse_panel();

		result.map(|()| "저장된 포트 매핑을 복원했습니다.".into())
	}

	pub(super) fn save_reverse(
		&mut self,
		key: &DeviceKey,
		original: Option<Rule>,
		rule: Rule,
	) -> Result<String, String> {
		self.refresh_devices();

		let row = self
			.find_row(key)
			.ok_or("선택한 기기를 찾을 수 없습니다.")?;
		let current_saved = self.settings.reverse.rules(key);

		if current_saved.iter().any(|saved| {
			saved.device_port == rule.device_port && *saved != rule && Some(*saved) != original
		}) {
			return Err(format!(
				"기기 포트 {}에 저장한 규칙이 있습니다. 해당 규칙의 수정을 선택해 주세요.",
				rule.device_port
			));
		}

		if let Some(session) = self.reverse_transport(&row) {
			let device = DeviceReverse::new(self.adb(), &session.serial);
			let result = if let Some(original) = original {
				device.edit(original, rule)
			} else {
				device.add(rule)
			};

			if let Err(error) = result {
				self.refresh_reverse_panel();

				return Err(error);
			}
		} else if !row.registered && current_saved.is_empty() {
			return Err(
				"연결되지 않은 기기의 포트 매핑을 저장하려면 기기를 먼저 등록해 주세요.".into(),
			);
		}

		self.settings.reverse.replace(key, original, rule);
		self.reverse.issues.remove(key);
		self.persist();
		self.refresh_reverse_panel();

		let message = if row.status == RowStatus::Online {
			"포트 매핑을 적용하고 저장했습니다."
		} else {
			"포트 매핑을 저장했습니다. 기기 연결 시 적용됩니다."
		};

		self.saved_notice(message)
	}

	pub(super) fn delete_reverse(&mut self, key: &DeviceKey, rule: Rule) -> Result<String, String> {
		self.refresh_devices();

		if let Some(row) = self.find_row(key)
			&& let Some(session) = self.reverse_transport(&row)
		{
			let result = DeviceReverse::new(self.adb(), &session.serial).delete(rule);

			if let Err(error) = result {
				self.refresh_reverse_panel();

				return Err(error);
			}
		}

		self.settings.reverse.remove(key, rule);
		self.reverse.issues.remove(key);
		self.persist();
		self.refresh_reverse_panel();

		self.saved_notice("선택한 포트 매핑을 삭제했습니다.")
	}

	pub(super) fn restore_reverse_on_connection(&mut self) {
		if self.adb_issue.is_some() {
			// ADB 서버가 다시 시작되면 이전 전송 ID가 재사용될 수 있다.
			self.reverse.restored.clear();

			return;
		}

		let candidates: Vec<_> = self
			.rows()
			.into_iter()
			.filter_map(|row| {
				let session = self.reverse_transport(&row)?;

				Some((row.key, session))
			})
			.collect();
		let next = self
			.reverse
			.next_restore(candidates, &self.settings.reverse);
		let Some((key, session)) = next else {
			return;
		};
		let _ = self.apply_reverse_rules(&key, session);
	}

	fn apply_reverse_rules(
		&mut self,
		key: &DeviceKey,
		session: TransportSession,
	) -> Result<(), String> {
		let result = DeviceReverse::new(self.adb(), &session.serial)
			.restore(self.settings.reverse.rules(key));
		self.reverse.restored.insert(key.clone(), session);

		let issue = match result {
			Ok(issues) if issues.is_empty() => None,
			Ok(issues) => Some(format!(
				"포트 매핑을 일부 복원하지 못했습니다. {}",
				issues.join(" ")
			)),
			Err(error) => Some(format!("포트 매핑을 복원하지 못했습니다. {error}")),
		};

		if let Some(issue) = issue {
			self.reverse.issues.insert(key.clone(), issue.clone());

			return Err(issue);
		}

		self.reverse.issues.remove(key);

		Ok(())
	}

	pub(super) fn refresh_reverse_panel(&mut self) {
		let Some(key) = self.reverse.panel.device.as_ref() else {
			return;
		};
		let row = self.find_row(key);
		let restore_issue = self.reverse.issues.get(key).cloned();
		let session = row.as_ref().and_then(|row| self.reverse_transport(row));
		let list = session.map(|session| DeviceReverse::new(self.adb(), &session.serial).list());

		self.reverse.panel.active.clear();
		self.reverse.panel.error = None;
		self.reverse.panel.restore_issue = restore_issue;

		match list {
			Some(Ok(mappings)) => self.reverse.panel.active = mappings,
			Some(Err(error)) => self.reverse.panel.error = Some(error),
			None => {}
		}
	}

	fn reverse_transport(&self, row: &DeviceRow) -> Option<TransportSession> {
		if row.status != RowStatus::Online {
			return None;
		}

		let serial = row.serial.as_ref()?;
		let device = self
			.devices
			.iter()
			.find(|device| device.serial == *serial && device.state == DeviceState::Online)?;

		Some(TransportSession {
			serial: serial.clone(),
			id: device.transport_id,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::{ReverseSettings, ReverseState, Rule, TransportSession};
	use crate::inventory::DeviceKey;

	#[test]
	fn restores_only_saved_rules_once_per_online_transport() {
		let key = DeviceKey::Usb("saved".into());
		let other = DeviceKey::Usb("unmanaged".into());
		let mut reverse = ReverseState::default();
		let mut settings = ReverseSettings::default();
		let rule = Rule::parse("8080", "8081").unwrap();
		settings.replace(&key, None, rule);

		let first = TransportSession {
			serial: "saved".into(),
			id: Some(11),
		};
		let second = TransportSession {
			serial: "saved".into(),
			id: Some(12),
		};
		let unmanaged = TransportSession {
			serial: "unmanaged".into(),
			id: Some(13),
		};

		assert_eq!(
			reverse.next_restore(
				vec![(other, unmanaged), (key.clone(), first.clone())],
				&settings
			),
			Some((key.clone(), first.clone()))
		);
		reverse.restored.insert(key.clone(), first.clone());
		assert!(
			reverse
				.next_restore(vec![(key.clone(), first)], &settings)
				.is_none()
		);
		assert_eq!(
			reverse.next_restore(vec![(key.clone(), second.clone())], &settings),
			Some((key.clone(), second.clone()))
		);
		reverse.restored.insert(key.clone(), second.clone());
		assert!(reverse.next_restore(Vec::new(), &settings).is_none());
		assert_eq!(
			reverse.next_restore(vec![(key.clone(), second.clone())], &settings),
			Some((key, second))
		);
	}
}
