use std::collections::HashSet;
use std::env;
use std::ffi::OsStr;
use std::io::{self, Read, Seek, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::device_model::{known_product_name, normalize, parse_product_name};
use crate::tool_path::resolve_executable;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const INPUT_METHOD_TIMEOUT: Duration = Duration::from_secs(2);
const PAIR_TIMEOUT: Duration = Duration::from_secs(20);
const PAIRED_GUIDS_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OUTPUT_BYTES: u64 = 1024 * 1024;
const ADB_NOT_FOUND: &str = "ADB 실행 파일을 찾을 수 없습니다. 함께 설치된 ADB, 시스템 PATH 또는 설정의 전체 경로를 확인해 주세요.";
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

pub(crate) struct Adb {
	executable: Option<PathBuf>,
}

impl Device {
	pub(crate) fn endpoint(&self) -> Option<SocketAddr> {
		parse_endpoint(&self.serial)
	}

	pub(crate) fn instance(&self) -> Option<&str> {
		connect_instance(&self.serial)
	}
}

impl Adb {
	pub(crate) fn new(configured: &str) -> Self {
		Self {
			executable: resolve_executable(configured, "adb"),
		}
	}

	pub(crate) fn executable(&self) -> Result<&Path, &'static str> {
		self.executable.as_deref().ok_or(ADB_NOT_FOUND)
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

	pub(crate) fn paired_guids(&self) -> Option<HashSet<String>> {
		let socket = env::var_os("ADB_SERVER_SOCKET");
		let address = env::var_os("ANDROID_ADB_SERVER_ADDRESS");

		if !is_local_adb_server(socket.as_deref(), address.as_deref()) {
			return None;
		}

		let output = self
			.run(
				&["mdns", "list-known-hosts", "--proto-text"],
				None,
				PAIRED_GUIDS_TIMEOUT,
			)
			.ok()?;

		if output.len() as u64 >= MAX_OUTPUT_BYTES {
			return None;
		}

		parse_paired_guids(&output)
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

	pub(crate) fn default_input_method(&self, serial: &str) -> Option<String> {
		let args = [
			"-s",
			serial,
			"shell",
			"settings",
			"get",
			"secure",
			"default_input_method",
		];
		let output = self.run(&args, None, INPUT_METHOD_TIMEOUT).ok()?;

		parse_input_method_component(&output).map(str::to_owned)
	}

	pub(crate) fn device_command(&self, serial: &str, args: &[&str]) -> Result<String, String> {
		let mut command = Vec::with_capacity(args.len() + 2);
		command.extend_from_slice(&["-s", serial]);
		command.extend_from_slice(args);

		self.run(&command, None, COMMAND_TIMEOUT)
	}

	fn run(&self, args: &[&str], input: Option<&str>, timeout: Duration) -> Result<String, String> {
		let executable = self.executable()?;

		Self::run_process(executable, args, input, timeout).map_err(|error| {
			if error.kind() == io::ErrorKind::NotFound {
				return ADB_NOT_FOUND.into();
			}

			if input.is_some() {
				return if error.kind() == io::ErrorKind::TimedOut {
					"페어링 시간이 초과되었습니다. 기기에서 새 코드를 확인해 주세요.".into()
				} else {
					"페어링에 실패했습니다. ADB 경로, 주소 및 코드를 확인해 주세요.".into()
				};
			}

			format!("ADB 명령을 완료하지 못했습니다. {error}")
		})
	}

	fn run_process(
		executable: &Path,
		args: &[&str],
		input: Option<&str>,
		timeout: Duration,
	) -> io::Result<String> {
		let mut stdout = tempfile::tempfile()?;
		let mut stderr = tempfile::tempfile()?;

		let mut command = Command::new(executable);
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
		stdout
			.take(MAX_OUTPUT_BYTES)
			.read_to_end(&mut standard_output)?;
		stderr.take(64 * 1024).read_to_end(&mut error_output)?;

		if !status.success() {
			let details = String::from_utf8_lossy(&error_output);

			return Err(io::Error::other(format!("{status} {}", details.trim())));
		}

		Ok(String::from_utf8_lossy(&standard_output).into_owned())
	}
}

fn is_local_adb_server(socket: Option<&OsStr>, address: Option<&OsStr>) -> bool {
	if let Some(socket) = socket {
		let Some(tcp) = socket
			.to_str()
			.and_then(|socket| socket.strip_prefix("tcp:"))
		else {
			return false;
		};

		return tcp.parse::<u16>().is_ok()
			|| tcp
				.rsplit_once(':')
				.is_some_and(|(host, port)| port.parse::<u16>().is_ok() && is_loopback_host(host));
	}

	address.is_none_or(|host| host.to_str().is_some_and(is_loopback_host))
}

fn is_loopback_host(host: &str) -> bool {
	let host = host
		.strip_prefix('[')
		.and_then(|host| host.strip_suffix(']'))
		.unwrap_or(host);

	host.eq_ignore_ascii_case("localhost")
		|| host
			.parse::<IpAddr>()
			.is_ok_and(|address| address.is_loopback())
}

fn parse_paired_guids(output: &str) -> Option<HashSet<String>> {
	let mut guids = HashSet::new();
	let mut lines = output
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty());

	while let Some(block) = lines.next() {
		if block != "host_infos {" {
			return None;
		}

		let value = lines.next()?.strip_prefix("guid:")?.trim();
		let guid: String = serde_json::from_str(value).ok()?;

		if guid.is_empty() || guid.contains(char::is_control) || guid.contains('\u{fffd}') {
			return None;
		}

		if lines.next()? != "}" {
			return None;
		}

		guids.insert(guid);
	}

	Some(guids)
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

pub(crate) fn connect_instance(serial: &str) -> Option<&str> {
	let serial = serial.trim_end_matches('.');
	let serial = serial.strip_suffix(".local").unwrap_or(serial);

	serial.strip_suffix(CONNECT_SERVICE)?.strip_suffix('.')
}

fn parse_input_method_component(output: &str) -> Option<&str> {
	let component = output.trim();
	let (package, service) = component.split_once('/')?;

	(!package.is_empty() && !service.is_empty() && !component.contains(char::is_whitespace))
		.then_some(component)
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
	use std::collections::HashSet;
	use std::ffi::OsStr;

	use super::{
		DeviceState, ServiceKind, Transport, is_local_adb_server, parse_devices,
		parse_input_method_component, parse_paired_guids, parse_pairing_instance, parse_services,
	};

	#[test]
	fn accepts_one_valid_input_method_component() {
		let gboard = "com.google.android.inputmethod.latin/com.android.inputmethod.latin.LatinIME";
		let samsung = "com.samsung.android.honeyboard/.service.HoneyBoardService";

		assert_eq!(
			parse_input_method_component(&format!("{gboard}\r\n")),
			Some(gboard)
		);
		assert_eq!(parse_input_method_component(samsung), Some(samsung));

		for output in [
			"",
			"null\r\n",
			"com.example/",
			"/.Service",
			"com.example/.Service\nERROR",
		] {
			assert_eq!(parse_input_method_component(output), None);
		}
	}

	#[test]
	fn parses_adb_protobuf_text_with_exact_guids_and_accepts_empty_results() {
		let output = "host_infos {\r\n  guid: \"adb-Aa\"\r\n}\r\nhost_infos {\r\n  guid: \"adb-Bb\"\r\n}\r\n";

		assert_eq!(
			parse_paired_guids(output),
			Some(HashSet::from(["adb-Aa".to_owned(), "adb-Bb".to_owned()])),
		);
		assert_eq!(parse_paired_guids(""), Some(HashSet::new()));
		assert_eq!(parse_paired_guids("Known mDNS hosts:\nadb-Aa\n"), None);
		assert_eq!(
			parse_paired_guids("host_infos {\n  guid: \"adb-Aa\"\n"),
			None
		);
		assert_eq!(parse_paired_guids("host_infos {\n  guid: \"\"\n}\n"), None);
	}

	#[test]
	fn uses_local_records_only_for_local_adb_servers() {
		assert!(is_local_adb_server(None, None));
		assert!(is_local_adb_server(None, Some(OsStr::new("127.0.0.1"))));
		assert!(is_local_adb_server(
			Some(OsStr::new("tcp:[::1]:5037")),
			None
		));
		assert!(is_local_adb_server(
			Some(OsStr::new("tcp:5037")),
			Some(OsStr::new("192.0.2.12")),
		));
		assert!(!is_local_adb_server(None, Some(OsStr::new("192.0.2.12"))));
		assert!(!is_local_adb_server(
			Some(OsStr::new("tcp:192.0.2.12:5037")),
			Some(OsStr::new("localhost")),
		));
	}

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
