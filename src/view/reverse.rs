use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, FontWeight, ParentElement, Styled, Window, div, px, svg};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable};

use crate::inventory::{DeviceKey, DeviceRow, RowStatus};
use crate::reverse::{ReversePanel, Rule};
use crate::worker::Request;

use super::details::{panel_title, surface};
use super::theme::{ButtonTone, Palette, button, icon};
use super::{DeviceManager, Notice, Panel};

struct ReverseRow {
	rule: Rule,
	saved: bool,
	status: String,
}

impl DeviceManager {
	pub(super) fn open_reverse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(key) = self.selection.current.clone() else {
			return;
		};

		if self.reverse_target.as_ref() != Some(&key) {
			self.edit_reverse(None, window, cx);
		}

		self.reverse_target = Some(key);
		self.open_panel(Panel::Reverse, window, cx);
	}

	pub(super) fn sync_reverse_observer(&mut self) {
		let target = match self.panel {
			Panel::Details => self.selected_row().map(|row| row.key.clone()),
			Panel::Reverse => self.reverse_target.clone(),
			_ => None,
		};

		if self.observed_reverse == target {
			return;
		}

		self.observed_reverse = target.clone();

		if let Some(worker) = &self.worker
			&& worker.send(Request::ObserveReverse(target)).is_err()
		{
			self.notice = Some(Notice {
				text: "포트 매핑 상태를 조회할 수 없습니다.".into(),
				error: true,
			});
		}
	}

	pub(super) fn render_reverse_summary(&self, row: &DeviceRow, cx: &Context<Self>) -> Div {
		let colors = Palette::new(cx);
		let online = row.status == RowStatus::Online;
		let panel = self.observed_reverse_panel(&row.key);
		let saved = self.snapshot.settings.reverse.rules(&row.key);
		let rows = reverse_rows(saved, panel, online);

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
					.child(div().font_weight(FontWeight::SEMIBOLD).child("포트 매핑"))
					.child(
						button("manage-reverse", ButtonTone::Secondary, colors, cx)
							.icon(icon("icons/arrow-left-right.svg"))
							.label("관리")
							.on_click(
								cx.listener(|view, _, window, cx| view.open_reverse(window, cx)),
							),
					),
			)
			.when(rows.is_empty(), |view| {
				view.child(
					div()
						.text_sm()
						.text_color(colors.muted)
						.child(empty_reverse_message(online, panel)),
				)
			})
			.children(rows.into_iter().map(|row| {
				div()
					.flex()
					.flex_wrap()
					.items_center()
					.justify_between()
					.gap_2()
					.rounded_md()
					.bg(colors.canvas)
					.p_2()
					.child(div().text_sm().child(rule_summary(row.rule)))
					.child(div().text_xs().text_color(colors.muted).child(row.status))
			}))
	}

	fn observed_reverse_panel(&self, key: &DeviceKey) -> Option<&ReversePanel> {
		let panel = &self.snapshot.reverse;

		(panel.device.as_ref() == Some(key)).then_some(panel)
	}

	pub(super) fn render_reverse(&self, cx: &Context<Self>) -> Div {
		let Some(key) = self.reverse_target.as_ref() else {
			return div().child("기기를 선택하세요.");
		};
		let row = self.snapshot.rows.iter().find(|row| row.key == *key);
		let online = row.is_some_and(|row| row.status == RowStatus::Online);
		let colors = Palette::new(cx);
		let panel = self.observed_reverse_panel(key);
		let saved = self.snapshot.settings.reverse.rules(key);
		let restore_key = key.clone();
		let title = row.map_or_else(|| key.identifier(), |row| row.title());
		let rows = reverse_rows(saved, panel, online);

		surface(colors)
			.flex()
			.flex_col()
			.gap_4()
			.child(panel_title("포트 매핑", self.selected_row().is_some(), cx))
			.child(div().text_color(colors.muted).child(title))
			.child(div().child(
				"기기 TCP 포트를 PC에 연결합니다. 저장한 매핑은 기기가 다시 연결될 때 복원됩니다.",
			))
			.child(self.render_reverse_form(cx))
			.child(div().h_px().bg(cx.theme().border))
			.child(
				div()
					.flex()
					.justify_between()
					.items_center()
					.child(div().font_weight(FontWeight::SEMIBOLD).child("매핑 목록"))
					.child(
						div()
							.flex()
							.gap_2()
							.child(
								button("restore-reverse", ButtonTone::Secondary, colors, cx)
									.label("저장한 매핑 복원")
									.disabled(self.busy || !online || saved.is_empty())
									.on_click(cx.listener(move |view, _, _, cx| {
										view.request(
											Request::RestoreReverse(restore_key.clone()),
											cx,
										)
									})),
							)
							.child(
								button("refresh-reverse", ButtonTone::Plain, colors, cx)
									.icon(icon("icons/refresh-cw.svg"))
									.label("새로 고침")
									.disabled(self.busy || !online)
									.on_click(cx.listener(|view, _, _, cx| {
										view.request(Request::RefreshReverse, cx)
									})),
							),
					),
			)
			.when_some(
				panel.and_then(|panel| panel.error.as_ref()),
				|view, error| {
					view.child(
						div()
							.text_color(cx.theme().danger)
							.text_sm()
							.child(error.clone()),
					)
				},
			)
			.when_some(
				panel.and_then(|panel| panel.restore_issue.as_ref()),
				|view, error| {
					view.child(
						div()
							.text_color(cx.theme().warning)
							.text_sm()
							.child(error.clone()),
					)
				},
			)
			.when(rows.is_empty(), |view| {
				view.child(
					div()
						.text_color(cx.theme().muted_foreground)
						.text_sm()
						.child(empty_reverse_message(online, panel)),
				)
			})
			.child(
				div()
					.flex()
					.flex_col()
					.gap_2()
					.children(rows.into_iter().map(|row| self.render_rule(key, row, cx))),
			)
	}

	fn render_reverse_form(&self, cx: &Context<Self>) -> Div {
		let colors = Palette::new(cx);
		let submit_label = if self.reverse_editing.is_some() {
			"수정 저장"
		} else {
			"매핑 추가"
		};

		div()
			.flex()
			.items_end()
			.gap_2()
			.p_3()
			.rounded(px(10.))
			.bg(colors.canvas)
			.child(
				div()
					.flex_1()
					.min_w_0()
					.flex()
					.flex_col()
					.gap_1()
					.child(div().text_color(colors.muted).child("기기 포트"))
					.child(
						Input::new(&self.reverse_device_port)
							.aria_label("기기 포트")
							.disabled(self.busy),
					),
			)
			.child(
				div()
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.size(px(36.))
					.child(
						svg()
							.path("icons/arrow-right.svg")
							.size(px(16.))
							.text_color(colors.muted),
					),
			)
			.child(
				div()
					.flex_1()
					.min_w_0()
					.flex()
					.flex_col()
					.gap_1()
					.child(div().text_color(colors.muted).child("PC 포트"))
					.child(
						Input::new(&self.reverse_pc_port)
							.aria_label("PC 포트")
							.disabled(self.busy),
					),
			)
			.child(
				button("submit-reverse", ButtonTone::Primary, colors, cx)
					.flex_shrink_0()
					.label(submit_label)
					.disabled(self.busy)
					.on_click(cx.listener(|view, _, _, cx| view.submit_reverse(cx))),
			)
			.when(self.reverse_editing.is_some(), |view| {
				view.child(
					button("cancel-reverse-edit", ButtonTone::Plain, colors, cx)
						.flex_shrink_0()
						.label("새 매핑")
						.disabled(self.busy)
						.on_click(
							cx.listener(|view, _, window, cx| view.edit_reverse(None, window, cx)),
						),
				)
			})
	}

	fn render_rule(&self, key: &DeviceKey, row: ReverseRow, cx: &Context<Self>) -> Div {
		let ReverseRow {
			rule,
			saved,
			status,
		} = row;
		let key = key.clone();
		let prefix = if saved { "saved" } else { "active" };
		let summary = rule_summary(rule);
		let colors = Palette::new(cx);

		div()
			.flex()
			.items_center()
			.justify_between()
			.gap_2()
			.p_2()
			.rounded_md()
			.border_1()
			.border_color(colors.line)
			.child(
				div()
					.flex()
					.flex_col()
					.gap_1()
					.min_w_0()
					.child(div().font_weight(FontWeight::SEMIBOLD).child(summary))
					.child(div().text_xs().text_color(colors.muted).child(status)),
			)
			.child(
				div()
					.flex()
					.gap_1()
					.flex_shrink_0()
					.child(
						button(
							format!("{prefix}-edit-{}", rule.device_port),
							ButtonTone::Secondary,
							colors,
							cx,
						)
						.h(px(32.))
						.label("수정")
						.disabled(self.busy)
						.on_click(cx.listener(
							move |view, _, window, cx| view.edit_reverse(Some(rule), window, cx),
						)),
					)
					.child(
						button(
							format!("{prefix}-delete-{}", rule.device_port),
							ButtonTone::Plain,
							colors,
							cx,
						)
						.h(px(32.))
						.label("삭제")
						.disabled(self.busy)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.request(
								Request::DeleteReverse {
									device: key.clone(),
									rule,
								},
								cx,
							)
						})),
					),
			)
	}

	fn edit_reverse(&mut self, rule: Option<Rule>, window: &mut Window, cx: &mut Context<Self>) {
		let device = rule.map_or_else(String::new, |rule| rule.device_port.to_string());
		let pc = rule.map_or_else(String::new, |rule| rule.pc_port.to_string());
		self.reverse_device_port
			.update(cx, |state, cx| state.set_value(device, window, cx));
		self.reverse_pc_port
			.update(cx, |state, cx| state.set_value(pc, window, cx));
		self.reverse_editing = rule;
		cx.notify();
	}

	fn submit_reverse(&mut self, cx: &mut Context<Self>) {
		if self.busy
			|| self.panel != Panel::Reverse
			|| self.selection.current != self.reverse_target
		{
			return;
		}

		let Some(device) = self.reverse_target.clone() else {
			return;
		};
		let device_port = self.reverse_device_port.read(cx).value();
		let pc_port = self.reverse_pc_port.read(cx).value();
		let rule = match Rule::parse(device_port.as_str(), pc_port.as_str()) {
			Ok(rule) => rule,
			Err(error) => {
				self.set_error(error, cx);
				return;
			}
		};

		self.request(
			Request::SaveReverse {
				device: device.clone(),
				original: self.reverse_editing,
				rule,
			},
			cx,
		);

		if self.busy {
			self.reverse_pending = Some((device, rule));
		}
	}
}

