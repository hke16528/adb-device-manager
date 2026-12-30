use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::adb::{
	Device, DeviceState, Service, ServiceKind, Transport, connect_instance, parse_endpoint,
};
use crate::device_model::{distinct_model, known_product_name, normalize};

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeviceKey {
	Wifi(String),
	Address(SocketAddr),
	Usb(String),
	Emulator(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RowStatus {
	Online,
	Offline,
	Unauthorized,
	Restricted,
	Disconnected,
	Discovered,
	Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Registration {
	pub(crate) key: DeviceKey,
	pub(crate) alias: String,
	pub(crate) model: Option<String>,
	#[serde(default)]
	pub(crate) product_name: Option<String>,
	pub(crate) endpoint: Option<SocketAddr>,
	pub(crate) manually_disconnected: bool,
	#[serde(default)]
	pub(crate) reconnect_authorized: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeviceRow {
	pub(crate) key: DeviceKey,
	pub(crate) alias: String,
	pub(crate) model: Option<String>,
	pub(crate) product_name: Option<String>,
	pub(crate) serial: Option<String>,
	pub(crate) endpoint: Option<SocketAddr>,
	pub(crate) status: RowStatus,
	pub(crate) registered: bool,
	pub(crate) manually_disconnected: bool,
	pub(crate) reconnect_authorized: bool,
}

impl DeviceKey {
	pub(crate) fn identifier(&self) -> String {
		match self {
			Self::Wifi(instance) | Self::Usb(instance) | Self::Emulator(instance) => {
				instance.clone()
			}
			Self::Address(endpoint) => endpoint.to_string(),
		}
	}

	pub(crate) fn transport(&self) -> Transport {
		match self {
			Self::Wifi(_) | Self::Address(_) => Transport::Wifi,
			Self::Usb(_) => Transport::Usb,
			Self::Emulator(_) => Transport::Emulator,
		}
	}

	pub(crate) fn endpoint(
		&self,
		last_endpoint: Option<SocketAddr>,
		services: &[Service],
	) -> Option<SocketAddr> {
		match self {
			Self::Wifi(instance) => {
				let candidates = services.iter().filter(|service| {
					service.kind == ServiceKind::Connect && service.instance == *instance
				});
				let current = candidates.min_by_key(|service| {
					(Some(service.endpoint) != last_endpoint, service.endpoint)
				});

				current.map(|service| service.endpoint).or_else(|| {
					last_endpoint.filter(|endpoint| {
						!services.iter().any(|service| service.endpoint == *endpoint)
					})
				})
			}
			Self::Address(endpoint) => (!services
				.iter()
				.any(|service| service.endpoint == *endpoint && service.kind == ServiceKind::Pair))
			.then_some(*endpoint),
			_ => None,
		}
	}

	pub(crate) fn from_endpoint(endpoint: SocketAddr, services: &[Service]) -> Self {
		services
			.iter()
			.find(|service| service.endpoint == endpoint && service.kind == ServiceKind::Connect)
			.map_or(Self::Address(endpoint), |service| {
				Self::Wifi(service.instance.clone())
			})
	}

	pub(crate) fn matches(
		&self,
		device: &Device,
		last_endpoint: Option<SocketAddr>,
		services: &[Service],
	) -> bool {
		match self {
			Self::Wifi(instance) => match device.instance() {
				Some(current) => instance == current,
				None => device.endpoint().is_some_and(|endpoint| {
					let advertised = services.iter().find(|service| {
						service.kind == ServiceKind::Connect && service.endpoint == endpoint
					});

					advertised.map_or(Some(endpoint) == last_endpoint, |service| {
						service.instance == *instance
					})
				}),
			},
			Self::Address(endpoint) => device.endpoint() == Some(*endpoint),
			Self::Usb(serial) => device.transport == Transport::Usb && device.serial == *serial,
			Self::Emulator(serial) => {
				device.transport == Transport::Emulator && device.serial == *serial
			}
		}
	}

	fn from_device(device: &Device, services: &[Service]) -> Self {
		if let Some(instance) = device.instance() {
			return Self::Wifi(instance.to_owned());
		}

		if let Some(endpoint) = device.endpoint() {
			return Self::from_endpoint(endpoint, services);
		}

		match device.transport {
			Transport::Wifi => Self::Wifi(device.serial.clone()),
			Transport::Usb => Self::Usb(device.serial.clone()),
			Transport::Emulator => Self::Emulator(device.serial.clone()),
		}
	}
}

impl DeviceRow {
	pub(crate) fn tls_guid<'a>(&'a self, services: &'a [Service]) -> Option<&'a str> {
		match &self.key {
			DeviceKey::Wifi(guid) => Some(guid),
			DeviceKey::Address(endpoint) => advertised_tls_guid(*endpoint, services),
			_ => None,
		}
	}

	pub(crate) fn online_tls_guid<'a>(&'a self, services: &'a [Service]) -> Option<&'a str> {
		if self.status != RowStatus::Online {
			return None;
		}

		let serial = self.serial.as_deref()?;

		connect_instance(serial).or_else(|| advertised_tls_guid(parse_endpoint(serial)?, services))
	}

	pub(crate) fn title(&self) -> String {
		if !self.alias.is_empty() {
			return self.alias.clone();
		}

		self.product_name
			.clone()
			.or_else(|| self.model.clone())
			.unwrap_or_else(|| self.key.identifier())
	}

	pub(crate) fn model_label(&self) -> Option<&str> {
		distinct_model(self.model.as_deref(), self.product_name.as_deref())
	}

	pub(crate) fn identity_subtitle(&self) -> Vec<&str> {
		let title = self.title();
		[self.product_name.as_deref(), self.model_label()]
			.into_iter()
			.flatten()
			.filter(|label| !label.eq_ignore_ascii_case(&title))
			.collect()
	}

	pub(crate) fn registration(&self) -> Registration {
		Registration {
			key: self.key.clone(),
			alias: self.alias.clone(),
			model: self.model.clone(),
			product_name: self.product_name.clone(),
			endpoint: self.endpoint,
			manually_disconnected: self.manually_disconnected,
			reconnect_authorized: self.reconnect_authorized,
		}
	}
}

pub(crate) fn device_rows(
	registrations: &[Registration],
	devices: &[Device],
	services: &[Service],
	status_known: bool,
) -> Vec<DeviceRow> {
	let mut rows = Vec::with_capacity(registrations.len() + devices.len() + services.len());

	for record in registrations {
		rows.push(record_row(record, devices, services, status_known));
	}

	for device in devices {
		let key = DeviceKey::from_device(device, services);

		if rows
			.iter()
			.any(|row| row.key == key || row.key.matches(device, row.endpoint, services))
		{
			continue;
		}

		let record = Registration {
			key,
			alias: String::new(),
			model: device.model.clone(),
			product_name: device.product_name.clone(),
			endpoint: device.endpoint(),
			manually_disconnected: false,
			reconnect_authorized: device.state == DeviceState::Online,
		};
		let mut row = record_row(&record, devices, services, status_known);
		row.registered = false;
		rows.push(row);
	}

	for service in services
		.iter()
		.filter(|service| service.kind == ServiceKind::Connect)
	{
		let key = DeviceKey::Wifi(service.instance.clone());

		if rows
			.iter()
			.any(|row| row.key == key || row.endpoint == Some(service.endpoint))
		{
			continue;
		}

		rows.push(DeviceRow {
			key,
			alias: String::new(),
			model: None,
			product_name: None,
			serial: None,
			endpoint: Some(service.endpoint),
			status: RowStatus::Discovered,
			registered: false,
			manually_disconnected: false,
			reconnect_authorized: false,
		});
	}

	rows.sort_by_cached_key(|row| {
		(
			row.status != RowStatus::Online,
			!row.registered,
			row.title(),
		)
	});

	rows
}

fn advertised_tls_guid(endpoint: SocketAddr, services: &[Service]) -> Option<&str> {
	let mut matches = services
		.iter()
		.filter(|service| service.kind == ServiceKind::Connect && service.endpoint == endpoint)
		.map(|service| service.instance.as_str());
	let guid = matches.next()?;

	matches.all(|instance| instance == guid).then_some(guid)
}

fn record_row(
	record: &Registration,
	devices: &[Device],
	services: &[Service],
	status_known: bool,
) -> DeviceRow {
	let current = devices
		.iter()
		.filter(|device| record.key.matches(device, record.endpoint, services))
		.min_by_key(|device| {
			let rank = match device.state {
				DeviceState::Online => 0,
				DeviceState::Unauthorized => 1,
				DeviceState::Offline => 2,
				DeviceState::Restricted => 3,
			};

			(rank, device.instance().is_none())
		});
	let current_state = current.map(|device| device.state);
	let status = match current_state {
		Some(DeviceState::Online) => RowStatus::Online,
		Some(DeviceState::Unauthorized) => RowStatus::Unauthorized,
		Some(DeviceState::Restricted) => RowStatus::Restricted,
		_ if record.manually_disconnected => RowStatus::Disconnected,
		_ if !status_known => RowStatus::Unknown,
		_ => RowStatus::Offline,
	};
	let endpoint = record.key.endpoint(record.endpoint, services);
	let model = current
		.and_then(|device| device.model.as_deref())
		.or(record.model.as_deref())
		.map(normalize);
	let product_name = model
		.as_deref()
		.and_then(known_product_name)
		.map(str::to_owned)
		.or_else(|| current.and_then(|device| device.product_name.clone()))
		.or_else(|| record.product_name.clone());

	DeviceRow {
		key: record.key.clone(),
		alias: record.alias.clone(),
		model,
		product_name,
		serial: current.map(|device| device.serial.clone()),
		endpoint,
		status,
		registered: true,
		manually_disconnected: record.manually_disconnected,
		reconnect_authorized: record.reconnect_authorized || status == RowStatus::Online,
	}
}

#[cfg(test)]
mod tests {
	use super::{DeviceKey, Service, ServiceKind};

	#[test]
	fn prefers_updated_connect_port_and_ignores_pairing_port() {
		let key = DeviceKey::Wifi("adb-device".into());
		let old = "192.168.0.1:11111".parse().unwrap();
		let new = "192.168.0.1:22222".parse().unwrap();
		let pair = "192.168.0.1:33333".parse().unwrap();
		let services = [
			Service {
				instance: "adb-device".into(),
				kind: ServiceKind::Pair,
				endpoint: pair,
			},
			Service {
				instance: "adb-device".into(),
				kind: ServiceKind::Connect,
				endpoint: new,
			},
		];

		assert_eq!(key.endpoint(Some(old), &services), Some(new));
		assert_eq!(key.endpoint(None, &services[..1]), None);
		assert_eq!(DeviceKey::Address(pair).endpoint(None, &services), None);
	}

	#[test]
	fn rejects_old_address_advertised_by_another_instance() {
		let key = DeviceKey::Wifi("adb-device".into());
		let old = "192.168.0.1:11111".parse().unwrap();
		let services = [Service {
			instance: "another-device".into(),
			kind: ServiceKind::Connect,
			endpoint: old,
		}];

		assert_eq!(key.endpoint(Some(old), &services), None);
	}
}
