use std::ffi::OsStr;
use std::io::{self, Read, Seek, Write};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::device_model::{known_product_name, normalize, parse_product_name};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const PAIR_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_SERVICE: &str = "_adb-tls-connect._tcp";
const PAIR_SERVICE: &str = "_adb-tls-pairing._tcp";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeviceState {
	Online,
	Offline,
	Unauthorized,
	Restricted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Transport {
	Usb,
	Wifi,
	Emulator,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Device {
	pub(crate) serial: String,
	pub(crate) state: DeviceState,
	pub(crate) transport: Transport,
	pub(crate) model: Option<String>,
	pub(crate) product_name: Option<String>,
	pub(crate) transport_id: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ServiceKind {
	Connect,
	Pair,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Service {
	pub(crate) instance: String,
	pub(crate) kind: ServiceKind,
	pub(crate) endpoint: SocketAddr,
}

pub(crate) struct Adb<'a> {
	executable: &'a OsStr,
}

impl Device {
	pub(crate) fn endpoint(&self) -> Option<SocketAddr> {
		parse_endpoint(&self.serial)
	}

	pub(crate) fn instance(&self) -> Option<&str> {
		connect_instance(&self.serial)
	}
}

impl<'a> Adb<'a> {
	pub(crate) fn new(executable: &'a str) -> Self {
		Self {
			executable: OsStr::new(executable),
		}
	}

	pub(crate) fn devices(&self) -> Result<Vec<Device>, String> {
		let output = self.run(&["devices", "-l"], None, COMMAND_TIMEOUT)?;

		if !output
			.lines()
			.any(|line| line.trim() == "List of devices attached")
		{
			return Err("ADB 기기 목록 형식을 확인할 수 없습니다.".into());
		}

		Ok(parse_devices(&output))
	}

	pub(crate) fn services(&self) -> Result<Vec<Service>, String> {
		let output = self.run(&["mdns", "services"], None, COMMAND_TIMEOUT)?;

		if !output.trim().is_empty() && !output.contains("List of discovered mdns services") {
			let services = parse_services(&output);

			if services.is_empty() && !output.contains("_adb._tcp") {
				return Err("ADB에서 mDNS 검색을 사용할 수 없습니다.".into());
			}

			return Ok(services);
		}

		Ok(parse_services(&output))
	}

	pub(crate) fn pair(&self, endpoint: SocketAddr, code: &str) -> Result<String, String> {
		let output = self.run(&["pair", &endpoint.to_string()], Some(code), PAIR_TIMEOUT)?;

		parse_pairing_instance(&output)
			.map(str::to_owned)
			.ok_or_else(|| {
				"페어링 결과를 확인할 수 없습니다. 기기에서 새 코드와 주소를 확인해 주세요.".into()
			})
	}

	pub(crate) fn connect(&self, endpoint: SocketAddr) -> Result<(), String> {
		let output = self.run(&["connect", &endpoint.to_string()], None, COMMAND_TIMEOUT)?;

		if output.lines().any(|line| {
			let line = line.trim();
			line.starts_with("connected to ") || line.starts_with("already connected to ")
		}) {
			return Ok(());
		}

		Err(format!("{endpoint} 연결에 실패했습니다. {}", output.trim()))
	}

	pub(crate) fn disconnect(&self, target: &str) -> Result<(), String> {
		let output = self.run(&["disconnect", target], None, COMMAND_TIMEOUT)?;

		if output
			.lines()
			.any(|line| line.trim().starts_with("disconnected "))
		{
			return Ok(());
		}

		Err(format!(
			"ADB 연결 해제를 확인할 수 없습니다. {}",
			output.trim()
		))
	}

	pub(crate) fn reconnect_usb(&self, serial: &str) -> Result<(), String> {
		self.device_command(serial, &["reconnect"])?;

		Ok(())
	}

	pub(crate) fn product_name(&self, serial: &str) -> Result<Option<String>, String> {
		let output = self.device_command(serial, &["shell",
			"getprop ro.product.marketname; getprop ro.product.vendor.marketname; getprop ro.vendor.product.marketname"])?;

		Ok(parse_product_name(&output))
	}

	pub(crate) fn device_command(&self, serial: &str, args: &[&str]) -> Result<String, String> {
		let mut command = Vec::with_capacity(args.len() + 2);
		command.extend_from_slice(&["-s", serial]);
		command.extend_from_slice(args);

		self.run(&command, None, COMMAND_TIMEOUT)
	}

	fn run(&self, args: &[&str], input: Option<&str>, timeout: Duration) -> Result<String, String> {
		self.run_process(args, input, timeout).map_err(|error| {
			if input.is_some() {
				return if error.kind() == io::ErrorKind::TimedOut {
					"페어링 시간이 초과되었습니다. 기기에서 새 코드를 확인해 주세요.".into()
				} else {
					"페어링에 실패했습니다. ADB 경로, 주소 및 코드를 확인해 주세요.".into()
				};
			}

			if error.kind() == io::ErrorKind::NotFound {
				return "ADB를 찾을 수 없습니다. 설정에서 adb.exe 경로를 지정해 주세요.".into();
			}

			format!("ADB 명령을 완료하지 못했습니다. {error}")
		})
	}

	fn run_process(
		&self,
		args: &[&str],
		input: Option<&str>,
		timeout: Duration,
	) -> io::Result<String> {
		let mut stdout = tempfile::tempfile()?;
		let mut stderr = tempfile::tempfile()?;

		let mut command = Command::new(self.executable);
		command.args(args);
		command
			.stdout(stdout.try_clone()?)
			.stderr(stderr.try_clone()?);
		command.stdin(if input.is_some() {
			Stdio::piped()
		} else {
			Stdio::null()
		});
		hide_console(&mut command);

		let mut child = command.spawn()?;
		let deadline = Instant::now() + timeout;
		let result = wait_for_process(&mut child, input, deadline);

		if let Err(error) = result {
			let _ = child.kill();
			let _ = child.wait();

			return Err(error);
		}

		let status = result?;
		stdout.rewind()?;
		stderr.rewind()?;

		let mut standard_output = Vec::new();
		let mut error_output = Vec::new();
		stdout.take(1024 * 1024).read_to_end(&mut standard_output)?;
		stderr.take(64 * 1024).read_to_end(&mut error_output)?;

		if !status.success() {
			let details = String::from_utf8_lossy(&error_output);

			return Err(io::Error::other(format!("{status} {}", details.trim())));
		}

		Ok(String::from_utf8_lossy(&standard_output).into_owned())
	}
}

pub(crate) fn parse_endpoint(input: &str) -> Option<SocketAddr> {
	let endpoint = input.parse::<SocketAddr>().ok()?;

	(endpoint.port() != 0 && !endpoint.ip().is_unspecified()).then_some(endpoint)
}

fn wait_for_process(
	child: &mut Child,
	input: Option<&str>,
	deadline: Instant,
) -> io::Result<std::process::ExitStatus> {
	if let Some(value) = input {
		let mut stdin = child
			.stdin
			.take()
			.ok_or_else(|| io::Error::other("표준 입력을 열 수 없습니다."))?;
		writeln!(stdin, "{value}")?;
	}

	loop {
		if let Some(status) = child.try_wait()? {
			return Ok(status);
		}

		if Instant::now() >= deadline {
			return Err(io::Error::new(
				io::ErrorKind::TimedOut,
				"응답 시간이 초과되었습니다.",
			));
		}

		thread::sleep(Duration::from_millis(20));
	}
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
	use std::os::windows::process::CommandExt;

	const CREATE_NO_WINDOW: u32 = 0x08000000;
	command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

fn connect_instance(serial: &str) -> Option<&str> {
	let serial = serial.trim_end_matches('.');
	let serial = serial.strip_suffix(".local").unwrap_or(serial);

	serial.strip_suffix(CONNECT_SERVICE)?.strip_suffix('.')
}

fn parse_pairing_instance(output: &str) -> Option<&str> {
	let (_, result) = output.split_once("Successfully paired to ")?;
	let (_, result) = result.split_once("[guid=")?;
	let (instance, _) = result.split_once(']')?;

	(!instance.is_empty()).then_some(instance)
}

fn parse_devices(output: &str) -> Vec<Device> {
	output
		.lines()
		.filter_map(|line| {
			let (serial, details) = line.trim().split_once(char::is_whitespace)?;

			if serial.starts_with('*') || serial == "List" || serial.is_empty() {
				return None;
			}

			let mut fields = details.split_whitespace();
			let state = match fields.next()? {
				"device" => DeviceState::Online,
				"offline" => DeviceState::Offline,
				"unauthorized" => DeviceState::Unauthorized,
				"recovery" | "sideload" | "bootloader" | "rescue" | "no" => DeviceState::Restricted,
				_ => return None,
			};
			let transport = if serial.starts_with("emulator-") {
				Transport::Emulator
			} else if parse_endpoint(serial).is_some() || connect_instance(serial).is_some() {
				Transport::Wifi
			} else {
				Transport::Usb
			};
			let model = fields
				.clone()
				.find_map(|field| field.strip_prefix("model:"))
				.map(normalize);
			let product_name = model
				.as_deref()
				.and_then(known_product_name)
				.map(str::to_owned);
			let transport_id = fields
				.find_map(|field| field.strip_prefix("transport_id:"))
				.and_then(|id| id.parse().ok());

			Some(Device {
				serial: serial.into(),
				state,
				transport,
				model,
				product_name,
				transport_id,
			})
		})
		.collect()
}

fn parse_services(output: &str) -> Vec<Service> {
	let mut services: Vec<_> = output
		.lines()
		.filter_map(|line| {
			let mut fields = line.split_whitespace();
			let instance = fields.next()?;
			let kind = match fields.next()?.trim_end_matches('.') {
				CONNECT_SERVICE => ServiceKind::Connect,
				PAIR_SERVICE => ServiceKind::Pair,
				_ => return None,
			};
			let endpoint = parse_endpoint(fields.next()?)?;

			Some(Service {
				instance: instance.to_owned(),
				kind,
				endpoint,
			})
		})
		.collect();
	services.sort_by(|left, right| {
		(&left.instance, left.endpoint).cmp(&(&right.instance, right.endpoint))
	});
	services.dedup();

	services
}

#[cfg(test)]
mod tests {
	use super::{
		DeviceState, ServiceKind, Transport, parse_devices, parse_pairing_instance, parse_services,
	};

	#[test]
	fn recognizes_devices_and_both_wireless_service_kinds() {
		let devices = parse_devices(
			"List of devices attached\r\nUSB123 device model:Galaxy_Tab\r\nadb-S1-X._adb-tls-connect._tcp offline\r\nemulator-5554 unauthorized\r\n",
		);
		let services = parse_services(
			"List of discovered mdns services\nS1 _adb-tls-pairing._tcp. 192.168.0.1:31111\nS1 _adb-tls-connect._tcp 192.168.0.1:41111\nS1 _adb._tcp 192.168.0.1:5555\n",
		);

		assert_eq!(devices.len(), 3);
		assert_eq!(devices[0].model.as_deref(), Some("Galaxy Tab"));
		assert_eq!(devices[1].state, DeviceState::Offline);
		assert_eq!(devices[1].instance(), Some("adb-S1-X"));
		assert_eq!(devices[2].transport, Transport::Emulator);
		assert_eq!(services.len(), 2);
		assert!(services.iter().any(
			|service| service.kind == ServiceKind::Connect && service.endpoint.port() == 41111
		));
		assert!(
			services.iter().any(
				|service| service.kind == ServiceKind::Pair && service.endpoint.port() == 31111
			)
		);
	}

	#[test]
	fn extracts_pairing_guid_only_on_success() {
		assert_eq!(
			parse_pairing_instance(
				"Enter pairing code: Successfully paired to 192.168.0.1:31111 [guid=adb-S1-X]\n"
			),
			Some("adb-S1-X")
		);
		assert_eq!(
			parse_pairing_instance("Failed: adjudication [guid=adb-S1-X]"),
			None
		);
	}
}
