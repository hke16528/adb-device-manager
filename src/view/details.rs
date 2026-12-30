use gpui::prelude::FluentBuilder;
use gpui::{
	Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
	StatefulInteractiveElement, Styled, div, px, svg,
};
use gpui_component::Disableable;
use gpui_component::tooltip::Tooltip;

use crate::adb::Transport;
use crate::inventory::{DeviceRow, RowStatus};
use crate::mirror::LanguageShortcut;
use crate::reconnect::{Phase, Progress, Trigger};
use crate::worker::{MirrorPhase, PairingStatus, Request};

use super::layout::{status_badge, transport_label};
use super::pairing::pairing_label;
use super::theme::{ButtonTone, Palette, button, icon};
use super::{DeviceManager, Filter, Panel};

impl DeviceManager {
	pub(super) fn render_details(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
		let Some(row) = self.selected_row() else {
			return self.render_unselected(colors, cx);
		};
		let mirror = self
			.snapshot
			.mirrors
			.iter()
			.find(|session| session.key == row.key);
		let subtitle = row.identity_subtitle().join(" · ");
		let full_subtitle = subtitle.clone();
		let pairing = self.snapshot.pairing_status(row);
		let compact_pairing =
			row.status == RowStatus::Online && pairing == Some(PairingStatus::Paired);
		let progress = self
			.snapshot
			.reconnect
			.iter()
			.find(|progress| progress.key == row.key);

		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(
				surface(colors)
					.flex()
					.flex_col()
					.gap_3()
					.child(
						div()
							.flex()
							.items_start()
							.gap_3()
							.child(
								div()
									.flex_1()
									.min_w_0()
									.flex()
									.flex_col()
									.gap_1()
									.child(self.render_device_title(row, colors, cx))
									.when(!subtitle.is_empty(), |view| {
										view.child(
											div()
												.id("selected-device-model")
												.text_color(colors.muted)
												.truncate()
												.tooltip(move |window, cx| {
													Tooltip::new(full_subtitle.clone())
														.build(window, cx)
												})
												.child(subtitle),
										)
									}),
							)
							.child(
								div()
									.pt_1()
									.flex()
									.flex_col()
									.flex_shrink_0()
									.items_end()
									.gap_1()
									.child(status_badge(row.status, colors))
									.when(compact_pairing, |view| {
										view.child(
											div()
												.id("connected-pairing-status")
												.text_xs()
												.text_color(colors.muted)
												.tooltip(|window, cx| {
													Tooltip::new("이 PC의 ADB 기록 기준")
														.build(window, cx)
												})
												.child(pairing_label(PairingStatus::Paired)),
										)
									}),
							),
					)
					.when_some(pairing.filter(|_| !compact_pairing), |view, status| {
						view.child(self.render_pairing_status(row, status, colors, cx))
					})
					.child(self.render_actions(
						row,
						mirror.map(|session| session.phase),
						colors,
						cx,
					))
					.when(
						row.status == RowStatus::Online || mirror.is_some(),
						|view| {
							let language_shortcut = mirror.map(|session| session.language_shortcut);

							view.child(mirror_shortcuts(language_shortcut, colors, cx))
						},
					)
					.when(row.status == RowStatus::Unauthorized, |view| {
						view.child(
							div()
								.text_color(colors.caution)
								.child("기기 화면에서 디버깅을 허용해 주세요."),
						)
					})
					.when(row.manually_disconnected, |view| {
						view.child(
							div()
								.text_color(colors.muted)
								.child("이 기기의 자동 재연결이 중지되었습니다."),
						)
					})
					.when_some(progress, |view, progress| {
						view.child(reconnect_status(progress, colors))
					}),
			)
			.child(self.render_device_info(row, colors, cx))
			.when(
				row.registered
					|| row.status == RowStatus::Online
					|| !self.snapshot.settings.reverse.rules(&row.key).is_empty(),
				|view| view.child(self.render_reverse_summary(row, cx)),
			)
	}

