use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::adb::{Service, ServiceKind, Transport};
use crate::inventory::{DeviceKey, DeviceRow, RowStatus};

const RETRY_DELAYS: [Duration; 3] = [
	Duration::from_secs(3),
	Duration::from_secs(8),
	Duration::from_secs(15),
];
const MAX_REARMS_PER_OUTAGE: usize = 2;

#[derive(Default)]
pub(crate) struct Reconnect {
	devices: HashMap<DeviceKey, TrackedDevice>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Progress {
	pub(crate) key: DeviceKey,
	pub(crate) used: usize,
	pub(crate) limit: usize,
	pub(crate) phase: Phase,
	pub(crate) trigger: Option<Trigger>,
	pub(crate) error: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Phase {
	Ready,
	WaitingToRetry,
	WaitingForAddress,
	WaitingForAdb,
	WaitingForAuthorization,
	Restricted,
	Exhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Trigger {
	AddressChanged,
	Rediscovered,
}

#[derive(Default)]
struct TrackedDevice {
	advertised: Option<bool>,
	seen_advertisement: bool,
	attempts: Option<Attempts>,
}

struct Attempts {
	last_endpoint: Option<SocketAddr>,
	used: usize,
	rearms: usize,
	next: Instant,
	trigger: Option<Trigger>,
	error: Option<String>,
}

impl Reconnect {
	pub(crate) fn reset(&mut self, key: &DeviceKey) {
		self.devices.remove(key);
	}

	pub(crate) fn clear(&mut self) {
		self.devices.clear();
	}

	pub(crate) fn observe(
		&mut self,
		rows: &[DeviceRow],
		services: Option<&[Service]>,
		now: Instant,
	) {
		self.devices
			.retain(|key, _| rows.iter().any(|row| row.key == *key && eligible(row)));

		for row in rows.iter().filter(|row| eligible(row)) {
			let tracked = self.devices.entry(row.key.clone()).or_default();
			let rediscovered = tracked.observe_advertisement(advertised(row, services));

			if row.status == RowStatus::Online {
				tracked.attempts = None;
				continue;
			}

			let attempts = tracked.attempts.get_or_insert(Attempts {
				last_endpoint: row.endpoint,
				used: 0,
				rearms: 0,
				next: now,
				trigger: None,
				error: None,
			});
			let changed = row
				.endpoint
				.zip(attempts.last_endpoint)
				.is_some_and(|(current, previous)| current != previous);
			attempts.last_endpoint = row.endpoint.or(attempts.last_endpoint);

			if changed {
				attempts.rearm(Trigger::AddressChanged, now);
			} else if rediscovered {
				attempts.rearm(Trigger::Rediscovered, now);
			}
		}
	}

	pub(crate) fn next(
		&mut self,
		rows: &[DeviceRow],
		now: Instant,
	) -> Option<(DeviceKey, SocketAddr)> {
		for row in rows.iter().filter(|row| row.status == RowStatus::Offline) {
			let Some(endpoint) = row.endpoint else {
				continue;
			};
			let Some(attempts) = self
				.devices
				.get_mut(&row.key)
				.and_then(|device| device.attempts.as_mut())
			else {
				continue;
			};

			if attempts.next <= now
				&& let Some(delay) = RETRY_DELAYS.get(attempts.used)
			{
				attempts.used += 1;
				attempts.next = now + *delay;

				return Some((row.key.clone(), endpoint));
			}
		}

		None
	}

	pub(crate) fn finish(
		&mut self,
		key: &DeviceKey,
		result: Result<(), String>,
		completed: Instant,
	) {
		if let Some(attempts) = self
			.devices
			.get_mut(key)
			.and_then(|tracked| tracked.attempts.as_mut())
		{
			if let Some(delay) = attempts
				.used
				.checked_sub(1)
				.and_then(|index| RETRY_DELAYS.get(index))
			{
				attempts.next = completed + *delay;
			}

			attempts.error = result.err();
		}
	}

	pub(crate) fn progress(&self, rows: &[DeviceRow], now: Instant) -> Vec<Progress> {
		rows.iter()
			.filter_map(|row| {
				let attempts = self.devices.get(&row.key)?.attempts.as_ref()?;
				let phase = match row.status {
					RowStatus::Offline if row.endpoint.is_none() => Phase::WaitingForAddress,
					RowStatus::Offline if attempts.used == RETRY_DELAYS.len() => Phase::Exhausted,
					RowStatus::Offline if attempts.next > now => Phase::WaitingToRetry,
					RowStatus::Offline => Phase::Ready,
					RowStatus::Unknown => Phase::WaitingForAdb,
					RowStatus::Unauthorized => Phase::WaitingForAuthorization,
					RowStatus::Restricted => Phase::Restricted,
					_ => return None,
				};

				Some(Progress {
					key: row.key.clone(),
					used: attempts.used,
					limit: RETRY_DELAYS.len(),
					phase,
					trigger: attempts.trigger,
					error: attempts.error.clone(),
				})
			})
			.collect()
	}
}

impl TrackedDevice {
	fn observe_advertisement(&mut self, advertised: Option<bool>) -> bool {
		let Some(advertised) = advertised else {
			return false;
		};
		let rediscovered = advertised && self.advertised == Some(false) && self.seen_advertisement;
		self.advertised = Some(advertised);
		self.seen_advertisement |= advertised;

		rediscovered
	}
}

impl Attempts {
	fn rearm(&mut self, trigger: Trigger, now: Instant) {
		if self.used == 0 || self.rearms >= MAX_REARMS_PER_OUTAGE {
			return;
		}

		self.rearms += 1;
		self.used = 0;
		self.next = now;
		self.trigger = Some(trigger);
		self.error = None;
	}
}

fn eligible(row: &DeviceRow) -> bool {
	row.registered
		&& row.reconnect_authorized
		&& !row.manually_disconnected
		&& row.key.transport() == Transport::Wifi
}

fn advertised(row: &DeviceRow, services: Option<&[Service]>) -> Option<bool> {
	Some(services?.iter().any(|service| {
		service.kind == ServiceKind::Connect
			&& match &row.key {
				DeviceKey::Wifi(instance) => service.instance == *instance,
				DeviceKey::Address(endpoint) => service.endpoint == *endpoint,
				_ => false,
			}
	}))
}

#[cfg(test)]
mod tests {
	use super::{Duration, Instant, Phase, Reconnect, Service, ServiceKind, Trigger};
	use crate::inventory::{DeviceKey, DeviceRow, RowStatus};

	#[test]
	fn tracks_last_failure_and_stops_after_three_attempts() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let rows = [row()];
		reconnect.observe(&rows, None, now);

		assert!(reconnect.next(&rows, now).is_some());
		reconnect.finish(&rows[0].key, Err("연결 실패".into()), now);
		let waiting = reconnect.progress(&rows, now);
		assert_eq!(waiting[0].phase, Phase::WaitingToRetry);
		assert_eq!(waiting[0].error.as_deref(), Some("연결 실패"));
		assert!(
			reconnect
				.next(&rows, now + Duration::from_secs(2))
				.is_none()
		);
		assert!(
			reconnect
				.next(&rows, now + Duration::from_secs(3))
				.is_some()
		);
		assert!(
			reconnect
				.next(&rows, now + Duration::from_secs(11))
				.is_some()
		);

		let exhausted = reconnect.progress(&rows, now + Duration::from_secs(60));
		assert_eq!(exhausted[0].used, 3);
		assert_eq!(exhausted[0].phase, Phase::Exhausted);
		assert!(
			reconnect
				.next(&rows, now + Duration::from_secs(60))
				.is_none()
		);
	}

	#[test]
	fn clears_progress_on_online_manual_disconnect_or_registration_removal() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let mut rows = [row()];

		for phase in [
			RowStatus::Online,
			RowStatus::Disconnected,
			RowStatus::Offline,
		] {
			rows[0] = row();
			reconnect.observe(&rows, None, now);
			assert!(reconnect.next(&rows, now).is_some());
			rows[0].status = phase;
			rows[0].manually_disconnected = phase == RowStatus::Disconnected;
			rows[0].registered = phase != RowStatus::Offline;
			reconnect.observe(&rows, None, now);
			assert!(reconnect.next(&rows, now).is_none());
			assert!(reconnect.progress(&rows, now).is_empty());
		}
	}

	#[test]
	fn address_change_rearms_for_the_latest_connect_port() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let mut rows = [row()];
		reconnect.observe(&rows, None, now);
		assert!(reconnect.next(&rows, now).is_some());

		let changed = "192.168.0.1:22222".parse().unwrap();
		rows[0].endpoint = Some(changed);
		reconnect.observe(&rows, None, now);
		assert_eq!(
			reconnect.next(&rows, now).map(|(_, endpoint)| endpoint),
			Some(changed)
		);
		assert_eq!(
			reconnect.progress(&rows, now)[0].trigger,
			Some(Trigger::AddressChanged)
		);
	}

