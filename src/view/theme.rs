use gpui::{App, ElementId, Hsla, Styled, px, rgb};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_component::{ActiveTheme, Icon, Sizable};

#[derive(Clone, Copy)]
pub(super) struct Palette {
	pub(super) canvas: Hsla,
	pub(super) surface: Hsla,
	pub(super) line: Hsla,
	pub(super) text: Hsla,
	pub(super) muted: Hsla,
	pub(super) accent: Hsla,
	pub(super) pale_accent: Hsla,
	pub(super) accent_hover: Hsla,
	pub(super) accent_border: Hsla,
	pub(super) hover: Hsla,
	pub(super) tablet_bg: Hsla,
	pub(super) tablet_fg: Hsla,
	pub(super) online: Hsla,
	pub(super) online_bg: Hsla,
	pub(super) caution: Hsla,
	pub(super) caution_bg: Hsla,
}

#[derive(Clone, Copy)]
pub(super) enum ButtonTone {
	Primary,
	Secondary,
	Plain,
}

impl Palette {
	pub(super) fn new(cx: &App) -> Self {
		if cx.theme().is_dark() {
			return Self {
				canvas: rgb(0x141a24).into(),
				surface: rgb(0x1b2330).into(),
				line: rgb(0x303b4d).into(),
				text: rgb(0xebf1fa).into(),
				muted: rgb(0xa6b3c9).into(),
				accent: rgb(0x8db7ff).into(),
				pale_accent: rgb(0x233b61).into(),
				accent_hover: rgb(0x2d466d).into(),
				accent_border: rgb(0x4d70a9).into(),
				hover: rgb(0x263142).into(),
				tablet_bg: rgb(0x373054).into(),
				tablet_fg: rgb(0xc4b5fd).into(),
				online: rgb(0x79dea9).into(),
				online_bg: rgb(0x1d3d35).into(),
				caution: rgb(0xffd187).into(),
				caution_bg: rgb(0x433627).into(),
			};
		}

		Self {
			canvas: rgb(0xf3f6fb).into(),
			surface: rgb(0xffffff).into(),
			line: rgb(0xe1e8f3).into(),
			text: rgb(0x17243a).into(),
			muted: rgb(0x546781).into(),
			accent: rgb(0x245fca).into(),
			pale_accent: rgb(0xeaf2ff).into(),
			accent_hover: rgb(0xe0ecff).into(),
			accent_border: rgb(0xadc8fa).into(),
			hover: rgb(0xf0f4fb).into(),
			tablet_bg: rgb(0xf0ebff).into(),
			tablet_fg: rgb(0x6249ad).into(),
			online: rgb(0x16724b).into(),
			online_bg: rgb(0xe7f7ef).into(),
			caution: rgb(0x8b5512).into(),
			caution_bg: rgb(0xfff2dc).into(),
		}
	}
}

pub(super) fn button(
	id: impl Into<ElementId>,
	tone: ButtonTone,
	colors: Palette,
	cx: &App,
) -> Button {
	let (foreground, background, hover) = match tone {
		ButtonTone::Primary => (
			rgb(0xffffff).into(),
			rgb(0x245fd3).into(),
			rgb(0x1b50bc).into(),
		),
		ButtonTone::Secondary => (colors.accent, colors.pale_accent, colors.accent_hover),
		ButtonTone::Plain => (colors.muted, cx.theme().transparent, colors.hover),
	};
	let variant = ButtonCustomVariant::new(cx)
		.foreground(foreground)
		.hover(hover)
		.active(hover);

	Button::new(id)
		.custom(variant)
		.bg(background)
		.rounded(px(8.))
		.h(px(36.))
		.text_size(px(14.))
}

pub(super) fn icon(path: &'static str) -> Icon {
	Icon::empty().path(path).small()
}
