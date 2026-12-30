mod details;
mod forms;
mod identity;
mod layout;
mod pairing;
mod reverse;
mod theme;

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::Duration;

use gpui::{
	App, AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, KeyBinding,
	Pixels, ScrollHandle, Window,
};
use gpui_component::input::{InputEvent, InputState};

use crate::inventory::{DeviceKey, DeviceRow, RowStatus};
use crate::mirror;
use crate::reverse::Rule;
use crate::worker::{self, Event, Request, Snapshot, WorkerChannels};

use self::pairing::{PairAddressInput, PairTarget};

gpui::actions!(device_manager, [BackToDevice]);

#[derive(Clone, Copy, PartialEq)]
enum Filter {
	All,
	Online,
	Registered,
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
	Details,
	Connect,
	Pair,
	Settings,
	Reverse,
}

struct Notice {
	text: String,
	error: bool,
}

#[derive(Default)]
struct Selection {
	current: Option<DeviceKey>,
	preferred: Option<DeviceKey>,
}

struct ListLayout {
	height: Pixels,
	selected: Option<(DeviceKey, usize)>,
}

pub(crate) struct DeviceManager {
	worker: Option<Sender<Request>>,
	snapshot: Snapshot,
	selection: Selection,
	filter: Filter,
	panel: Panel,
	busy: bool,
	loading: bool,
	notice: Option<Notice>,
	connect_address: Entity<InputState>,
	pair_address: Entity<InputState>,
	pair_code: Entity<InputState>,
	pair_target: Option<PairTarget>,
	alias: Entity<InputState>,
	adb_path: Entity<InputState>,
	auto_reconnect: bool,
	scrcpy_path: Entity<InputState>,
	always_on_top: bool,
	reverse_device_port: Entity<InputState>,
	reverse_pc_port: Entity<InputState>,
	reverse_editing: Option<Rule>,
	reverse_pending: Option<(DeviceKey, Rule)>,
	reverse_target: Option<DeviceKey>,
	observed_reverse: Option<DeviceKey>,
	alias_target: Option<DeviceKey>,
	alias_drafts: HashMap<DeviceKey, String>,
	alias_editing: bool,
	alias_save_pending: Option<DeviceKey>,
	forget_target: Option<DeviceKey>,
	root_focus: FocusHandle,
	list_scrolls: [ScrollHandle; 3],
	filter_changed: bool,
	list_layout: Option<ListLayout>,
	detail_scroll: ScrollHandle,
	copied_serial: Option<String>,
	copy_sequence: u64,
}

impl Filter {
	fn scroll_index(self) -> usize {
		match self {
			Self::All => 0,
			Self::Registered => 1,
			Self::Online => 2,
		}
	}

	fn includes(self, row: &DeviceRow) -> bool {
		match self {
			Self::All => true,
			Self::Online => row.status == RowStatus::Online,
			Self::Registered => row.registered,
		}
	}
}

impl Selection {
	fn update(
		&mut self,
		rows: &[DeviceRow],
		filter: Filter,
		filter_changed: bool,
	) -> Option<usize> {
		let visible = || rows.iter().filter(|row| filter.includes(row)).enumerate();
		let next = [&self.preferred, &self.current]
			.into_iter()
			.flatten()
			.find_map(|key| visible().find(|(_, row)| row.key == *key))
			.or_else(|| visible().next());
		let reveal = if filter_changed {
			next.map(|(index, _)| index)
		} else {
			None
		};
		self.current = next.map(|(_, row)| row.key.clone());

		reveal
	}

	fn select(&mut self, key: &DeviceKey) {
		self.preferred = Some(key.clone());
		self.current = Some(key.clone());
	}
}

