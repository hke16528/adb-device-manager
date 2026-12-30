use gpui::prelude::FluentBuilder;
use gpui::{
	Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Render,
	StatefulInteractiveElement, Styled, Window, div, px, rgb, svg,
};
use gpui_component::button::Button;
use gpui_component::{ActiveTheme, Disableable};

use crate::adb::Transport;
use crate::inventory::{DeviceRow, RowStatus};
use crate::worker::Request;

use super::pairing::pairing_label;
use super::theme::{ButtonTone, Palette, button, icon};
use super::{BackToDevice, DeviceManager, Filter, Panel};

impl DeviceManager {
	fn render_header(&self, colors: Palette, cx: &Context<Self>) -> Div {
		let online = self
			.snapshot
			.rows
			.iter()
			.filter(|row| row.status == RowStatus::Online)
			.count();
		let connected = if self.loading {
			"기기 확인 중".into()
		} else {
			format!("{}대 연결됨", online)
		};

		div()
			.flex()
			.flex_shrink_0()
			.items_center()
			.justify_between()
			.gap_4()
			.h(px(72.))
			.px_6()
			.bg(colors.surface)
			.border_b_1()
			.border_color(colors.line)
			.child(
				div()
					.flex()
					.items_center()
					.gap_3()
					.child(
						div()
							.flex()
							.items_center()
							.justify_center()
							.size(px(38.))
							.rounded(px(10.))
							.bg(rgb(0x245fd3))
							.child(
								svg()
									.path("icons/monitor-smartphone.svg")
									.size(px(21.))
									.text_color(rgb(0xffffff)),
							),
					)
					.child(
						div()
							.text_size(px(23.))
							.font_weight(FontWeight::BOLD)
							.child("기기 관리"),
					)
					.child(
						div()
							.text_size(px(13.))
							.text_color(colors.muted)
							.pl_2()
							.child(connected),
					),
			)
			.child(
				div()
					.flex()
					.items_center()
					.gap_2()
					.child(
						button("connect-address", ButtonTone::Plain, colors, cx)
							.icon(icon("icons/link.svg"))
							.label("주소로 연결")
							.on_click(cx.listener(|view, _, window, cx| {
								view.open_panel(Panel::Connect, window, cx)
							})),
					)
					.child(
						button("pair-device", ButtonTone::Primary, colors, cx)
							.icon(icon("icons/plus.svg"))
							.label("무선 페어링")
							.on_click(cx.listener(|view, _, window, cx| {
								view.open_general_pair(window, cx)
							})),
					)
					.child(
						button("settings", ButtonTone::Plain, colors, cx)
							.size(px(36.))
							.icon(icon("icons/settings.svg"))
							.tooltip("설정")
							.accessibility_label("설정")
							.on_click(cx.listener(|view, _, window, cx| {
								view.open_panel(Panel::Settings, window, cx)
							})),
					),
			)
	}

	fn render_device_list(&self, width: Pixels, colors: Palette, cx: &Context<Self>) -> Div {
		let mut rows = self
			.snapshot
			.rows
			.iter()
			.filter(|row| self.filter.includes(row))
			.peekable();
		let empty = rows.peek().is_none();

		div()
			.w(width)
			.flex_shrink_0()
			.min_h_0()
			.flex()
			.flex_col()
			.bg(colors.surface)
			.border_r_1()
			.border_color(colors.line)
			.child(self.render_filters(colors, cx))
			.child(
				div()
					.id("device-list-scroll")
					.flex_1()
					.min_h_0()
					.overflow_y_scroll()
					.track_scroll(&self.list_scrolls[self.filter.scroll_index()])
					.px_3()
					.py_3()
					.flex()
					.flex_col()
					.gap_2()
					.when(empty, |view| view.child(self.render_empty_list(colors)))
					.children(rows.map(|row| self.render_row(row, colors, cx))),
			)
	}

