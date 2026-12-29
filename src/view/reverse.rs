use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, FontWeight, ParentElement, Styled, Window, div};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::{ActiveTheme, Disableable, Sizable};

use crate::inventory::{DeviceKey, RowStatus};
use crate::reverse::Rule;
use crate::worker::Request;

use super::{DeviceManager, Panel};

impl DeviceManager {
	pub(super) fn open_reverse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(key) = self.selected.clone() else {
			return;
		};

		self.edit_reverse(None, window, cx);
		self.observe_reverse(Some(key), cx);
		self.open_panel(Panel::Reverse, window, cx);
	}

	pub(super) fn observe_reverse(&mut self, key: Option<DeviceKey>, cx: &mut Context<Self>) {
		if !self
			.worker
			.as_ref()
			.is_some_and(|worker| worker.send(Request::ObserveReverse(key)).is_ok())
		{
			self.set_error("포트 매핑 상태를 조회할 수 없습니다.".into(), cx);
		}
	}

	pub(super) fn render_reverse(&self, cx: &Context<Self>) -> Div {
		let Some(key) = self.selected.as_ref() else {
			return div().child("기기를 선택하세요.");
		};
		let online = self
			.selected_row()
			.is_some_and(|row| row.status == RowStatus::Online);
		let panel =
			(self.snapshot.reverse.device.as_ref() == Some(key)).then_some(&self.snapshot.reverse);
		let active = panel.map_or(&[][..], |panel| panel.active.as_slice());
		let saved = self.snapshot.settings.reverse.rules(key);
		let restore_key = key.clone();
		let title = self
			.selected_row()
			.map_or_else(|| key.identifier(), |row| row.title());

		let saved_rows = saved.iter().map(|rule| {
			let mapping = active
				.iter()
				.find(|mapping| mapping.device_port == rule.device_port);
			let status = match mapping {
				Some(mapping) if mapping.tcp_rule() == Some(*rule) => "적용됨".into(),
				Some(mapping) => format!("충돌 · 현재 {} 사용 중", mapping.target()),
				None if online => "저장됨".into(),
				None => "연결 대기".into(),
			};

			self.render_rule(key, *rule, true, status, cx)
		});
		let live_rows: Vec<_> = active
			.iter()
			.filter_map(|mapping| {
				let rule = mapping.tcp_rule()?;

				(!saved.contains(&rule))
					.then(|| self.render_rule(key, rule, false, "외부에서 설정됨".into(), cx))
			})
			.collect();
		let empty = saved.is_empty() && live_rows.is_empty();

		div().flex().flex_col().gap_4()
			.child(div().flex().justify_between().items_center().gap_2()
				.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("포트 매핑"))
				.child(Button::new("close-reverse").ghost().small().label("닫기")
					.on_click(cx.listener(|view, _, window, cx| view.open_panel(Panel::Details, window, cx)))))
			.child(div().text_sm().text_color(cx.theme().muted_foreground).child(title))
			.child(div().text_sm().child("기기의 로컬 TCP 포트를 PC의 TCP 포트에 연결합니다. 저장한 매핑은 기기가 다시 연결될 때 복원됩니다."))
			.child(self.render_reverse_form(cx))
			.child(div().h_px().bg(cx.theme().border))
			.child(div().flex().justify_between().items_center()
				.child(div().font_weight(FontWeight::SEMIBOLD).child("매핑 목록"))
				.child(div().flex().gap_2()
					.child(Button::new("restore-reverse").small().label("저장한 매핑 복원").disabled(self.busy || !online || saved.is_empty())
						.on_click(cx.listener(move |view, _, _, cx| view.request(Request::RestoreReverse(restore_key.clone()), cx))))
					.child(Button::new("refresh-reverse").small().label("새로 고침").disabled(self.busy || !online)
						.on_click(cx.listener(|view, _, _, cx| view.request(Request::RefreshReverse, cx))))))
			.when_some(panel.and_then(|panel| panel.error.as_ref()), |view, error| {
				view.child(div().text_color(cx.theme().danger).text_sm().child(error.clone()))
			})
			.when_some(panel.and_then(|panel| panel.restore_issue.as_ref()), |view, error| {
				view.child(div().text_color(cx.theme().warning).text_sm().child(error.clone()))
			})
			.when(empty, |view| {
				view.child(div().text_color(cx.theme().muted_foreground).text_sm().child("표시할 TCP 매핑이 없습니다."))
			})
			.child(div().flex().flex_col().gap_2().children(saved_rows).children(live_rows))
	}

	fn render_reverse_form(&self, cx: &Context<Self>) -> Div {
		let submit_label = if self.reverse_editing.is_some() {
			"수정 저장"
		} else {
			"매핑 추가"
		};

		div()
			.flex()
			.flex_col()
			.gap_2()
			.child(
				div()
					.flex()
					.gap_2()
					.child(
						div()
							.flex_1()
							.flex()
							.flex_col()
							.gap_1()
							.child("기기 포트")
							.child(
								Input::new(&self.reverse_device_port)
									.aria_label("기기 포트")
									.disabled(self.busy),
							),
					)
					.child(
						div()
							.flex_1()
							.flex()
							.flex_col()
							.gap_1()
							.child("PC 포트")
							.child(
								Input::new(&self.reverse_pc_port)
									.aria_label("PC 포트")
									.disabled(self.busy),
							),
					),
			)
			.child(
				div()
					.flex()
					.gap_2()
					.child(
						Button::new("submit-reverse")
							.primary()
							.small()
							.label(submit_label)
							.disabled(self.busy)
							.on_click(cx.listener(|view, _, _, cx| view.submit_reverse(cx))),
					)
					.when(self.reverse_editing.is_some(), |view| {
						view.child(
							Button::new("cancel-reverse-edit")
								.ghost()
								.small()
								.label("새 매핑")
								.disabled(self.busy)
								.on_click(cx.listener(|view, _, window, cx| {
									view.edit_reverse(None, window, cx)
								})),
						)
					}),
			)
	}

	fn render_rule(
		&self,
		key: &DeviceKey,
		rule: Rule,
		saved: bool,
		status: String,
		cx: &Context<Self>,
	) -> Div {
		let key = key.clone();
		let prefix = if saved { "saved" } else { "active" };
		let summary = format!("기기 {} → PC {}", rule.device_port, rule.pc_port);

		div()
			.flex()
			.items_center()
			.justify_between()
			.gap_2()
			.p_2()
			.rounded_md()
			.border_1()
			.border_color(cx.theme().border)
			.child(
				div()
					.flex()
					.flex_col()
					.gap_1()
					.min_w_0()
					.child(div().font_weight(FontWeight::SEMIBOLD).child(summary))
					.child(
						div()
							.text_xs()
							.text_color(cx.theme().muted_foreground)
							.child(status),
					),
			)
			.child(
				div()
					.flex()
					.gap_1()
					.flex_shrink_0()
					.child(
						Button::new(format!("{prefix}-edit-{}", rule.device_port))
							.ghost()
							.small()
							.label("수정")
							.disabled(self.busy)
							.on_click(cx.listener(move |view, _, window, cx| {
								view.edit_reverse(Some(rule), window, cx)
							})),
					)
					.child(
						Button::new(format!("{prefix}-delete-{}", rule.device_port))
							.ghost()
							.small()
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
		let Some(device) = self.selected.clone() else {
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
				device,
				original: self.reverse_editing,
				rule,
			},
			cx,
		);

		if self.busy {
			self.reverse_pending = Some(rule);
		}
	}
}