	fn render_pairing_status(
		&self,
		row: &DeviceRow,
		status: PairingStatus,
		colors: Palette,
		cx: &Context<Self>,
	) -> Div {
		let key = row.key.clone();
		let (ink, label, tone) = match status {
			PairingStatus::Paired => (colors.online, "다시 페어링", ButtonTone::Secondary),
			PairingStatus::Unpaired => (colors.caution, "페어링", ButtonTone::Primary),
			PairingStatus::Unknown => (colors.muted, "페어링", ButtonTone::Secondary),
		};

		div()
			.flex()
			.flex_wrap()
			.items_center()
			.justify_between()
			.gap_2()
			.child(
				div()
					.flex()
					.flex_wrap()
					.items_center()
					.gap_2()
					.text_sm()
					.child(
						div()
							.text_color(ink)
							.font_weight(FontWeight::SEMIBOLD)
							.child(pairing_label(status)),
					)
					.child(
						div()
							.text_color(colors.muted)
							.child("이 PC의 ADB 기록 기준"),
					),
			)
			.child(
				button("pair-selected-device", tone, colors, cx)
					.h(px(30.))
					.label(label)
					.disabled(self.busy)
					.on_click(cx.listener(move |view, _, window, cx| {
						view.open_device_pair(&key, window, cx)
					})),
			)
	}

	fn render_unselected(&self, colors: Palette, cx: &Context<Self>) -> Div {
		let hidden_devices = self.filter != Filter::All && !self.snapshot.rows.is_empty();
		let (heading, message) = if self.loading {
			(
				"기기를 확인하는 중",
				"ADB 검색이 완료되면 기기 정보가 표시됩니다.",
			)
		} else if self.snapshot.adb_issue.is_some() {
			(
				"ADB 설정을 확인하세요",
				"ADB 실행 파일의 경로를 확인하면 기기를 검색할 수 있습니다.",
			)
		} else if hidden_devices {
			match self.filter {
				Filter::Online => (
					"연결된 기기가 없습니다",
					"전체 기기에서 연결할 기기를 찾을 수 있습니다.",
				),
				_ => (
					"등록된 기기가 없습니다",
					"전체 기기에서 기기를 선택한 다음 ‘기기 등록’을 누르세요.",
				),
			}
		} else {
			(
				"기기를 연결하세요",
				"Android 기기의 USB 디버깅을 켜거나 무선 페어링을 시작하세요.",
			)
		};

		surface(colors)
			.flex()
			.items_start()
			.gap_4()
			.child(
				div()
					.flex()
					.items_center()
					.justify_center()
					.size(px(46.))
					.rounded(px(12.))
					.bg(colors.pale_accent)
					.child(
						svg()
							.path("icons/monitor-smartphone.svg")
							.size(px(22.))
							.text_color(colors.accent),
					),
			)
			.child(
				div()
					.flex()
					.flex_col()
					.gap_2()
					.min_w_0()
					.child(
						div()
							.text_size(px(17.))
							.font_weight(FontWeight::SEMIBOLD)
							.child(heading),
					)
					.child(div().text_color(colors.muted).child(message))
					.when(hidden_devices, |view| {
						view.child(
							div().flex().child(
								button("show-all-devices", ButtonTone::Secondary, colors, cx)
									.label("전체 기기 보기")
									.on_click(cx.listener(|view, _, _, cx| {
										view.change_filter(Filter::All, cx)
									})),
							),
						)
					}),
			)
	}