	fn render_filters(&self, colors: Palette, cx: &Context<Self>) -> Div {
		let filters = [
			(Filter::All, "전체"),
			(Filter::Registered, "등록"),
			(Filter::Online, "연결"),
		];
		let tabs = filters.into_iter().map(|(filter, label)| {
			let count = self
				.snapshot
				.rows
				.iter()
				.filter(|row| filter.includes(row))
				.count();
			let active = self.filter == filter;
			let tone = if active {
				ButtonTone::Secondary
			} else {
				ButtonTone::Plain
			};
			let number_color = if active { colors.accent } else { colors.muted };

			button(label, tone, colors, cx)
				.aria_selected(active)
				.accessibility_label(format!("{label} 기기 {count}대"))
				.h(px(34.))
				.px_2()
				.child(
					div()
						.flex()
						.items_center()
						.gap_1()
						.child(
							div()
								.font_weight(if active {
									FontWeight::SEMIBOLD
								} else {
									FontWeight::NORMAL
								})
								.child(label),
						)
						.child(
							div()
								.text_size(px(12.))
								.text_color(number_color)
								.child(count.to_string()),
						),
				)
				.on_click(cx.listener(move |view, _, _, cx| {
					view.change_filter(filter, cx);
				}))
		});

		div()
			.h(px(60.))
			.px_4()
			.flex()
			.items_center()
			.justify_between()
			.gap_2()
			.border_b_1()
			.border_color(colors.line)
			.child(div().flex().items_center().gap_1().children(tabs))
			.child(
				button("refresh", ButtonTone::Plain, colors, cx)
					.size(px(34.))
					.icon(icon("icons/refresh-cw.svg"))
					.tooltip("기기 목록 새로 고침")
					.accessibility_label("기기 목록 새로 고침")
					.disabled(self.busy)
					.on_click(cx.listener(|view, _, _, cx| view.request(Request::Refresh, cx))),
			)
	}

	fn render_row(&self, row: &DeviceRow, colors: Palette, cx: &Context<Self>) -> Button {
		let selected = self.selection.current.as_ref() == Some(&row.key);
		let key = row.key.clone();
		let transport = row.key.transport();
		let (glyph, tablet) = device_icon(row);
		let (tile_bg, tile_fg) = if tablet {
			(colors.tablet_bg, colors.tablet_fg)
		} else {
			(colors.pale_accent, colors.accent)
		};
		let transport_name = transport_label(transport);
		let pairing = self.snapshot.pairing_status(row).map(pairing_label);
		let accessibility_label = match pairing {
			Some(pairing) => format!(
				"{} · {} · {pairing} (이 PC의 ADB 기록)",
				row.title(),
				status_label(row.status)
			),
			None => format!("{} · {}", row.title(), status_label(row.status)),
		};
		let model_label = row.model_label();
		let model = model_label.filter(|model| *model != row.title());
		let address_priority = transport == Transport::Wifi
			&& !row.registered
			&& model_label.is_none()
			&& row.endpoint.is_some();
		let secondary = model
			.map(str::to_owned)
			.or_else(|| row.endpoint.map(|address| address.to_string()));
		let summary = match secondary {
			Some(value) if address_priority => value,
			Some(value) => format!("{transport_name} · {value}"),
			None => transport_name.to_owned(),
		};

		let tone = if selected {
			ButtonTone::Secondary
		} else {
			ButtonTone::Plain
		};
		let border = if selected {
			colors.accent_border
		} else {
			cx.theme().transparent
		};

		button(format!("device-{:?}", row.key), tone, colors, cx)
			.aria_selected(selected)
			.accessibility_label(accessibility_label)
			.w_full()
			.h(px(78.))
			.flex_shrink_0()
			.px_3()
			.justify_start()
			.rounded(px(12.))
			.border_1()
			.border_color(border)
			.child(
				div()
					.flex()
					.w_full()
					.min_w_0()
					.items_center()
					.gap_3()
					.child(
						div()
							.flex()
							.items_center()
							.justify_center()
							.size(px(42.))
							.flex_shrink_0()
							.rounded(px(10.))
							.bg(tile_bg)
							.child(svg().path(glyph).size(px(21.)).text_color(tile_fg)),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.flex()
							.flex_col()
							.gap_1()
							.text_color(colors.text)
							.child(
								div()
									.flex()
									.items_center()
									.gap_2()
									.min_w_0()
									.child(
										div()
											.flex_1()
											.min_w_0()
											.truncate()
											.text_size(px(15.))
											.font_weight(FontWeight::SEMIBOLD)
											.child(row.title()),
									)
									.child(status_badge(row.status, colors)),
							)
							.child(
								div()
									.flex()
									.items_center()
									.gap_1()
									.min_w_0()
									.text_size(px(13.))
									.text_color(colors.muted)
									.child(
										svg()
											.path(transport_icon(transport))
											.size(px(13.))
											.flex_shrink_0()
											.text_color(colors.muted),
									)
									.child(div().min_w_0().truncate().child(summary))
									.when_some(pairing, |view, label| {
										view.child(div().ml_auto().flex_shrink_0().child(label))
									}),
							),
					),
			)
			.on_click(cx.listener(move |view, _, window, cx| view.select(&key, window, cx)))
	}