fn reverse_rows(saved: &[Rule], panel: Option<&ReversePanel>, online: bool) -> Vec<ReverseRow> {
	let active = panel
		.filter(|panel| online && panel.error.is_none())
		.map_or(&[][..], |panel| panel.active.as_slice());
	let saved_rows = saved.iter().map(|rule| {
		let mapping = active
			.iter()
			.find(|mapping| mapping.device_port == rule.device_port);
		let status = match mapping {
			Some(mapping) if mapping.tcp_rule() == Some(*rule) => "적용됨".into(),
			Some(mapping) => format!("충돌 · 현재 {} 사용 중", mapping.target()),
			None if !online => "연결 대기".into(),
			None if panel.is_none() => "조회 중".into(),
			None if panel.is_some_and(|panel| panel.error.is_some()) => "조회 실패".into(),
			None => "저장됨".into(),
		};

		ReverseRow {
			rule: *rule,
			saved: true,
			status,
		}
	});
	let external_rows = active.iter().filter_map(|mapping| {
		let rule = mapping.tcp_rule()?;

		(!saved.contains(&rule)).then(|| ReverseRow {
			rule,
			saved: false,
			status: "외부에서 설정됨".into(),
		})
	});

	saved_rows.chain(external_rows).collect()
}

fn empty_reverse_message(online: bool, panel: Option<&ReversePanel>) -> &'static str {
	if !online {
		return "저장한 포트 매핑이 없습니다.";
	}

	match panel {
		None => "포트 매핑 조회 중",
		Some(panel) if panel.error.is_some() => "포트 매핑을 조회할 수 없습니다.",
		_ => "표시할 TCP 매핑이 없습니다.",
	}
}

fn rule_summary(rule: Rule) -> String {
	format!("기기 {} → PC {}", rule.device_port, rule.pc_port)
}