impl DeviceManager {
	pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
		let connect_address =
			cx.new(|cx| InputState::new(window, cx).placeholder("192.168.0.10:37099"));
		let pair_address =
			cx.new(|cx| InputState::new(window, cx).placeholder("192.168.0.10:38433"));
		let pair_code = cx.new(|cx| {
			InputState::new(window, cx)
				.masked(true)
				.placeholder("6자리 코드")
		});
		cx.subscribe(&pair_address, |view, _, event: &InputEvent, _| {
			if matches!(event, InputEvent::Change)
				&& let Some(target) = &mut view.pair_target
			{
				target.set_address_input(PairAddressInput::Manual);
			}
		})
		.detach();
		let alias = cx.new(|cx| InputState::new(window, cx).placeholder("별칭 (선택 사항)"));
		cx.subscribe_in(&alias, window, |view, _, event: &InputEvent, _, cx| {
			if matches!(event, InputEvent::PressEnter { .. }) {
				view.save_alias(cx);
			}
		})
		.detach();
		let adb_path = cx.new(|cx| InputState::new(window, cx).placeholder("자동 검색"));
		let scrcpy_path = cx.new(|cx| InputState::new(window, cx).placeholder("자동 검색"));
		let reverse_device_port = cx.new(|cx| InputState::new(window, cx).placeholder("8080"));
		let reverse_pc_port = cx.new(|cx| InputState::new(window, cx).placeholder("8080"));

		let (worker, notice) = match worker::start() {
			Ok(WorkerChannels {
				requests,
				events,
				mirror,
			}) => {
				App::on_app_quit(cx, move |_| {
					let (done, completion) = async_channel::bounded(1);
					let pending = mirror.send(mirror::Command::Shutdown(done)).is_ok();

					async move {
						if pending {
							let _ = completion.recv().await;
						}
					}
				})
				.detach();

				cx.spawn(async move |view, cx| {
					while let Ok(event) = events.recv().await {
						if view.update(cx, |view, cx| view.receive(event, cx)).is_err() {
							break;
						}
					}
				})
				.detach();

				(Some(requests), None)
			}
			Err(error) => (
				None,
				Some(Notice {
					text: format!("ADB 작업을 시작하지 못했습니다. {error}"),
					error: true,
				}),
			),
		};
		let loading = worker.is_some();

