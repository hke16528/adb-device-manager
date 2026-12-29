use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, Entity, FontWeight, ParentElement, Styled, Window, div};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme, Disableable, Sizable};

use crate::inventory::DeviceKey;
use crate::worker::{Request, endpoint_from_input};

use super::{DeviceManager, Panel};

impl DeviceManager {
	pub(super) fn render_pair(&self, cx: &mut Context<Self>) -> Div {
		div().flex().flex_col().gap_4()
			.child(panel_title("무선 페어링", cx))
			.child(div().text_sm().text_color(cx.theme().muted_foreground)
				.child("Android의 무선 디버깅에서 ‘페어링 코드로 기기 페어링’을 열고 주소와 6자리 코드를 입력하세요."))
			.when(!self.snapshot.pairing_services.is_empty(), |view| {
				view.child(div().flex().flex_col().gap_1()
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("발견된 페어링 주소"))
					.children(self.snapshot.pairing_services.iter().map(|service| {
						let address = service.endpoint.to_string();

						Button::new(format!("pair-{address}")).label(address.clone()).small().justify_start()
							.on_click(cx.listener(move |view, _, window, cx| {
								view.pair_address.update(cx, |state, cx| state.set_value(address.clone(), window, cx));
							}))
					})))
			})
			.child(field("페어링 IP 주소 및 포트", &self.pair_address, self.busy))
			.child(field("페어링 코드", &self.pair_code, self.busy))
			.child(Button::new("submit-pair").primary().label("페어링 시작").disabled(self.busy)
				.on_click(cx.listener(|view, _, window, cx| view.submit_pair(window, cx))))
	}

	pub(super) fn render_connect(&self, cx: &mut Context<Self>) -> Div {
		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title("주소로 연결", cx))
			.child(
				div()
					.text_sm()
					.text_color(cx.theme().muted_foreground)
					.child(
						"페어링된 기기의 무선 디버깅 기본 화면에 표시된 IP 주소와 포트를 입력하세요.",
					),
			)
			.child(field(
				"연결 IP 주소 및 포트",
				&self.connect_address,
				self.busy,
			))
			.child(
				Button::new("submit-address")
					.primary()
					.label("연결")
					.disabled(self.busy)
					.on_click(cx.listener(|view, _, _, cx| {
						let input = view.connect_address.read(cx).value();

						match endpoint_from_input(input.as_str()) {
							Ok(endpoint) => view.request(Request::ConnectAddress(endpoint), cx),
							Err(error) => view.set_error(error, cx),
						}
					})),
			)
	}

	pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> Div {
		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title("설정", cx))
			.child(field("ADB 실행 파일", &self.adb_path, self.busy))
			.child(
				div()
					.text_sm()
					.text_color(cx.theme().muted_foreground)
					.child("비워 두면 시스템 PATH에서 ADB를 찾습니다."),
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
			.child(
				div()
					.text_sm()
					.text_color(cx.theme().muted_foreground)
					.child("비워 두면 시스템 PATH에서 scrcpy를 찾습니다."),
			)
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
				Button::new("save-settings")
					.primary()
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
			)
	}

	pub(super) fn render_registration(
		&self,
		registered: bool,
		key: DeviceKey,
		cx: &mut Context<Self>,
	) -> Div {
		let forget_key = key.clone();
		let has_reverse = !self.snapshot.settings.reverse.rules(&key).is_empty();

		div()
			.flex()
			.flex_col()
			.gap_2()
			.child(field("별칭", &self.alias, self.busy))
			.child(
				div()
					.flex()
					.gap_2()
					.child(
						Button::new("save-registration")
							.small()
							.label(if registered {
								"별칭 저장"
							} else {
								"기기 등록"
							})
							.disabled(self.busy)
							.on_click(cx.listener(move |view, _, _, cx| {
								let alias = view.alias.read(cx).value().to_string();
								view.request(
									Request::Register {
										key: key.clone(),
										alias,
									},
									cx,
								);
							})),
					)
					.when(registered, |view| {
						view.child(
							Button::new("forget-registration")
								.ghost()
								.small()
								.label("등록 삭제")
								.disabled(self.busy)
								.on_click(cx.listener(move |view, _, _, cx| {
									view.request(Request::Forget(forget_key.clone()), cx);
								})),
						)
					}),
			)
			.when(registered && has_reverse, |view| {
				view.child(
					div()
						.text_xs()
						.text_color(cx.theme().muted_foreground)
						.child("등록 삭제 후에도 저장된 리버스는 유지됩니다."),
				)
			})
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

		if code.len() != 6 || !code.bytes().all(|digit| digit.is_ascii_digit()) {
			self.set_error(
				"기기에 표시된 6자리 페어링 코드를 입력해 주세요.".into(),
				cx,
			);

			return;
		}

		self.pair_code
			.update(cx, |state, cx| state.set_value("", window, cx));
		self.request(
			Request::Pair {
				endpoint,
				code: code.to_owned(),
			},
			cx,
		);
	}
}

fn panel_title(title: &'static str, cx: &mut Context<DeviceManager>) -> Div {
	div()
		.flex()
		.items_center()
		.justify_between()
		.gap_2()
		.child(
			div()
				.text_lg()
				.font_weight(FontWeight::SEMIBOLD)
				.child(title),
		)
		.child(
			Button::new("close-panel")
				.ghost()
				.small()
				.label("닫기")
				.on_click(
					cx.listener(|view, _, window, cx| view.open_panel(Panel::Details, window, cx)),
				),
		)
}

fn field(label: &'static str, input: &Entity<InputState>, busy: bool) -> Div {
	div()
		.flex()
		.flex_col()
		.gap_1()
		.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label))
		.child(Input::new(input).aria_label(label).disabled(busy))
}