	fn render_empty_list(&self, colors: Palette) -> Div {
		let text = if self.loading {
			"기기를 검색하는 중입니다."
		} else {
			"표시할 항목이 없습니다."
		};

		div()
			.px_3()
			.py_4()
			.text_size(px(13.))
			.text_color(colors.muted)
			.child(text)
	}

	fn render_footer(&self, colors: Palette, cx: &Context<Self>) -> Div {
		let mut messages: Vec<_> = [
			&self.snapshot.adb_issue,
			&self.snapshot.discovery_issue,
			&self.snapshot.storage_issue,
			&self.snapshot.mirror_issue,
		]
		.into_iter()
		.flatten()
		.map(String::as_str)
		.collect();
		let attention =
			!messages.is_empty() || self.notice.as_ref().is_some_and(|notice| notice.error);

		if let Some(notice) = &self.notice {
			messages.insert(0, &notice.text);
		}

		if self.busy {
			messages.insert(0, "ADB 작업을 처리하는 중입니다.");
		}

		if messages.is_empty() {
			messages.push(if self.snapshot.settings.auto_reconnect {
				"무선 자동 재연결 켜짐"
			} else {
				"무선 자동 재연결 꺼짐"
			});
		}

		let summary = messages.join("   ·   ");
		let ink = if attention {
			colors.caution
		} else {
			colors.muted
		};
		let dot = if attention {
			colors.caution
		} else if self.busy {
			colors.accent
		} else if self.snapshot.settings.auto_reconnect {
			colors.online
		} else {
			colors.muted
		};

		div()
			.flex_shrink_0()
			.h(px(36.))
			.px_5()
			.flex()
			.items_center()
			.bg(colors.surface)
			.border_t_1()
			.border_color(colors.line)
			.child(
				div()
					.flex()
					.min_w_0()
					.items_center()
					.gap_2()
					.w_full()
					.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(dot))
					.child(
						button("operation-status", ButtonTone::Plain, colors, cx)
							.h(px(25.))
							.px_1()
							.justify_start()
							.min_w_0()
							.tooltip(summary.clone())
							.accessibility_label(summary.clone())
							.child(
								div()
									.truncate()
									.min_w_0()
									.text_size(px(12.))
									.text_color(ink)
									.child(summary),
							),
					),
			)
	}
}

impl Render for DeviceManager {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		self.sync_selection(window, cx);
		self.sync_pair_address(window, cx);