	#[test]
	fn reappearance_on_same_port_rearms_but_frequent_advertisement_flaps_are_bounded() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let rows = [row()];
		let advertisement = [service(&rows[0])];

		reconnect.observe(&rows, Some(&advertisement), now);

		for seconds in [0, 3, 11] {
			assert!(
				reconnect
					.next(&rows, now + Duration::from_secs(seconds))
					.is_some()
			);
		}

		let rediscovery = now + Duration::from_secs(30);
		assert_eq!(
			reconnect.progress(&rows, rediscovery)[0].phase,
			Phase::Exhausted
		);

		for _ in 0..2 {
			reconnect.observe(&rows, Some(&[]), rediscovery);
			reconnect.observe(&rows, Some(&advertisement), rediscovery);
			assert!(reconnect.next(&rows, rediscovery).is_some());
			assert_eq!(
				reconnect.progress(&rows, rediscovery)[0].trigger,
				Some(Trigger::Rediscovered)
			);
		}

		reconnect.observe(&rows, Some(&[]), rediscovery);
		reconnect.observe(&rows, Some(&advertisement), rediscovery);
		assert!(reconnect.next(&rows, rediscovery).is_none());
	}

	#[test]
	fn unavailable_discovery_and_first_advertisement_do_not_rearm() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let rows = [row()];
		let advertisement = [service(&rows[0])];

		reconnect.observe(&rows, Some(&[]), now);
		assert!(reconnect.next(&rows, now).is_some());
		reconnect.observe(&rows, Some(&advertisement), now);
		assert!(reconnect.next(&rows, now).is_none());
		reconnect.observe(&rows, None, now);
		reconnect.observe(&rows, Some(&advertisement), now);
		assert!(reconnect.next(&rows, now).is_none());
	}

	fn row() -> DeviceRow {
		DeviceRow {
			key: DeviceKey::Wifi("adb-device".into()),
			alias: String::new(),
			model: None,
			product_name: None,
			serial: None,
			endpoint: Some("192.168.0.1:11111".parse().unwrap()),
			status: RowStatus::Offline,
			registered: true,
			manually_disconnected: false,
			reconnect_authorized: true,
		}
	}

	fn service(row: &DeviceRow) -> Service {
		Service {
			instance: row.key.identifier(),
			kind: ServiceKind::Connect,
			endpoint: row.endpoint.unwrap(),
		}
	}
}
