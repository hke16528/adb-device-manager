use std::net::SocketAddr;

use crate::adb::{Service, ServiceKind};
use crate::inventory::{DeviceKey, DeviceRow};
use crate::worker::PairingStatus;

pub(super) struct PairTarget {
	pub(super) title: String,
	key: DeviceKey,
	instance: String,
	connect_endpoint: Option<SocketAddr>,
	address_input: PairAddressInput,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum PairAddressInput {
	Waiting,
	Discovered,
	Manual,
}

impl PairTarget {
	pub(super) fn from_row(row: &DeviceRow, guid: &str) -> Self {
		Self {
			title: row.title(),
			key: row.key.clone(),
			instance: guid.to_owned(),
			connect_endpoint: row.endpoint,
			address_input: PairAddressInput::Waiting,
		}
	}

	pub(super) fn update_connection(&mut self, rows: &[DeviceRow]) {
		if let Some(endpoint) = rows
			.iter()
			.find(|row| row.key == self.key)
			.and_then(|row| row.endpoint)
		{
			self.connect_endpoint = Some(endpoint);
		}
	}

	pub(super) fn candidates(&self, services: &[Service]) -> Vec<SocketAddr> {
		let mut candidates: Vec<_> = services
			.iter()
			.filter(|service| {
				service.kind == ServiceKind::Pair
					&& self.matches_device(service)
					&& self.check_endpoint(services, service.endpoint).is_ok()
			})
			.map(|service| service.endpoint)
			.collect();
		candidates.sort_unstable();
		candidates.dedup();

		candidates
	}

	pub(super) fn prefill(&mut self, services: &[Service]) -> Option<SocketAddr> {
		if self.address_input != PairAddressInput::Waiting {
			return None;
		}

		let [endpoint] = self.candidates(services)[..] else {
			return None;
		};
		self.address_input = PairAddressInput::Discovered;

		Some(endpoint)
	}

	pub(super) fn set_address_input(&mut self, input: PairAddressInput) {
		self.address_input = input;
	}

	pub(super) fn validate_endpoint(
		&self,
		services: &[Service],
		endpoint: SocketAddr,
	) -> Result<(), &'static str> {
		self.check_endpoint(services, endpoint)?;

		if self.address_input == PairAddressInput::Discovered
			&& !services.iter().any(|service| {
				service.kind == ServiceKind::Pair
					&& self.matches_device(service)
					&& service.endpoint == endpoint
			}) {
			return Err(
				"검색된 페어링 주소가 만료되었습니다. 기기 화면에서 주소를 확인해 다시 입력하세요.",
			);
		}

		Ok(())
	}

	fn check_endpoint(
		&self,
		services: &[Service],
		endpoint: SocketAddr,
	) -> Result<(), &'static str> {
		if self.connect_endpoint == Some(endpoint)
			|| services
				.iter()
				.any(|service| service.kind == ServiceKind::Connect && service.endpoint == endpoint)
		{
			return Err("기기의 페어링 코드 화면에 표시된 주소와 포트를 사용하세요.");
		}

		if services.iter().any(|service| {
			service.kind == ServiceKind::Pair
				&& service.endpoint == endpoint
				&& !self.matches_device(service)
		}) {
			return Err(
				"다른 기기의 페어링 주소입니다. 선택한 기기의 페어링 코드 화면을 확인하세요.",
			);
		}

		Ok(())
	}

	fn matches_device(&self, service: &Service) -> bool {
		if service.instance == self.instance {
			return true;
		}

		let Some(connection) = self.connect_endpoint else {
			return false;
		};
		let Some(serial) = adb_instance_serial(&self.instance) else {
			return false;
		};

		connection.ip() == service.endpoint.ip()
			&& adb_instance_serial(&service.instance) == Some(serial)
	}
}

fn adb_instance_serial(instance: &str) -> Option<&str> {
	let (serial, suffix) = instance.strip_prefix("adb-")?.rsplit_once('-')?;

	(!serial.is_empty()
		&& !suffix.is_empty()
		&& suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()))
	.then_some(serial)
}