		Self {
			worker,
			snapshot: Snapshot::default(),
			selection: Selection::default(),
			filter: Filter::All,
			panel: Panel::Details,
			busy: false,
			loading,
			notice,
			connect_address,
			pair_address,
			pair_code,
			pair_target: None,
			alias,
			adb_path,
			auto_reconnect: true,
			scrcpy_path,
			always_on_top: false,
			reverse_device_port,
			reverse_pc_port,
			reverse_editing: None,
			reverse_pending: None,
			reverse_target: None,
			observed_reverse: None,
			alias_target: None,
			alias_drafts: HashMap::new(),
			alias_editing: false,
			alias_save_pending: None,
			forget_target: None,
			root_focus: cx.focus_handle(),
			list_scrolls: [(); 3].map(|()| ScrollHandle::new()),
			filter_changed: false,
			list_layout: None,
			detail_scroll: ScrollHandle::new(),
			copied_serial: None,
			copy_sequence: 0,
		}
	}

	fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
		match event {
			Event::Snapshot(snapshot) => {
				self.loading = false;
				self.snapshot = *snapshot;
			}
			Event::Operation(result) => {
				self.busy = false;

				if let Some(device) = self.alias_save_pending.take()
					&& result.is_ok()
				{
					self.alias_drafts.remove(&device);

					if self.alias_target.as_ref() == Some(&device) {
						self.alias_editing = false;
					}
				}

				if let Some((device, rule)) = self.reverse_pending.take()
					&& result.is_ok()
					&& self.reverse_target.as_ref() == Some(&device)
				{
					self.reverse_editing = Some(rule);
				}

				self.notice = Some(match result {
					Ok(text) => Notice { text, error: false },
					Err(text) => Notice { text, error: true },
				});
			}
		}

		cx.notify();
	}

	fn request(&mut self, request: Request, cx: &mut Context<Self>) {
		if self.busy {
			return;
		}

		if self
			.worker
			.as_ref()
			.is_some_and(|worker| worker.send(request).is_ok())
		{
			self.busy = true;
			self.notice = None;
		} else {
			self.set_error("ADB 작업을 실행할 수 없습니다.".into(), cx);
		}

		cx.notify();
	}

	fn select(&mut self, key: &DeviceKey, window: &mut Window, cx: &mut Context<Self>) {
		self.selection.select(key);
		self.open_panel(Panel::Details, window, cx);
	}

	fn sync_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let filter_changed = std::mem::take(&mut self.filter_changed);
		let requested = self
			.selection
			.update(&self.snapshot.rows, self.filter, filter_changed);
		self.keep_selected_visible(window.viewport_size().height, filter_changed, requested);

		if self.panel == Panel::Reverse && self.selection.current != self.reverse_target {
			self.open_panel(Panel::Details, window, cx);
		}
		self.sync_reverse_observer();

		if !self.alias_editing && self.alias.read(cx).focus_handle(cx).is_focused(window) {
			self.root_focus.focus(window, cx);
		}

		if self.alias_target == self.selection.current {
			return;
		}

		self.remember_alias_draft(cx);
		self.alias_editing = false;
		self.forget_target = None;

		self.alias_target = self.selection.current.clone();
		self.detail_scroll.set_offset(Default::default());
	}

	fn keep_selected_visible(
		&mut self,
		height: Pixels,
		filter_changed: bool,
		requested: Option<usize>,
	) {
		let scroll = &self.list_scrolls[self.filter.scroll_index()];
		let selected = self.selection.current.as_ref().and_then(|key| {
			self.snapshot
				.rows
				.iter()
				.filter(|row| self.filter.includes(row))
				.position(|row| row.key == *key)
				.map(|index| (key.clone(), index))
		});
		let resized = !filter_changed
			&& self
				.list_layout
				.as_ref()
				.is_some_and(|previous| height < previous.height);
		let requested = requested.or_else(|| {
			if !resized {
				return None;
			}

			let (current, index) = selected.as_ref()?;
			let (previous, previous_index) = self.list_layout.as_ref()?.selected.as_ref()?;
			let row = scroll.bounds_for_item(*previous_index)?;

			(current == previous
				&& intersects_list_viewport(row, scroll.bounds(), scroll.offset().y))
			.then_some(*index)
		});

		if let Some(index) = requested {
			scroll.scroll_to_item(index);
		}

		self.list_layout = Some(ListLayout { height, selected });
	}

	fn change_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
		if self.filter != filter {
			self.filter = filter;
			self.filter_changed = true;
			cx.notify();
		}
	}

	fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
		if self.panel == panel {
			cx.notify();

			return;
		}

		if panel == Panel::Settings {
			let path = self.snapshot.settings.adb_path.clone();
			self.adb_path
				.update(cx, |state, cx| state.set_value(path, window, cx));
			self.auto_reconnect = self.snapshot.settings.auto_reconnect;
			let scrcpy_path = self.snapshot.settings.mirror.executable.clone();
			self.scrcpy_path
				.update(cx, |state, cx| state.set_value(scrcpy_path, window, cx));
			self.always_on_top = self.snapshot.settings.mirror.always_on_top;
		}

		if self.panel == Panel::Pair && panel != Panel::Pair {
			let targeted = self.pair_target.take().is_some();
			self.clear_pair_input(targeted, window, cx);
		}

		if panel != Panel::Details {
			self.remember_alias_draft(cx);
			self.alias_editing = false;
			self.forget_target = None;
		}

		self.panel = panel;
		self.sync_reverse_observer();
		self.detail_scroll.set_offset(Default::default());

		match panel {
			Panel::Connect => self
				.connect_address
				.update(cx, |state, cx| state.focus(window, cx)),
			Panel::Pair => self
				.pair_address
				.update(cx, |state, cx| state.focus(window, cx)),
			Panel::Settings => self
				.adb_path
				.update(cx, |state, cx| state.focus(window, cx)),
			Panel::Reverse => self
				.reverse_device_port
				.update(cx, |state, cx| state.focus(window, cx)),
			Panel::Details => self.root_focus.focus(window, cx),
		}

		cx.notify();
	}

	fn set_error(&mut self, text: String, cx: &mut Context<Self>) {
		self.notice = Some(Notice { text, error: true });
		cx.notify();
	}

	fn copy_serial(&mut self, serial: &str, cx: &mut Context<Self>) {
		cx.write_to_clipboard(ClipboardItem::new_string(serial.to_owned()));
		self.copied_serial = Some(serial.to_owned());
		self.copy_sequence = self.copy_sequence.wrapping_add(1);
		let sequence = self.copy_sequence;
		let timer = cx.background_executor().timer(Duration::from_millis(1600));

		cx.spawn(async move |view, cx| {
			timer.await;
			let _ = view.update(cx, |view, cx| {
				if view.copy_sequence == sequence {
					view.copied_serial = None;
					cx.notify();
				}
			});
		})
		.detach();
		cx.notify();
	}

	fn selected_row(&self) -> Option<&DeviceRow> {
		let key = self.selection.current.as_ref()?;

		self.snapshot.rows.iter().find(|row| &row.key == key)
	}
}