	fn render_actions(
		&self,
		row: &DeviceRow,
		mirror: Option<MirrorPhase>,
		colors: Palette,
		cx: &Context<Self>,
	) -> Div {
		let mirror_key = row.key.clone();
		let connect_key = row.key.clone();
		let disconnect_key = row.key.clone();
		let online = row.status == RowStatus::Online;
		let (mirror_label, mirror_enabled) = match mirror {
			Some(MirrorPhase::Starting) => ("미러링 시작 중", false),
			Some(MirrorPhase::Running) => ("미러링 닫기", true),
			Some(MirrorPhase::Closing) => ("미러링 종료 중", false),
			None => ("미러링 열기", online),
		};
		let wifi = row.key.transport() == Transport::Wifi;
		let resume = wifi && online && row.manually_disconnected;
		let reconnect_usb = row.key.transport() == Transport::Usb
			&& row.status == RowStatus::Offline
			&& row.serial.is_some();
		let connect_wifi = wifi
			&& matches!(
				row.status,
				RowStatus::Offline | RowStatus::Disconnected | RowStatus::Discovered
			);
		let mirror_tone = if online || mirror.is_some() {
			ButtonTone::Primary
		} else {
			ButtonTone::Plain
		};
		let unpaired = self.snapshot.pairing_status(row) == Some(PairingStatus::Unpaired);
		let connection_tone = if (reconnect_usb || connect_wifi) && !unpaired {
			ButtonTone::Primary
		} else {
			ButtonTone::Secondary
		};

		div()
			.flex()
			.flex_wrap()
			.items_center()
			.gap_2()
			.when(resume || reconnect_usb || connect_wifi, |view| {
				let label = if resume {
					"재연결 허용"
				} else if reconnect_usb {
					"USB 재연결"
				} else {
					"연결"
				};

				view.child(
					button("device-connect", connection_tone, colors, cx)
						.icon(icon("icons/link.svg"))
						.label(label)
						.disabled(self.busy)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.request(Request::Connect(connect_key.clone()), cx)
						})),
				)
			})
			.child(
				button("mirror-toggle", mirror_tone, colors, cx)
					.icon(icon("icons/monitor.svg"))
					.label(mirror_label)
					.disabled(self.busy || !mirror_enabled)
					.when(!mirror_enabled, |button| button.text_color(colors.muted))
					.on_click(cx.listener(move |view, _, _, cx| {
						let request = if mirror == Some(MirrorPhase::Running) {
							Request::StopMirror(mirror_key.clone())
						} else {
							Request::StartMirror(mirror_key.clone())
						};
						view.request(request, cx);
					})),
			)
			.when(wifi && row.serial.is_some(), |view| {
				view.child(
					button("device-disconnect", ButtonTone::Plain, colors, cx)
						.icon(icon("icons/unplug.svg"))
						.label("연결 해제")
						.disabled(self.busy)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.request(Request::Disconnect(disconnect_key.clone()), cx)
						})),
				)
			})
	}

	fn render_device_info(&self, row: &DeviceRow, colors: Palette, cx: &Context<Self>) -> Div {
		let serial = row.serial.clone().unwrap_or_else(|| row.key.identifier());
		let address = row
			.endpoint
			.map_or_else(|| "주소 확인 중".to_owned(), |address| address.to_string());
		let wifi = row.key.transport() == Transport::Wifi;
		let copied = self.copied_serial.as_deref() == Some(serial.as_str());

		surface(colors)
			.flex()
			.flex_col()
			.gap_2()
			.child(
				div()
					.flex()
					.items_center()
					.justify_between()
					.gap_2()
					.child(
						div()
							.font_weight(FontWeight::BOLD)
							.text_size(px(16.))
							.child("기기 정보"),
					)
					.child(self.render_registration_action(row, colors, cx)),
			)
			.when(self.forget_target.as_ref() == Some(&row.key), |view| {
				view.child(
					div()
						.text_sm()
						.text_color(colors.caution)
						.child("등록 및 별칭을 삭제합니다. 저장된 포트 매핑은 유지됩니다."),
				)
			})
			.child(information(
				"연결 방식",
				transport_label(row.key.transport()),
				colors,
			))
			.when(wifi, |view| {
				view.child(information("연결 주소", address, colors))
			})
			.child(information(
				"ADB 식별자",
				div()
					.min_w_0()
					.flex()
					.items_center()
					.gap_2()
					.justify_between()
					.child(div().flex_1().min_w_0().truncate().child(serial.clone()))
					.child(
						button("copy-serial", ButtonTone::Plain, colors, cx)
							.h(px(28.))
							.flex_shrink_0()
							.icon(icon("icons/copy.svg"))
							.label(if copied { "복사 완료" } else { "복사" })
							.tooltip(serial.clone())
							.on_click(
								cx.listener(move |view, _, _, cx| view.copy_serial(&serial, cx)),
							),
					),
				colors,
			))
	}
}

pub(super) fn surface(colors: Palette) -> Div {
	div()
		.w_full()
		.min_w_0()
		.p_4()
		.rounded(px(14.))
		.bg(colors.surface)
		.border_1()
		.border_color(colors.line)
}

