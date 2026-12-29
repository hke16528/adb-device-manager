use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::inventory::{DeviceKey, DeviceRow, RowStatus};

const RETRY_DELAYS: [Duration; 3] = [
	Duration::from_secs(3),
	Duration::from_secs(8),
	Duration::from_secs(15),
];

#[derive(Default)]
pub(crate) struct Reconnect {
	attempts: HashMap<DeviceKey, Attempts>,
}

struct Attempts {
	endpoint: SocketAddr,
	used: usize,
	next: Instant,
}

impl Reconnect {
	pub(crate) fn reset(&mut self, key: &DeviceKey) {
		self.attempts.remove(key);
	}

	pub(crate) fn clear(&mut self) {
		self.attempts.clear();
	}

	pub(crate) fn next(
		&mut self,
		rows: &[DeviceRow],
		now: Instant,
	) -> Option<(DeviceKey, SocketAddr)> {
		for row in rows {
			if row.status == RowStatus::Online || row.manually_disconnected {
				self.reset(&row.key);
			}
		}

		for row in rows {
			if !row.registered
				|| !row.reconnect_authorized
				|| row.manually_disconnected
				|| row.status != RowStatus::Offline
			{
				continue;
			}

			let Some(endpoint) = row.endpoint else {
				continue;
			};
			let attempt = self.attempts.entry(row.key.clone()).or_insert(Attempts {
				endpoint,
				used: 0,
				next: now,
			});

			if attempt.endpoint != endpoint {
				*attempt = Attempts {
					endpoint,
					used: 0,
					next: now,
				};
			}

			if attempt.next <= now
				&& let Some(delay) = RETRY_DELAYS.get(attempt.used)
			{
				attempt.used += 1;
				attempt.next = now + *delay;

				return Some((row.key.clone(), endpoint));
			}
		}

		None
	}
}

#[cfg(test)]
mod tests {
	use super::{Duration, Instant, Reconnect};
	use crate::inventory::{DeviceKey, DeviceRow, RowStatus};

	#[test]
	fn registered_wifi_retries_three_times_with_delays() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let rows = [row()];

		assert!(reconnect.next(&rows, now).is_some());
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
		assert!(
			reconnect
				.next(&rows, now + Duration::from_secs(60))
				.is_none()
		);
	}

	#[test]
	fn manually_disconnected_unauthorized_and_unknown_devices_are_skipped() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let mut rows = [row()];
		rows[0].manually_disconnected = true;

		assert!(reconnect.next(&rows, now).is_none());
		rows[0].manually_disconnected = false;
		rows[0].status = RowStatus::Unauthorized;
		assert!(reconnect.next(&rows, now).is_none());
		rows[0].status = RowStatus::Unknown;
		assert!(reconnect.next(&rows, now).is_none());
		rows[0].status = RowStatus::Offline;
		rows[0].reconnect_authorized = false;
		assert!(reconnect.next(&rows, now).is_none());
		rows[0].reconnect_authorized = true;
		rows[0].registered = false;
		assert!(reconnect.next(&rows, now).is_none());
	}

	#[test]
	fn changed_port_and_new_outage_rearm_retries() {
		let mut reconnect = Reconnect::default();
		let now = Instant::now();
		let mut rows = [row()];
		assert!(reconnect.next(&rows, now).is_some());

		let new_endpoint = "192.168.0.1:22222".parse().unwrap();
		rows[0].endpoint = Some(new_endpoint);
		let next = reconnect.next(&rows, now).map(|(_, endpoint)| endpoint);
		assert_eq!(next, Some(new_endpoint));

		rows[0].status = RowStatus::Online;
		assert!(reconnect.next(&rows, now).is_none());
		rows[0].status = RowStatus::Offline;
		assert!(reconnect.next(&rows, now).is_some());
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
}