pub(crate) fn bind_keys(cx: &mut App) {
	cx.bind_keys([KeyBinding::new(
		"escape",
		BackToDevice,
		Some("DeviceWorkspace"),
	)]);
}

fn intersects_list_viewport(row: Bounds<Pixels>, viewport: Bounds<Pixels>, offset: Pixels) -> bool {
	row.top() + offset < viewport.bottom() && row.bottom() + offset > viewport.top()
}

#[cfg(test)]
mod tests {
	use gpui::{Bounds, point, px, size};

	use crate::inventory::{DeviceKey, DeviceRow, RowStatus};

	use super::{Filter, Selection, intersects_list_viewport};

	#[test]
	fn keeps_explicit_selection_when_returning_to_a_filter() {
		let rows = [
			row("online", RowStatus::Online, false),
			row("registered", RowStatus::Offline, true),
		];
		let mut selection = Selection::default();
		selection.update(&rows, Filter::All, false);
		assert_eq!(selection.current.as_ref(), Some(&rows[0].key));

		selection.select(&rows[1].key);
		selection.update(&rows, Filter::Online, true);
		assert_eq!(selection.current.as_ref(), Some(&rows[0].key));
		selection.update(&rows, Filter::All, true);
		assert_eq!(selection.current.as_ref(), Some(&rows[1].key));
	}

	#[test]
	fn falls_back_to_the_first_visible_device_when_snapshots_change() {
		let first = row("one", RowStatus::Online, false);
		let second = row("two", RowStatus::Offline, true);
		let mut selection = Selection::default();
		selection.select(&first.key);
		selection.update(&[], Filter::All, false);
		assert!(selection.current.is_none());

		selection.update(std::slice::from_ref(&second), Filter::All, false);
		assert_eq!(selection.current.as_ref(), Some(&second.key));
		selection.update(&[first, second], Filter::Registered, true);
		assert_eq!(selection.current, Some(DeviceKey::Usb("two".into())));
	}

	#[test]
	fn reveals_the_restored_row_after_filter_change_without_repeating_on_refresh() {
		let rows: Vec<_> = (0..12)
			.map(|index| {
				let status = if index == 0 {
					RowStatus::Online
				} else {
					RowStatus::Offline
				};

				row(&format!("device-{index}"), status, true)
			})
			.collect();
		let mut selection = Selection::default();
		selection.select(&rows[11].key);

		assert_eq!(selection.update(&rows, Filter::Online, true), Some(0));
		assert_eq!(selection.current.as_ref(), Some(&rows[0].key));
		assert_eq!(selection.update(&rows, Filter::All, true), Some(11));
		assert_eq!(selection.current.as_ref(), Some(&rows[11].key));
		assert_eq!(selection.update(&rows, Filter::All, false), None);
		assert_eq!(selection.update(&rows, Filter::Registered, true), Some(11));
		assert_eq!(selection.update(&rows, Filter::Registered, false), None);
	}

	#[test]
	fn checks_pre_resize_visibility_with_the_users_current_scroll_offset() {
		let viewport = Bounds::new(point(px(0.), px(120.)), size(px(300.), px(440.)));
		let row = Bounds::new(point(px(0.), px(650.)), size(px(300.), px(78.)));

		assert!(intersects_list_viewport(row, viewport, px(-180.)));
		assert!(!intersects_list_viewport(row, viewport, px(-90.)));
		assert!(!intersects_list_viewport(row, viewport, px(-608.)));
	}

	fn row(serial: &str, status: RowStatus, registered: bool) -> DeviceRow {
		DeviceRow {
			key: DeviceKey::Usb(serial.into()),
			alias: String::new(),
			model: None,
			product_name: None,
			serial: Some(serial.into()),
			endpoint: None,
			status,
			registered,
			manually_disconnected: false,
			reconnect_authorized: false,
		}
	}
}