pub(super) fn panel_title(
	title: &'static str,
	has_device: bool,
	cx: &Context<DeviceManager>,
) -> Div {
	let colors = Palette::new(cx);
	let back_label = if has_device {
		"기기 정보"
	} else {
		"닫기"
	};

	div()
		.flex()
		.items_center()
		.justify_between()
		.gap_3()
		.child(
			div()
				.font_weight(FontWeight::BOLD)
				.text_size(px(23.))
				.child(title),
		)
		.child(
			button("return-to-device", ButtonTone::Plain, colors, cx)
				.icon(icon("icons/arrow-left.svg"))
				.label(back_label)
				.tooltip("작업 화면 닫기 (Esc)")
				.on_click(
					cx.listener(|view, _, window, cx| view.open_panel(Panel::Details, window, cx)),
				),
		)
}

fn mirror_shortcuts(
	language_shortcut: Option<LanguageShortcut>,
	colors: Palette,
	cx: &Context<DeviceManager>,
) -> Div {
	let language_key = language_shortcut.map_or("한/영 키", LanguageShortcut::label);
	let group = |label, key| {
		div()
			.flex()
			.items_center()
			.gap_1()
			.flex_shrink_0()
			.child(label)
			.child(keycap(key, colors))
	};

	div().flex().flex_wrap().items_center().gap_x_3().gap_y_1().text_size(px(13.)).text_color(colors.muted)
		.child(div().flex().items_center().gap_2()
			.child(svg().path("icons/keyboard.svg").size(px(16.)).text_color(colors.muted))
			.child(group("한/영 전환", language_key)))
		.child(group("붙여넣기", "Ctrl+V"))
		.child(button("mirror-keyboard-help", ButtonTone::Plain, colors, cx).h(px(24.)).px_1().text_size(px(12.))
			.tooltip("미러링 창의 한/영 키는 상세 화면에 표시된 단축키를 보냅니다. 기기 입력기를 바꿨다면 미러링을 다시 여세요. 왼쪽 Alt+K로 물리 키보드 설정을 열고, 왼쪽 Alt+V로 붙여넣을 수 있습니다.")
			.child(group("키보드 설정", "Alt+K")))
}

fn keycap(key: &'static str, colors: Palette) -> Div {
	div()
		.px_1()
		.py(px(1.))
		.rounded(px(4.))
		.border_1()
		.border_color(colors.line)
		.bg(colors.canvas)
		.text_color(colors.muted)
		.text_size(px(11.))
		.child(key)
}

fn information(label: &'static str, value: impl IntoElement, colors: Palette) -> Div {
	div()
		.flex()
		.items_center()
		.gap_3()
		.min_h(px(31.))
		.border_t_1()
		.border_color(colors.line)
		.child(
			div()
				.w(px(96.))
				.flex_shrink_0()
				.text_color(colors.muted)
				.child(label),
		)
		.child(div().flex_1().min_w_0().child(value))
}

fn reconnect_status(progress: &Progress, colors: Palette) -> Div {
	let phase = match progress.phase {
		Phase::Ready => "다음 연결 준비 중",
		Phase::WaitingToRetry => "다음 시도 대기 중",
		Phase::WaitingForAddress => "무선 연결 주소 확인 중",
		Phase::WaitingForAdb => "ADB 응답 대기 중",
		Phase::WaitingForAuthorization => "디버깅 연결 승인 대기 중",
		Phase::Restricted => "기기 제한 해제 대기 중",
		Phase::Exhausted => "시도 횟수 소진",
	};
	let trigger = match progress.trigger {
		Some(Trigger::AddressChanged) => Some("연결 주소가 바뀌었습니다."),
		Some(Trigger::Rediscovered) => Some("무선 기기를 다시 발견했습니다."),
		None => None,
	};

	div()
		.flex()
		.flex_col()
		.gap_1()
		.px_3()
		.py_2()
		.rounded(px(8.))
		.bg(colors.canvas)
		.text_size(px(13.))
		.child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
			"자동 재연결 {}/{}회 · {phase}",
			progress.used, progress.limit
		)))
		.when_some(trigger, |view, text| {
			view.child(div().text_color(colors.muted).child(text))
		})
		.when_some(progress.error.as_ref(), |view, error| {
			view.child(div().text_color(colors.caution).child(error.clone()))
		})
		.when(progress.phase == Phase::Exhausted, |view| {
			view.child(
				div()
					.text_color(colors.muted)
					.child("무선 디버깅과 주소를 확인하고 ‘연결’ 또는 ‘주소로 연결’을 사용하세요."),
			)
		})
}
