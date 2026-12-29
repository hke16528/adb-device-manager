mod reverse;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::{Receiver as EventReceiver, Sender as EventSender};

use crate::adb::{Adb, Device, DeviceState, Service, ServiceKind, Transport, parse_endpoint};
use crate::inventory::{DeviceKey, DeviceRow, Registration, RowStatus, device_rows};
use crate::mirror::{
	self, Controller as MirrorController, Launch as MirrorLaunch, Update as MirrorUpdate,
};
use crate::reconnect::{Progress as ReconnectProgress, Reconnect};
use crate::reverse::{ReversePanel, Rule};
use crate::settings::{Settings, SettingsStore};

use self::reverse::ReverseState;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const MIRROR_POLL_INTERVAL: Duration = Duration::from_millis(150);

pub(crate) enum Request {
	Refresh,
	Pair {
		endpoint: SocketAddr,
		code: String,
	},
	ConnectAddress(SocketAddr),
	Connect(DeviceKey),
	Disconnect(DeviceKey),
	Register {
		key: DeviceKey,
		alias: String,
	},
	Forget(DeviceKey),
	StartMirror(DeviceKey),
	StopMirror(DeviceKey),
	ObserveReverse(Option<DeviceKey>),
	RefreshReverse,
	RestoreReverse(DeviceKey),
	SaveReverse {
		device: DeviceKey,
		original: Option<Rule>,
		rule: Rule,
	},
	DeleteReverse {
		device: DeviceKey,
		rule: Rule,
	},
	SaveSettings {
		adb_path: String,
		auto_reconnect: bool,
		scrcpy_path: String,
		always_on_top: bool,
	},
}

