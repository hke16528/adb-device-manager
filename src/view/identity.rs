use gpui::prelude::FluentBuilder;
use gpui::{
	Context, Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement,
	Styled, Window, div, px,
};
use gpui_component::Disableable;
use gpui_component::input::Input;
use gpui_component::tooltip::Tooltip;

use crate::inventory::DeviceRow;
use crate::worker::Request;

use super::theme::{ButtonTone, Palette, button, icon};
use super::{DeviceManager, Panel};

impl DeviceManager {
	pub(super) fn render_device_title(
		&self,
		row: &DeviceRow,
		colors: Palette,
		cx: &Context<Self>,
	) -> Div {
		let line = div().flex().min_w_0().items_center().gap_1();

		if self.alias_editing {
			return line
				.child(
					div().min_w_0().flex_1().child(
						Input::new(&self.alias)
							.aria_label("별칭")
							.disabled(self.busy),
					),
				)
				.child(
					button("save-alias", ButtonTone::Secondary, colors, cx)
						.size(px(30.))
						.flex_shrink_0()
						.icon(icon("icons/check.svg"))
						.tooltip("별칭 저장 (Enter)")
						.accessibility_label("별칭 저장")
						.disabled(self.busy)
						.on_click(cx.listener(|view, _, _, cx| view.save_alias(cx))),
				)
				.child(
					button("cancel-alias", ButtonTone::Plain, colors, cx)
						.size(px(30.))
						.flex_shrink_0()
						.icon(icon("icons/close.svg"))
						.tooltip("별칭 수정 취소 (Esc)")
						.accessibility_label("별칭 수정 취소")
						.disabled(self.busy)
						.on_click(cx.listener(|view, _, window, cx| view.cancel_alias(window, cx))),
				);
		}

		let title = row.title();
		let full_title = title.clone();

		line.child(
			div()
				.id("selected-device-title")
				.min_w_0()
				.font_weight(FontWeight::BOLD)
				.text_size(px(24.))
				.truncate()
				.tooltip(move |window, cx| Tooltip::new(full_title.clone()).build(window, cx))
				.child(title),
		)
		.child(
			button("edit-alias", ButtonTone::Plain, colors, cx)
				.size(px(30.))
				.flex_shrink_0()
				.icon(icon("icons/pencil.svg"))
				.tooltip("별칭 수정")
				.accessibility_label("별칭 수정")
				.disabled(self.busy)
				.on_click(cx.listener(|view, _, window, cx| view.edit_alias(window, cx))),
		)
	}

	pub(super) fn edit_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(row) = self.selected_row() else {
			return;
		};
		let alias = self
			.alias_drafts
			.get(&row.key)
			.unwrap_or(&row.alias)
			.clone();
		self.alias_editing = true;
		self.forget_target = None;
		self.alias.update(cx, |state, cx| {
			state.set_value(alias, window, cx);
			state.focus(window, cx);
		});
		cx.notify();
	}

	pub(super) fn render_registration_action(
		&self,
		row: &DeviceRow,
		colors: Palette,
		cx: &Context<Self>,
	) -> Div {
		let key = row.key.clone();
		let confirm = self.forget_target.as_ref() == Some(&row.key);

		if confirm {
			return div()
				.flex()
				.items_center()
				.gap_1()
				.child(
					button("cancel-forget", ButtonTone::Plain, colors, cx)
						.h(px(28.))
						.text_sm()
						.label("취소")
						.on_click(cx.listener(|view, _, _, cx| {
							view.forget_target = None;
							cx.notify();
						})),
				)
				.child(
					button("confirm-forget", ButtonTone::Secondary, colors, cx)
						.h(px(28.))
						.text_sm()
						.label("삭제 확인")
						.disabled(self.busy)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.forget_target = None;
							view.request(Request::Forget(key.clone()), cx);
						})),
				);
		}

		div()
			.when(row.registered, |view| {
				view.child(
					button("forget-registration", ButtonTone::Plain, colors, cx)
						.h(px(28.))
						.text_sm()
						.label("등록 삭제")
						.tooltip("기기 등록 및 별칭을 삭제합니다. 저장된 포트 매핑은 유지됩니다.")
						.disabled(self.busy || self.alias_editing)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.forget_target = Some(key.clone());
							cx.notify();
						})),
				)
			})
			.when(!row.registered, |view| {
				view.child(
					button("register-device", ButtonTone::Secondary, colors, cx)
						.h(px(28.))
						.text_sm()
						.label("기기 등록")
						.disabled(self.busy || self.alias_editing)
						.on_click(cx.listener(|view, _, _, cx| {
							if let Some(row) = view.selected_row() {
								view.request(
									Request::Register {
										key: row.key.clone(),
										alias: String::new(),
									},
									cx,
								);
							}
						})),
				)
			})
	}

	pub(super) fn save_alias(&mut self, cx: &mut Context<Self>) {
		if self.busy || self.panel != Panel::Details || !self.alias_editing {
			return;
		}

		let Some(row) = self.selected_row() else {
			return;
		};
		let key = row.key.clone();
		let alias = self.alias.read(cx).value().to_string();
		self.request(
			Request::Register {
				key: key.clone(),
				alias,
			},
			cx,
		);

		if self.busy {
			self.alias_save_pending = Some(key);
		}
	}

	pub(super) fn cancel_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.busy {
			return;
		}

		if let Some(device) = &self.alias_target {
			self.alias_drafts.remove(device);
		}

		self.alias_editing = false;
		self.root_focus.focus(window, cx);
		cx.notify();
	}

	pub(super) fn remember_alias_draft(&mut self, cx: &Context<Self>) {
		if !self.alias_editing {
			return;
		}

		if let Some(device) = &self.alias_target {
			let draft = self.alias.read(cx).value();

			if self
				.snapshot
				.rows
				.iter()
				.any(|row| &row.key == device && row.alias != draft.as_str())
			{
				self.alias_drafts.insert(device.clone(), draft.to_string());
			} else {
				self.alias_drafts.remove(device);
			}
		}
	}
}
