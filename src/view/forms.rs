use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, Entity, FontWeight, ParentElement, Styled, Window, div};
use gpui_component::Disableable;
use gpui_component::input::{Input, InputState};
use gpui_component::switch::Switch;

use crate::inventory::DeviceKey;
use crate::worker::{Request, endpoint_from_input};

use super::details::{panel_title, surface};
use super::pairing::{PairAddressInput, PairTarget};
use super::theme::{ButtonTone, Palette, button};
use super::{DeviceManager, Panel};

impl DeviceManager {
	pub(super) fn render_pair(&self, cx: &mut Context<Self>) -> Div {
		let colors = Palette::new(cx);
		let services = &self.snapshot.pairing_services;
		let addresses: Vec<_> = match &self.pair_target {
			Some(target) => target.candidates(services),
			None => services.iter().map(|service| service.endpoint).collect(),
		};

		surface(colors)
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title(
				"무선 페어링",
				self.selected_row().is_some(),
				cx,
			))
			.when_some(self.pair_target.as_ref(), |view, target| {
				view.child(
					div()
						.text_sm()
						.font_weight(FontWeight::SEMIBOLD)
						.child(format!("대상 기기 · {}", target.title)),
				)
			})
			.child(div().text_color(colors.muted).child(
				"Android의 무선 디버깅에서 ‘페어링 코드로 기기 페어링’을 열고 주소와 6자리 코드를 입력하세요.",
			))
			.when(self.pair_target.is_some() && addresses.is_empty(), |view| {
				view.child(div().text_sm().text_color(colors.muted).child(
					"이 기기의 페어링 주소를 기다리는 중입니다. 기기에 표시된 주소를 직접 입력할 수도 있습니다.",
				))
			})
			.when(self.pair_target.is_some() && addresses.len() > 1, |view| {
				view.child(div().text_sm().text_color(colors.muted).child(
					"발견된 후보 중 기기 화면에 표시된 주소와 포트가 일치하는 항목을 선택하세요.",
				))
			})
			.when(!addresses.is_empty(), |view| {
				view.child(
					div()
						.flex()
						.flex_col()
						.gap_1()
						.child(
							div()
								.text_sm()
								.font_weight(FontWeight::SEMIBOLD)
								.child("발견된 페어링 주소"),
						)
						.children(addresses.into_iter().map(|endpoint| {
							let address = endpoint.to_string();

							button(format!("pair-{address}"), ButtonTone::Secondary, colors, cx)
								.label(address)
								.justify_start()
								.disabled(self.busy)
								.on_click(cx.listener(move |view, _, window, cx| {
									view.choose_pair_address(endpoint, window, cx);
								}))
						})),
				)
			})
			.child(field(
				"페어링 IP 주소 및 포트",
				&self.pair_address,
				self.busy,
			))
			.child(field("페어링 코드", &self.pair_code, self.busy))
			.child(
				div().flex().child(
					button("submit-pair", ButtonTone::Primary, colors, cx)
						.label("페어링 시작")
						.disabled(self.busy)
						.on_click(cx.listener(|view, _, window, cx| view.submit_pair(window, cx))),
				),
			)
	}

	pub(super) fn open_general_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.pair_target.take().is_some() {
			self.clear_pair_input(true, window, cx);
			self.pair_address
				.update(cx, |state, cx| state.focus(window, cx));
		}

		self.open_panel(Panel::Pair, window, cx);
	}

	pub(super) fn open_device_pair(
		&mut self,
		key: &DeviceKey,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let Some(target) = self
			.snapshot
			.rows
			.iter()
			.find(|row| &row.key == key)
			.and_then(|row| {
				self.snapshot
					.pairing_guid(row)
					.map(|guid| PairTarget::from_row(row, guid))
			})
		else {
			self.set_error("선택한 무선 기기를 다시 확인해 주세요.".into(), cx);

			return;
		};

		self.pair_target = Some(target);
		self.clear_pair_input(true, window, cx);
		self.open_panel(Panel::Pair, window, cx);
		self.sync_pair_address(window, cx);

		if !self.pair_address.read(cx).value().is_empty() {
			self.pair_code
				.update(cx, |state, cx| state.focus(window, cx));
		}
	}

	pub(super) fn sync_pair_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.panel == Panel::Pair
			&& !self.busy
			&& let Some(target) = &mut self.pair_target
		{
			target.update_connection(&self.snapshot.rows);

			if let Some(endpoint) = target.prefill(&self.snapshot.pairing_services) {
				self.pair_address.update(cx, |state, cx| {
					state.set_value(endpoint.to_string(), window, cx)
				});
			}
		}
	}

	pub(super) fn clear_pair_input(
		&mut self,
		clear_address: bool,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if clear_address {
			self.pair_address
				.update(cx, |state, cx| state.set_value("", window, cx));
		}

		self.pair_code
			.update(cx, |state, cx| state.set_value("", window, cx));
	}

	fn choose_pair_address(
		&mut self,
		endpoint: SocketAddr,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		let address = endpoint.to_string();

		if let Some(target) = &mut self.pair_target {
			if !target
				.candidates(&self.snapshot.pairing_services)
				.contains(&endpoint)
			{
				self.set_error(
					"페어링 주소가 바뀌었습니다. 기기 화면의 주소를 확인해 주세요.".into(),
					cx,
				);

				return;
			}

			target.set_address_input(PairAddressInput::Discovered);

			if self.pair_address.read(cx).value().as_str() != address {
				self.clear_pair_input(false, window, cx);
			}
		}

		self.pair_address
			.update(cx, |state, cx| state.set_value(address, window, cx));

		if self.pair_target.is_some() {
			self.pair_code
				.update(cx, |state, cx| state.focus(window, cx));
		}
	}

	pub(super) fn render_connect(&self, cx: &mut Context<Self>) -> Div {
		let colors = Palette::new(cx);

		surface(colors)
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title(
				"주소로 연결",
				self.selected_row().is_some(),
				cx,
			))
			.child(div().text_sm().text_color(colors.muted).child(
				"페어링된 기기의 무선 디버깅 기본 화면에 표시된 IP 주소와 포트를 입력하세요.",
			))
			.child(field(
				"연결 IP 주소 및 포트",
				&self.connect_address,
				self.busy,
			))
			.child(
				div().flex().child(
					button("submit-address", ButtonTone::Primary, colors, cx)
						.label("연결")
						.disabled(self.busy)
						.on_click(cx.listener(|view, _, _, cx| {
							let input = view.connect_address.read(cx).value();

							match endpoint_from_input(input.as_str()) {
								Ok(endpoint) => view.request(Request::ConnectAddress(endpoint), cx),
								Err(error) => view.set_error(error, cx),
							}
						})),
				),
			)
	}

	pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> Div {
		let colors = Palette::new(cx);

		surface(colors)
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title("설정", self.selected_row().is_some(), cx))
			.child(field("ADB 실행 파일", &self.adb_path, self.busy))
			.child(
				div().text_sm().text_color(colors.muted).child(
					"비워 두면 함께 설치된 ADB를 먼저 찾고, 없으면 시스템 PATH를 검색합니다.",
				),
			)
			.child(
				Switch::new("auto-reconnect")
					.label("등록된 무선 기기 자동 재연결")
					.checked(self.auto_reconnect)
					.disabled(self.busy)
					.on_change(cx.listener(|view, checked: &bool, _, cx| {
						view.auto_reconnect = *checked;
						cx.notify();
					})),
			)
			.child(field("scrcpy 실행 파일", &self.scrcpy_path, self.busy))
			.child(div().text_sm().text_color(colors.muted).child(
				"비워 두면 함께 설치된 scrcpy를 먼저 찾고, 없으면 시스템 PATH를 검색합니다.",
			))
			.child(
				Switch::new("mirror-always-on-top")
					.label("새 미러링 창을 항상 위에 표시")
					.checked(self.always_on_top)
					.disabled(self.busy)
					.on_change(cx.listener(|view, checked: &bool, _, cx| {
						view.always_on_top = *checked;
						cx.notify();
					})),
			)
			.child(
				div().flex().child(
					button("save-settings", ButtonTone::Primary, colors, cx)
						.label("설정 저장")
						.disabled(self.busy)
						.on_click(cx.listener(|view, _, _, cx| {
							let adb_path = view.adb_path.read(cx).value().to_string();
							let scrcpy_path = view.scrcpy_path.read(cx).value().to_string();
							view.request(
								Request::SaveSettings {
									adb_path,
									auto_reconnect: view.auto_reconnect,
									scrcpy_path,
									always_on_top: view.always_on_top,
								},
								cx,
							);
						})),
				),
			)
	}

	fn submit_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let address = self.pair_address.read(cx).value();
		let code = self.pair_code.read(cx).value();
		let code = code.trim();
		let endpoint = match endpoint_from_input(address.as_str()) {
			Ok(endpoint) => endpoint,
			Err(error) => {
				self.set_error(error, cx);
				return;
			}
		};

		if let Some(target) = &self.pair_target
			&& let Err(error) = target.validate_endpoint(&self.snapshot.pairing_services, endpoint)
		{
			self.set_error(error.into(), cx);

			return;
		}

		if code.len() != 6 || !code.bytes().all(|digit| digit.is_ascii_digit()) {
			self.set_error(
				"기기에 표시된 6자리 페어링 코드를 입력해 주세요.".into(),
				cx,
			);

			return;
		}

		self.pair_code
			.update(cx, |state, cx| state.set_value("", window, cx));

		if self.pair_target.is_some() {
			self.pair_code
				.update(cx, |state, cx| state.focus(window, cx));
		}

		self.request(
			Request::Pair {
				endpoint,
				code: code.to_owned(),
			},
			cx,
		);
	}
}

fn field(label: &'static str, input: &Entity<InputState>, busy: bool) -> Div {
	div()
		.flex()
		.flex_col()
		.gap_1()
		.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
		.child(Input::new(input).aria_label(label).disabled(busy))
}
use std::net::SocketAddr;