pub(crate) enum Event {
	Snapshot(Box<Snapshot>),
	Operation(Result<String, String>),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Snapshot {
	pub(crate) rows: Vec<DeviceRow>,
	pub(crate) pairing_services: Vec<Service>,
	pub(crate) settings: Settings,
	pub(crate) adb_issue: Option<String>,
	pub(crate) discovery_issue: Option<String>,
	pub(crate) storage_issue: Option<String>,
	pub(crate) mirrors: Vec<MirrorSession>,
	pub(crate) mirror_issue: Option<String>,
	pub(crate) reverse: ReversePanel,
	pub(crate) reconnect: Vec<ReconnectProgress>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MirrorPhase {
	Starting,
	Running,
	Closing,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MirrorSession {
	pub(crate) key: DeviceKey,
	pub(crate) phase: MirrorPhase,
}

pub(crate) struct WorkerChannels {
	pub(crate) requests: Sender<Request>,
	pub(crate) events: EventReceiver<Event>,
	pub(crate) mirror: Sender<mirror::Command>,
}

struct Worker {
	settings: Settings,
	store: Option<SettingsStore>,
	devices: Vec<Device>,
	services: Vec<Service>,
	adb_issue: Option<String>,
	discovery_issue: Option<String>,
	storage_issue: Option<String>,
	reconnect: Reconnect,
	mirror: MirrorController,
	mirrors: Vec<MirrorSession>,
	mirror_issue: Option<String>,
	product_names: HashMap<String, ProductName>,
	reverse: ReverseState,
}

struct ProductName {
	transport_id: Option<u64>,
	name: Option<String>,
}

impl Worker {
	fn new(mirror: MirrorController) -> Self {
		let (store, settings, storage_issue) = match SettingsStore::open() {
			Ok((store, settings)) => (Some(store), settings, None),
			Err(error) => (None, Settings::default(), Some(error)),
		};

		Self {
			settings,
			store,
			devices: Vec::new(),
			services: Vec::new(),
			adb_issue: None,
			discovery_issue: None,
			storage_issue,
			reconnect: Reconnect::default(),
			mirror,
			mirrors: Vec::new(),
			mirror_issue: None,
			product_names: HashMap::new(),
			reverse: ReverseState::default(),
		}
	}

	fn run(mut self, requests: Receiver<Request>, events: EventSender<Event>) {
		let mut previous = None;
		let mut next_poll = Instant::now();

		loop {
			let delay = next_poll.saturating_duration_since(Instant::now());
			let delay = if self.mirrors.is_empty() {
				delay
			} else {
				delay.min(MIRROR_POLL_INTERVAL)
			};
			let operation = match requests.recv_timeout(delay) {
				Ok(request) => {
					let result = self.handle(request);
					self.observe_reconnect();
					next_poll = Instant::now() + POLL_INTERVAL;

					result
				}
				Err(RecvTimeoutError::Timeout) => {
					if Instant::now() >= next_poll {
						self.refresh();
						self.observe_reconnect();
						self.retry_connection();
						self.restore_reverse_on_connection();
						self.refresh_reverse_panel();
						next_poll = Instant::now() + POLL_INTERVAL;
					}

					None
				}
				Err(RecvTimeoutError::Disconnected) => return,
			};
			self.poll_mirrors();

			let snapshot = self.snapshot();

			if previous.as_ref() != Some(&snapshot) || operation.is_some() {
				previous = Some(snapshot.clone());

				if events
					.send_blocking(Event::Snapshot(Box::new(snapshot)))
					.is_err()
				{
					return;
				}
			}

			if let Some(result) = operation
				&& events.send_blocking(Event::Operation(result)).is_err()
			{
				return;
			}
		}
	}

	fn handle(&mut self, request: Request) -> Option<Result<String, String>> {
		Some(match request {
			Request::Refresh => {
				self.refresh();

				self.adb_issue
					.clone()
					.map_or_else(|| Ok("기기 목록을 새로 고쳤습니다.".into()), Err)
			}
			Request::Pair { endpoint, code } => self.pair(endpoint, &code),
			Request::ConnectAddress(endpoint) => self.connect_address(endpoint),
			Request::Connect(key) => self.connect(&key),
			Request::Disconnect(key) => self.disconnect(&key),
			Request::Register { key, alias } => self.register(&key, alias),
			Request::Forget(key) => self.forget(&key),
			Request::StartMirror(key) => self.start_mirror(&key),
			Request::StopMirror(key) => self.stop_mirror(&key),
			Request::ObserveReverse(device) => {
				self.observe_reverse(device);

				return None;
			}
			Request::RefreshReverse => self.refresh_reverse(),
			Request::RestoreReverse(device) => self.restore_reverse(&device),
			Request::SaveReverse {
				device,
				original,
				rule,
			} => self.save_reverse(&device, original, rule),
			Request::DeleteReverse { device, rule } => self.delete_reverse(&device, rule),
			Request::SaveSettings {
				adb_path,
				auto_reconnect,
				scrcpy_path,
				always_on_top,
			} => self.save_settings(adb_path, auto_reconnect, scrcpy_path, always_on_top),
		})
	}

	fn refresh(&mut self) {
		self.refresh_devices();

		if self.adb_issue.is_some() {
			self.services.clear();
			self.discovery_issue = None;

			return;
		}

		match self.adb().services() {
			Ok(services) => {
				self.services = services;
				self.discovery_issue = None;
			}
			Err(error) => {
				self.services.clear();
				self.discovery_issue = Some(error);
			}
		}

		self.update_registrations();
	}

	fn refresh_devices(&mut self) {
		match self.adb().devices() {
			Ok(mut devices) => {
				self.fill_product_names(&mut devices);
				self.devices = devices;
				self.adb_issue = None;
			}
			Err(error) => {
				self.devices.clear();
				self.adb_issue = Some(error);
			}
		}
	}

	fn fill_product_names(&mut self, devices: &mut [Device]) {
		self.product_names.retain(|serial, cached| {
			devices.iter().any(|device| {
				device.state == DeviceState::Online
					&& device.serial == *serial
					&& device.transport_id == cached.transport_id
			})
		});
		let mut queried = false;

		for device in devices {
			if device.state != DeviceState::Online || device.product_name.is_some() {
				continue;
			}

			if let Some(cached) = self.product_names.get(&device.serial) {
				device.product_name = cached.name.clone();
			} else if !queried {
				let name = self.adb().product_name(&device.serial).ok().flatten();
				device.product_name = name.clone();
				self.product_names.insert(
					device.serial.clone(),
					ProductName {
						transport_id: device.transport_id,
						name,
					},
				);
				queried = true;
			}
		}
	}

	fn update_registrations(&mut self) {
		let mut changed = false;

		for record in &mut self.settings.devices {
			let endpoint = record.key.endpoint(record.endpoint, &self.services);
			let matching_devices = self
				.devices
				.iter()
				.filter(|device| record.key.matches(device, record.endpoint, &self.services));
			let online = matching_devices
				.clone()
				.any(|device| device.state == DeviceState::Online);
			let model = matching_devices
				.clone()
				.filter_map(|device| device.model.as_ref())
				.next();
			let product_name = matching_devices
				.filter_map(|device| device.product_name.as_ref())
				.next();

			if let Some(endpoint) = endpoint
				&& record.endpoint != Some(endpoint)
			{
				record.endpoint = Some(endpoint);
				changed = true;
			}

			if let Some(model) = model
				&& record.model.as_ref() != Some(model)
			{
				record.model = Some(model.clone());
				changed = true;
			}

			if online && !record.reconnect_authorized {
				record.reconnect_authorized = true;
				changed = true;
			}

			if let Some(name) = product_name
				&& record.product_name.as_ref() != Some(name)
			{
				record.product_name = Some(name.clone());
				changed = true;
			}
		}

		if changed {
			self.persist();
		}
	}

	fn pair(&mut self, endpoint: SocketAddr, code: &str) -> Result<String, String> {
		if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
			return Err("기기에 표시된 6자리 페어링 코드를 입력해 주세요.".into());
		}

		if self
			.services
			.iter()
			.any(|service| service.kind == ServiceKind::Connect && service.endpoint == endpoint)
		{
			return Err(
				"무선 디버깅의 페어링 코드 화면에 표시된 주소와 포트를 사용해 주세요.".into(),
			);
		}

		let instance = self.adb().pair(endpoint, code)?;
		let key = DeviceKey::Wifi(instance);
		let mut registration = self.registration(&key, None);
		registration.manually_disconnected = false;
		registration.reconnect_authorized = true;

		self.remember(registration);
		self.reconnect.reset(&key);
		self.refresh();

		if let Some(row) = self.find_row(&key)
			&& row.status != RowStatus::Online
			&& let Some(address) = row.endpoint
			&& let Err(error) = self.connect_to(&key, address)
		{
			return Err(format!("페어링을 완료했습니다. {error}"));
		}

		Ok(self.with_storage_notice("기기를 페어링하고 등록했습니다."))
	}

	fn connect_address(&mut self, endpoint: SocketAddr) -> Result<String, String> {
		let key = DeviceKey::from_endpoint(endpoint, &self.services);
		self.connect_to(&key, endpoint)
	}

	fn connect(&mut self, key: &DeviceKey) -> Result<String, String> {
		self.refresh();

		let row = self
			.find_row(key)
			.ok_or("선택한 기기를 찾을 수 없습니다.")?;

		if row.key.transport() == Transport::Usb
			&& row.status == RowStatus::Offline
			&& let Some(serial) = row.serial
		{
			self.adb().reconnect_usb(&serial)?;
			self.refresh_devices();

			let connected = self
				.find_row(key)
				.is_some_and(|row| row.status == RowStatus::Online);
			let notice = if connected {
				"USB 기기에 다시 연결했습니다."
			} else {
				"ADB에 USB 재연결을 요청했습니다."
			};

			return Ok(notice.into());
		}

		if row.status == RowStatus::Online {
			if row.manually_disconnected {
				let mut registration = row.registration();
				registration.manually_disconnected = false;
				self.remember(registration);
			}

			return Ok(self.with_storage_notice("ADB가 기기에 연결되어 있습니다."));
		}

		let endpoint = row
			.endpoint
			.ok_or("기기의 무선 연결 주소를 찾을 수 없습니다.")?;

		self.connect_to(key, endpoint)
	}

	fn connect_to(&mut self, key: &DeviceKey, endpoint: SocketAddr) -> Result<String, String> {
		if self
			.services
			.iter()
			.any(|service| service.kind == ServiceKind::Pair && service.endpoint == endpoint)
		{
			return Err(
				"기기의 무선 디버깅 기본 화면에 표시된 연결 주소와 포트를 사용해 주세요.".into(),
			);
		}

		self.connect_transport(key, endpoint)?;

		let mut registration = self.registration(key, Some(endpoint));
		registration.manually_disconnected = false;
		self.remember(registration);
		self.reconnect.reset(key);
		self.refresh_devices();
		self.update_registrations();

		let notice = if self
			.find_row(key)
			.is_some_and(|row| row.status == RowStatus::Online)
		{
			"기기에 연결했습니다."
		} else {
			"ADB에 연결을 요청했습니다. 기기의 연결 상태를 확인하는 중입니다."
		};

		Ok(self.with_storage_notice(notice))
	}

	fn connect_transport(&self, key: &DeviceKey, endpoint: SocketAddr) -> Result<(), String> {
		let offline = self.devices.iter().find(|device| {
			device.state == DeviceState::Offline
				&& key.matches(device, Some(endpoint), &self.services)
		});

		if let Some(device) = offline {
			self.adb().disconnect(&device.serial)?;
		}

		self.adb().connect(endpoint)
	}

	fn disconnect(&mut self, key: &DeviceKey) -> Result<String, String> {
		if key.transport() != Transport::Wifi {
			return Err("무선 ADB 연결만 해제할 수 있습니다.".into());
		}

		let row = self
			.find_row(key)
			.ok_or("선택한 기기를 찾을 수 없습니다.")?;
		let targets: Vec<_> = self
			.devices
			.iter()
			.filter(|device| key.matches(device, row.endpoint, &self.services))
			.map(|device| device.serial.clone())
			.collect();
		let mut registration = row.registration();
		registration.manually_disconnected = true;

		self.remember(registration);
		self.reconnect.reset(key);

		let failures: Vec<_> = targets
			.iter()
			.filter_map(|serial| self.adb().disconnect(serial).err())
			.collect();
		self.refresh_devices();

		if self.adb_issue.is_some() || self.find_row(key).is_some_and(|row| row.serial.is_some()) {
			let details = failures.first().map_or("", String::as_str);

			return Err(format!("무선 연결 해제를 확인할 수 없습니다. {details}"));
		}

		Ok(self.with_storage_notice("무선 연결을 해제하고 앱의 자동 재연결을 중지했습니다."))
	}

	fn register(&mut self, key: &DeviceKey, alias: String) -> Result<String, String> {
		let alias = alias.trim();

		if alias.chars().count() > 60 {
			return Err("별칭은 60자 이내로 입력해 주세요.".into());
		}

		let row = self
			.find_row(key)
			.ok_or("선택한 기기를 찾을 수 없습니다.")?;
		let mut registration = row.registration();
		registration.alias = alias.to_owned();

		self.remember(registration);

		self.saved_notice("기기 등록 정보를 저장했습니다.")
	}

	fn forget(&mut self, key: &DeviceKey) -> Result<String, String> {
		self.settings.devices.retain(|record| record.key != *key);
		self.reconnect.reset(key);
		self.persist();

		self.saved_notice("기기 등록을 삭제했습니다.")
	}

	fn save_settings(
		&mut self,
		adb_path: String,
		auto_reconnect: bool,
		scrcpy_path: String,
		always_on_top: bool,
	) -> Result<String, String> {
		let adb_path = adb_path.trim();
		let scrcpy_path = scrcpy_path.trim();

		if !adb_path.is_empty() {
			let path = Path::new(adb_path);

			if !path.is_absolute() || !path.is_file() {
				return Err("ADB 실행 파일의 전체 경로를 입력해 주세요.".into());
			}

			if cfg!(windows)
				&& !path
					.extension()
					.is_some_and(|suffix| suffix.eq_ignore_ascii_case("exe"))
			{
				return Err("Windows용 adb.exe 파일을 지정해 주세요.".into());
			}

			Adb::new(adb_path).devices()?;
		}

		if !scrcpy_path.is_empty() && mirror::resolve_executable(scrcpy_path, "scrcpy").is_none() {
			return Err("scrcpy 실행 파일의 전체 경로를 입력해 주세요.".into());
		}

		if self.settings.adb_path != adb_path || self.settings.auto_reconnect != auto_reconnect {
			self.reconnect.clear();
		}

		self.settings.adb_path = adb_path.to_owned();
		self.settings.auto_reconnect = auto_reconnect;
		self.settings.mirror.executable = scrcpy_path.to_owned();
		self.settings.mirror.always_on_top = always_on_top;
		self.persist();
		self.refresh();

		self.saved_notice("설정을 저장했습니다.")
	}

	fn start_mirror(&mut self, key: &DeviceKey) -> Result<String, String> {
		if self.mirrors.iter().any(|session| session.key == *key) {
			return Err("선택한 기기의 미러링이 이미 열려 있거나 시작 중입니다.".into());
		}

		self.refresh_devices();

		let row = self
			.find_row(key)
			.filter(|row| row.status == RowStatus::Online)
			.ok_or("ADB에 연결된 기기를 선택해 주세요.")?;
		let title = row
			.title()
			.chars()
			.filter(|character| !character.is_control())
			.take(60)
			.collect::<String>();
		let serial = row.serial.ok_or("기기의 ADB 식별자를 찾을 수 없습니다.")?;
		let adb_path = mirror::resolve_executable(&self.settings.adb_path, "adb")
			.ok_or("미러링에서 사용할 ADB 경로를 설정해 주세요.")?;
		let executable = mirror::resolve_executable(&self.settings.mirror.executable, "scrcpy")
			.ok_or("설정에서 scrcpy.exe 경로를 지정해 주세요.")?;

		self.mirror.send(mirror::Command::Launch(MirrorLaunch {
			key: key.clone(),
			serial,
			title: format!("{title} · 미러링"),
			adb_path,
			executable,
			always_on_top: self.settings.mirror.always_on_top,
			placement: self.settings.mirror.placement(key),
		}))?;
		self.mirrors.push(MirrorSession {
			key: key.clone(),
			phase: MirrorPhase::Starting,
		});
		self.mirror_issue = None;

		Ok("선택한 기기의 미러링을 시작합니다.".into())
	}

	fn stop_mirror(&mut self, key: &DeviceKey) -> Result<String, String> {
		let session = self
			.mirrors
			.iter_mut()
			.find(|session| session.key == *key)
			.ok_or("선택한 기기의 미러링 창을 찾을 수 없습니다.")?;
		self.mirror.send(mirror::Command::Close(key.clone()))?;
		session.phase = MirrorPhase::Closing;

		Ok("미러링 창을 닫는 중입니다.".into())
	}

	fn poll_mirrors(&mut self) {
		let mut changed = false;

		while let Ok(update) = self.mirror.updates.try_recv() {
			match update {
				MirrorUpdate::Started(key) => {
					if let Some(session) =
						self.mirrors.iter_mut().find(|session| session.key == key)
						&& session.phase == MirrorPhase::Starting
					{
						session.phase = MirrorPhase::Running;
					}
				}
				MirrorUpdate::Placement(key, placement) => {
					changed |= self.settings.mirror.remember(key, placement);
				}
				MirrorUpdate::Closed(key, error) => {
					self.mirrors.retain(|session| session.key != key);
					self.mirror_issue = error;
				}
				#[cfg(windows)]
				MirrorUpdate::HotkeyUnavailable(error) => self.mirror_issue = Some(error),
			}
		}

		if changed {
			self.persist();
		}
	}

	fn observe_reconnect(&mut self) {
		if !self.settings.auto_reconnect {
			return;
		}

		let rows = self.rows();
		let services = (self.adb_issue.is_none() && self.discovery_issue.is_none())
			.then_some(self.services.as_slice());
		self.reconnect.observe(&rows, services, Instant::now());
	}

	fn retry_connection(&mut self) {
		if !self.settings.auto_reconnect || self.adb_issue.is_some() {
			return;
		}

		let rows = self.rows();
		let Some((key, address)) = self.reconnect.next(&rows, Instant::now()) else {
			return;
		};

		let result = self.connect_transport(&key, address).and_then(|()| {
			self.refresh_devices();
			let connected = self
				.find_row(&key)
				.is_some_and(|row| row.status == RowStatus::Online);

			if connected {
				return Ok(());
			}

			Err(self.adb_issue.clone().unwrap_or_else(|| {
				"ADB가 연결 요청을 수락했습니다. 기기의 연결 상태를 확인하지 못했습니다.".into()
			}))
		});
		self.reconnect.finish(&key, result, Instant::now());
		self.observe_reconnect();
	}

	fn registration(&self, key: &DeviceKey, endpoint: Option<SocketAddr>) -> Registration {
		let mut registration = self.find_row(key).map_or_else(
			|| Registration {
				key: key.clone(),
				alias: String::new(),
				model: None,
				product_name: None,
				endpoint,
				manually_disconnected: false,
				reconnect_authorized: false,
			},
			|row| row.registration(),
		);
		registration.endpoint = endpoint.or(registration.endpoint);

		registration
	}

	fn remember(&mut self, registration: Registration) {
		if let Some(stored) = self
			.settings
			.devices
			.iter_mut()
			.find(|record| record.key == registration.key)
		{
			*stored = registration;
		} else {
			self.settings.devices.push(registration);
		}

		self.persist();
	}

	fn persist(&mut self) {
		if let Some(store) = &self.store {
			self.storage_issue = store.save(&self.settings).err();
		}
	}

	fn with_storage_notice(&self, notice: &str) -> String {
		if let Some(issue) = &self.storage_issue {
			return format!("{notice} 디스크 저장은 완료되지 않았습니다. {issue}");
		}

		notice.to_owned()
	}

	fn saved_notice(&self, notice: &str) -> Result<String, String> {
		match &self.storage_issue {
			Some(issue) => Err(format!(
				"현재 실행에만 반영했습니다. 디스크 저장 실패. {issue}"
			)),
			None => Ok(notice.to_owned()),
		}
	}

	fn adb(&self) -> Adb<'_> {
		Adb::new(self.settings.adb_executable())
	}

	fn find_row(&self, key: &DeviceKey) -> Option<DeviceRow> {
		self.rows().into_iter().find(|row| row.key == *key)
	}

	fn rows(&self) -> Vec<DeviceRow> {
		device_rows(
			&self.settings.devices,
			&self.devices,
			&self.services,
			self.adb_issue.is_none(),
		)
	}

	fn snapshot(&self) -> Snapshot {
		let rows = self.rows();
		let reconnect = self.reconnect.progress(&rows, Instant::now());

		Snapshot {
			rows,
			pairing_services: self
				.services
				.iter()
				.filter(|service| service.kind == ServiceKind::Pair)
				.cloned()
				.collect(),
			settings: self.settings.clone(),
			adb_issue: self.adb_issue.clone(),
			discovery_issue: self.discovery_issue.clone(),
			storage_issue: self.storage_issue.clone(),
			mirrors: self.mirrors.clone(),
			mirror_issue: self.mirror_issue.clone(),
			reverse: self.reverse.panel.clone(),
			reconnect,
		}
	}
}

pub(crate) fn start() -> std::io::Result<WorkerChannels> {
	let (request_tx, request_rx) = mpsc::channel();
	let (event_tx, event_rx) = async_channel::unbounded();
	let mirror = MirrorController::start()?;
	let mirror_tx = mirror.sender();
	thread::Builder::new()
		.name("adb-worker".into())
		.spawn(move || Worker::new(mirror).run(request_rx, event_tx))?;

	Ok(WorkerChannels {
		requests: request_tx,
		events: event_rx,
		mirror: mirror_tx,
	})
}

pub(crate) fn endpoint_from_input(input: &str) -> Result<SocketAddr, String> {
	parse_endpoint(input.trim())
		.ok_or_else(|| "IP 주소와 포트를 함께 입력해 주세요. 예시 192.168.0.10:37099".into())
}