pub(super) fn pairing_label(status: PairingStatus) -> &'static str {
	match status {
		PairingStatus::Paired => "페어링됨",
		PairingStatus::Unpaired => "미페어링",
		PairingStatus::Unknown => "페어링 확인 불가",
	}
}

#[cfg(test)]
mod tests {
	use crate::adb::{Service, ServiceKind};
	use crate::inventory::DeviceKey;

	use super::{PairAddressInput, PairTarget};

	#[test]
	fn accepts_only_the_selected_devices_distinct_pairing_endpoint() {
		let mut target = target();
		let pairing = service("selected", ServiceKind::Pair, 38001);
		let candidates = [
			service("other", ServiceKind::Pair, 38002),
			service("selected-extra", ServiceKind::Pair, 38003),
			service("selected", ServiceKind::Connect, 38004),
			service("selected", ServiceKind::Pair, 38000),
			pairing.clone(),
			pairing.clone(),
		];

		assert_eq!(target.candidates(&candidates), [pairing.endpoint]);
		assert_eq!(target.prefill(&candidates), Some(pairing.endpoint));
		assert!(target.validate_endpoint(&[], pairing.endpoint).is_err());
	}

	#[test]
	fn waits_for_a_single_candidate_and_does_not_overwrite_manual_editing() {
		let mut target = target();
		let first = service("selected", ServiceKind::Pair, 38001);
		let second = service("selected", ServiceKind::Pair, 38002);

		assert_eq!(target.prefill(&[]), None);
		assert_eq!(target.prefill(&[first.clone(), second]), None);
		assert_eq!(
			target.prefill(std::slice::from_ref(&first)),
			Some(first.endpoint)
		);

		target.set_address_input(PairAddressInput::Manual);
		assert_eq!(target.prefill(&[first]), None);
		assert!(
			target
				.validate_endpoint(&[], "127.0.0.1:38003".parse().unwrap())
				.is_ok()
		);
	}

	#[test]
	fn rejects_an_endpoint_also_advertised_for_a_different_device() {
		let target = target();
		let pairing = service("selected", ServiceKind::Pair, 38001);
		let services = [pairing.clone(), service("other", ServiceKind::Pair, 38001)];

		assert!(target.candidates(&services).is_empty());
		assert!(
			target
				.validate_endpoint(&services, pairing.endpoint)
				.is_err()
		);
	}

	#[test]
	fn accepts_matching_serial_and_ip_with_a_different_advertisement_suffix() {
		let mut target = target();
		target.instance = "adb-SERIAL-abc123".to_owned();
		let matching = service("adb-SERIAL-def456", ServiceKind::Pair, 38001);
		let other_ip = Service {
			endpoint: ([127, 0, 0, 2], 38001).into(),
			..matching.clone()
		};
		let other_serial = service("adb-SERIAL2-def456", ServiceKind::Pair, 38002);
		let services = [matching.clone(), other_ip, other_serial];

		assert_eq!(target.prefill(&services), Some(matching.endpoint));
		assert!(
			target
				.validate_endpoint(&services, matching.endpoint)
				.is_ok()
		);
		assert!(
			target
				.validate_endpoint(&services, services[1].endpoint)
				.is_err()
		);
		assert!(
			target
				.validate_endpoint(&services, services[2].endpoint)
				.is_err()
		);
	}

	fn target() -> PairTarget {
		PairTarget {
			title: "테스트 기기".to_owned(),
			key: DeviceKey::Wifi("selected".to_owned()),
			instance: "selected".to_owned(),
			connect_endpoint: "127.0.0.1:38000".parse().ok(),
			address_input: PairAddressInput::Waiting,
		}
	}

	fn service(instance: &str, kind: ServiceKind, port: u16) -> Service {
		Service {
			instance: instance.to_owned(),
			kind,
			endpoint: ([127, 0, 0, 1], port).into(),
		}
	}
}