		let colors = Palette::new(cx);
		let width = px((f32::from(window.viewport_size().width) * 0.333).clamp(300., 430.));
		let detail = match self.panel {
			Panel::Details => self.render_details(colors, cx),
			Panel::Pair => self.render_pair(cx),
			Panel::Connect => self.render_connect(cx),
			Panel::Settings => self.render_settings(cx),
			Panel::Reverse => self.render_reverse(cx),
		};
		let screen = div().mx_auto().w_full().max_w(px(880.)).p_5().child(detail);

		div()
			.id("adb-workspace")
			.key_context("DeviceWorkspace")
			.track_focus(&self.root_focus)
			.on_action(cx.listener(|view, _: &BackToDevice, window, cx| {
				if view.panel != Panel::Details {
					view.open_panel(Panel::Details, window, cx);
				} else if view.alias_editing {
					view.cancel_alias(window, cx);
				} else if view.forget_target.take().is_some() {
					cx.notify();
				}
			}))
			.size_full()
			.flex()
			.flex_col()
			.overflow_hidden()
			.font_family("Malgun Gothic")
			.text_size(px(14.))
			.bg(colors.canvas)
			.text_color(colors.text)
			.child(self.render_header(colors, cx))
			.child(
				div()
					.flex_1()
					.min_h_0()
					.flex()
					.child(self.render_device_list(width, colors, cx))
					.child(
						div()
							.id("device-workspace-scroll")
							.flex_1()
							.min_w_0()
							.min_h_0()
							.overflow_y_scroll()
							.track_scroll(&self.detail_scroll)
							.child(screen),
					),
			)
			.child(self.render_footer(colors, cx))
	}
}

pub(super) fn status_badge(status: RowStatus, colors: Palette) -> Div {
	let (ink, background) = match status {
		RowStatus::Online => (colors.online, colors.online_bg),
		RowStatus::Unauthorized | RowStatus::Restricted => (colors.caution, colors.caution_bg),
		RowStatus::Discovered => (colors.accent, colors.pale_accent),
		_ => (colors.muted, colors.hover),
	};

	div()
		.flex()
		.items_center()
		.flex_shrink_0()
		.gap_1()
		.px_2()
		.py_1()
		.rounded_full()
		.bg(background)
		.text_color(ink)
		.text_size(px(12.))
		.font_weight(FontWeight::MEDIUM)
		.child(div().size(px(5.)).rounded_full().bg(ink))
		.child(status_label(status))
}

fn status_label(status: RowStatus) -> &'static str {
	match status {
		RowStatus::Online => "연결됨",
		RowStatus::Offline => "오프라인",
		RowStatus::Unauthorized => "승인 필요",
		RowStatus::Restricted => "제한 상태",
		RowStatus::Disconnected => "연결 해제",
		RowStatus::Discovered => "검색됨",
		RowStatus::Unknown => "확인 불가",
	}
}

pub(super) fn transport_label(transport: Transport) -> &'static str {
	match transport {
		Transport::Usb => "USB",
		Transport::Wifi => "Wi-Fi",
		Transport::Emulator => "에뮬레이터",
	}
}

fn transport_icon(transport: Transport) -> &'static str {
	match transport {
		Transport::Usb => "icons/usb.svg",
		Transport::Wifi => "icons/wifi.svg",
		Transport::Emulator => "icons/monitor.svg",
	}
}

fn device_icon(row: &DeviceRow) -> (&'static str, bool) {
	if row.key.transport() == Transport::Emulator {
		return ("icons/monitor.svg", false);
	}
	let tablet_model = row.model.as_deref().is_some_and(|model| {
		model.starts_with("SM-T") || model.starts_with("SM-X") || model.starts_with("Lenovo TB")
	});
	let tablet_name = row.product_name.as_deref().is_some_and(|name| {
		name.contains(" 탭")
			|| name.contains("태블릿")
			|| name.to_ascii_lowercase().contains(" tab")
	});

	if tablet_model || tablet_name {
		("icons/tablet.svg", true)
	} else {
		("icons/smartphone.svg", false)
	}
}
