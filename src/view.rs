mod forms;
mod reverse;

use std::sync::mpsc::Sender;

use gpui::prelude::FluentBuilder;
use gpui::{
	App, AppContext, ClipboardItem, Context, Div, Entity, FontWeight, InteractiveElement,
	IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window, div, px, svg,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::InputState;
use gpui_component::{ActiveTheme, Disableable, Sizable};

use crate::adb::Transport;
use crate::inventory::{DeviceKey, DeviceRow, RowStatus};
use crate::mirror;
use crate::reconnect::{
	Phase as ReconnectPhase, Progress as ReconnectProgress, Trigger as ReconnectTrigger,
};
use crate::reverse::Rule;
use crate::worker::{self, Event, MirrorPhase, Request, Snapshot, WorkerChannels};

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

pub(crate) struct DeviceManager {
	worker: Option<Sender<Request>>,
	snapshot: Snapshot,
	selected: Option<DeviceKey>,
	filter: Filter,
	panel: Panel,
	busy: bool,
	loading: bool,
	notice: Option<Notice>,
	connect_address: Entity<InputState>,
	pair_address: Entity<InputState>,
	pair_code: Entity<InputState>,
	alias: Entity<InputState>,
	adb_path: Entity<InputState>,
	auto_reconnect: bool,
	scrcpy_path: Entity<InputState>,
	always_on_top: bool,
	reverse_device_port: Entity<InputState>,
	reverse_pc_port: Entity<InputState>,
	reverse_editing: Option<Rule>,
	reverse_pending: Option<Rule>,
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
		let alias = cx.new(|cx| InputState::new(window, cx).placeholder("별칭 (선택 사항)"));
		let adb_path = cx.new(|cx| InputState::new(window, cx).placeholder("PATH에서 자동 검색"));
		let scrcpy_path =
			cx.new(|cx| InputState::new(window, cx).placeholder("PATH에서 자동 검색"));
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
			selected: None,
			filter: Filter::All,
			panel: Panel::Details,
			busy: false,
			loading,
			notice,
			connect_address,
			pair_address,
			pair_code,
			alias,
			adb_path,
			auto_reconnect: true,
			scrcpy_path,
			always_on_top: false,
			reverse_device_port,
			reverse_pc_port,
			reverse_editing: None,
			reverse_pending: None,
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

				if let Some(rule) = self.reverse_pending.take()
					&& result.is_ok()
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
		if let Some(row) = self.snapshot.rows.iter().find(|row| row.key == *key) {
			self.alias.update(cx, |state, cx| {
				state.set_value(row.alias.clone(), window, cx)
			});
		}

		self.selected = Some(key.clone());
		self.open_panel(Panel::Details, window, cx);
	}

	fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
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
			self.pair_code
				.update(cx, |state, cx| state.set_value("", window, cx));
		}

		if self.panel == Panel::Reverse && panel != Panel::Reverse {
			self.observe_reverse(None, cx);
		}

		self.panel = panel;
		cx.notify();
	}

	fn set_error(&mut self, text: String, cx: &mut Context<Self>) {
		self.notice = Some(Notice { text, error: true });
		cx.notify();
	}

	fn selected_row(&self) -> Option<&DeviceRow> {
		let key = self.selected.as_ref()?;

		self.snapshot.rows.iter().find(|row| &row.key == key)
	}

	fn render_header(&self, cx: &mut Context<Self>) -> Div {
		let online = self
			.snapshot
			.rows
			.iter()
			.filter(|row| row.status == RowStatus::Online)
			.count();
		let overview = if self.loading {
			"기기를 검색하는 중입니다.".into()
		} else {
			format!("{}대 중 {}대 연결됨", self.snapshot.rows.len(), online)
		};

		div()
			.flex()
			.items_center()
			.justify_between()
			.gap_4()
			.px_6()
			.py_5()
			.border_b_1()
			.border_color(cx.theme().border)
			.child(
				div()
					.min_w_0()
					.flex()
					.flex_col()
					.gap_1()
					.child(
						div()
							.text_size(px(25.))
							.font_weight(FontWeight::SEMIBOLD)
							.child("기기 관리"),
					)
					.child(
						div()
							.text_sm()
							.text_color(cx.theme().muted_foreground)
							.child(overview),
					),
			)
			.child(
				div()
					.flex()
					.items_center()
					.gap_2()
					.child(
						Button::new("refresh")
							.label("새로 고침")
							.disabled(self.busy)
							.on_click(
								cx.listener(|view, _, _, cx| view.request(Request::Refresh, cx)),
							),
					)
					.child(
						Button::new("connect-address")
							.label("주소로 연결")
							.on_click(cx.listener(|view, _, window, cx| {
								view.open_panel(Panel::Connect, window, cx)
							})),
					)
					.child(
						Button::new("pair-device")
							.primary()
							.label("무선 페어링")
							.on_click(cx.listener(|view, _, window, cx| {
								view.open_panel(Panel::Pair, window, cx)
							})),
					),
			)
	}

	fn render_navigation(&self, cx: &mut Context<Self>) -> Div {
		let buttons = [
			(Filter::All, "전체 기기"),
			(Filter::Online, "연결된 기기"),
			(Filter::Registered, "등록된 기기"),
		];
		let buttons = buttons.into_iter().map(|(filter, label)| {
			let button = Button::new(label).label(label).justify_start().w_full();
			let button = if self.filter == filter && self.panel != Panel::Settings {
				button.secondary()
			} else {
				button.ghost()
			};

			button.on_click(cx.listener(move |view, _, window, cx| {
				view.filter = filter;
				view.open_panel(Panel::Details, window, cx);
			}))
		});

		div()
			.flex()
			.flex_col()
			.w(px(147.))
			.flex_shrink_0()
			.p_3()
			.gap_1()
			.bg(cx.theme().muted)
			.border_r_1()
			.border_color(cx.theme().border)
			.children(buttons)
			.child(div().flex_1())
			.child(
				Button::new("settings")
					.ghost()
					.label("설정")
					.justify_start()
					.w_full()
					.on_click(cx.listener(|view, _, window, cx| {
						view.open_panel(Panel::Settings, window, cx)
					})),
			)
	}

	fn render_list(&self, cx: &mut Context<Self>) -> Div {
		let rows: Vec<_> = self
			.snapshot
			.rows
			.iter()
			.filter(|row| match self.filter {
				Filter::All => true,
				Filter::Online => row.status == RowStatus::Online,
				Filter::Registered => row.registered,
			})
			.collect();
		let title = match self.filter {
			Filter::All => "전체 기기",
			Filter::Online => "연결된 기기",
			Filter::Registered => "등록된 기기",
		};
		let empty = if self.loading {
			"기기를 검색하는 중입니다."
		} else if self.snapshot.adb_issue.is_some() {
			"설정에서 ADB 실행 파일 경로를 확인해 주세요."
		} else {
			match self.filter {
				Filter::All => "USB로 기기를 연결하거나 무선 페어링을 시작하세요.",
				Filter::Online => "현재 연결된 기기가 없습니다.",
				Filter::Registered => "기기를 선택해 등록하면 오프라인에서도 여기에 표시됩니다.",
			}
		};

		div()
			.flex_1()
			.min_w_0()
			.min_h_0()
			.flex()
			.flex_col()
			.gap_3()
			.p_4()
			.child(
				div()
					.flex()
					.items_center()
					.gap_2()
					.child(div().font_weight(FontWeight::SEMIBOLD).child(title))
					.child(
						div()
							.text_sm()
							.text_color(cx.theme().muted_foreground)
							.child(rows.len().to_string()),
					),
			)
			.child(
				div()
					.id("device-list")
					.flex_1()
					.min_h_0()
					.overflow_y_scroll()
					.child(
						div()
							.flex()
							.flex_col()
							.gap_2()
							.when(rows.is_empty(), |view| {
								view.child(
									div()
										.p_4()
										.rounded_md()
										.border_1()
										.border_color(cx.theme().border)
										.text_sm()
										.text_color(cx.theme().muted_foreground)
										.child(empty),
								)
							})
							.children(rows.into_iter().map(|row| self.render_row(row, cx))),
					),
			)
	}

	fn render_row(&self, row: &DeviceRow, cx: &mut Context<Self>) -> Button {
		let selected = self.selected.as_ref() == Some(&row.key) && self.panel == Panel::Details;
		let key = row.key.clone();
		let transport = row.key.transport();
		let summary = row.endpoint.map_or_else(
			|| transport_label(transport).to_owned(),
			|address| format!("{}  ·  {address}", transport_label(transport)),
		);
		let mut state_summary = row.identity_subtitle();
		state_summary.push(&summary);
		let summary = state_summary.join("  ·  ");
		let row_id = format!("device-{:?}", row.key);
		let button = Button::new(row_id).w_full().h(px(62.)).justify_start();
		let button = if selected {
			button.secondary()
		} else {
			button.ghost().border_1().border_color(cx.theme().border)
		};

		button
			.child(
				div()
					.flex()
					.items_center()
					.gap_3()
					.w_full()
					.min_w_0()
					.child(
						div()
							.flex()
							.items_center()
							.justify_center()
							.size(px(34.))
							.flex_shrink_0()
							.rounded_md()
							.bg(cx.theme().muted)
							.child(
								svg()
									.path(transport_icon(transport))
									.size(px(16.))
									.text_color(cx.theme().foreground),
							),
					)
					.child(
						div()
							.flex_1()
							.min_w_0()
							.flex()
							.flex_col()
							.gap_1()
							.child(
								div()
									.text_sm()
									.font_weight(FontWeight::SEMIBOLD)
									.truncate()
									.child(row.title()),
							)
							.child(
								div()
									.text_xs()
									.text_color(cx.theme().muted_foreground)
									.truncate()
									.child(summary),
							),
					)
					.child(status_badge(row.status, cx)),
			)
			.on_click(cx.listener(move |view, _, window, cx| view.select(&key, window, cx)))
	}

	fn render_details(&self, cx: &mut Context<Self>) -> Div {
		let Some(row) = self.selected_row() else {
			return div()
				.flex()
				.flex_col()
				.gap_2()
				.child(
					div()
						.text_lg()
						.font_weight(FontWeight::SEMIBOLD)
						.child("기기 정보"),
				)
				.child(
					div()
						.text_sm()
						.text_color(cx.theme().muted_foreground)
						.child("목록에서 기기를 선택하세요."),
				);
		};
		let serial = row.serial.clone().unwrap_or_else(|| row.key.identifier());
		let address = row
			.endpoint
			.map_or_else(|| "—".to_owned(), |address| address.to_string());
		let wifi = row.key.transport() == Transport::Wifi;

		div()
			.flex()
			.flex_col()
			.gap_4()
			.child(
				div()
					.flex()
					.flex_col()
					.gap_2()
					.child(
						div()
							.text_lg()
							.font_weight(FontWeight::SEMIBOLD)
							.child(row.title()),
					)
					.child(
						div()
							.flex()
							.items_center()
							.gap_2()
							.child(status_badge(row.status, cx))
							.when(row.registered, |view| {
								view.child(
									div()
										.text_xs()
										.text_color(cx.theme().muted_foreground)
										.child("등록됨"),
								)
							}),
					),
			)
			.child(
				div()
					.flex()
					.flex_col()
					.gap_2()
					.text_sm()
					.child(detail(
						"연결 방식",
						transport_label(row.key.transport()),
						cx,
					))
					.when(wifi, |view| view.child(detail("연결 주소", address, cx)))
					.child(detail("ADB 식별자", serial.clone(), cx))
					.when_some(
						row.product_name
							.as_ref()
							.filter(|name| *name != &row.title()),
						|view, name| view.child(detail("제품명", name.clone(), cx)),
					)
					.when_some(
						row.model_label().filter(|model| *model != row.title()),
						|view, model| view.child(detail("모델 번호", model.to_owned(), cx)),
					),
			)
			.when(row.status == RowStatus::Unauthorized, |view| {
				view.child(
					div()
						.text_sm()
						.text_color(cx.theme().warning)
						.child("기기 화면에서 디버깅을 허용해 주세요."),
				)
			})
			.when(row.manually_disconnected, |view| {
				view.child(
					div()
						.text_sm()
						.text_color(cx.theme().muted_foreground)
						.child("이 기기에 대한 앱의 자동 재연결이 중지되었습니다."),
				)
			})
			.when_some(
				self.snapshot
					.reconnect
					.iter()
					.find(|progress| progress.key == row.key),
				|view, progress| view.child(render_reconnect_progress(progress, cx)),
			)
			.child(self.render_device_actions(row, serial, cx))
			.child(self.render_mirror(row, cx))
			.when(
				row.registered
					|| row.status == RowStatus::Online
					|| !self.snapshot.settings.reverse.rules(&row.key).is_empty(),
				|view| {
					view.child(
						Button::new("open-reverse").label("포트 매핑").on_click(
							cx.listener(|view, _, window, cx| view.open_reverse(window, cx)),
						),
					)
				},
			)
			.child(div().h_px().bg(cx.theme().border))
			.child(self.render_registration(row.registered, row.key.clone(), cx))
	}

	fn render_mirror(&self, row: &DeviceRow, cx: &mut Context<Self>) -> Div {
		let phase = self
			.snapshot
			.mirrors
			.iter()
			.find(|session| session.key == row.key)
			.map(|session| session.phase);
		let (label, enabled) = match phase {
			Some(MirrorPhase::Starting) => ("미러링 시작 중", false),
			Some(MirrorPhase::Running) => ("미러링 닫기", !self.busy),
			Some(MirrorPhase::Closing) => ("미러링 종료 중", false),
			None => ("미러링 열기", row.status == RowStatus::Online && !self.busy),
		};
		let key = row.key.clone();

		div().flex().flex_col().gap_2()
			.child(Button::new("mirror-toggle").primary().label(label).disabled(!enabled)
				.on_click(cx.listener(move |view, _, _, cx| {
					let request = if phase == Some(MirrorPhase::Running) { Request::StopMirror(key.clone()) }
						else { Request::StartMirror(key.clone()) };
					view.request(request, cx);
				})))
			.when(row.status == RowStatus::Online || phase.is_some(), |view| {
				view.child(div().flex().flex_col().gap_1().p_2().rounded_md().bg(cx.theme().muted).text_xs()
					.child(div().font_weight(FontWeight::SEMIBOLD).child("한글 전환  한/영 또는 Shift+Space"))
					.child("전환 키는 기기 설정에 따라 달라집니다. 미러링 창에서 왼쪽 Alt+K로 물리 키보드 설정을 열고 삼성 키보드의 한국어 및 언어 전환 방법을 확인하세요.")
					.child("붙여넣기  Ctrl+V 또는 왼쪽 Alt+V"))
			})
	}

	fn render_device_actions(
		&self,
		row: &DeviceRow,
		serial: String,
		cx: &mut Context<Self>,
	) -> Div {
		let connect_key = row.key.clone();
		let disconnect_key = row.key.clone();
		let wifi = row.key.transport() == Transport::Wifi;
		let can_resume = wifi && row.status == RowStatus::Online && row.manually_disconnected;
		let can_connect = wifi
			&& matches!(
				row.status,
				RowStatus::Offline | RowStatus::Disconnected | RowStatus::Discovered
			);
		let can_reconnect_usb = row.key.transport() == Transport::Usb
			&& row.status == RowStatus::Offline
			&& row.serial.is_some();

		div()
			.flex()
			.flex_wrap()
			.gap_2()
			.when(can_connect || can_resume || can_reconnect_usb, |view| {
				view.child(
					Button::new("device-connect")
						.primary()
						.small()
						.disabled(self.busy)
						.label(if can_resume {
							"재연결 허용"
						} else if can_reconnect_usb {
							"USB 재연결"
						} else {
							"연결"
						})
						.on_click(cx.listener(move |view, _, _, cx| {
							view.request(Request::Connect(connect_key.clone()), cx)
						})),
				)
			})
			.when(wifi && row.serial.is_some(), |view| {
				view.child(
					Button::new("device-disconnect")
						.small()
						.label("연결 해제")
						.disabled(self.busy)
						.on_click(cx.listener(move |view, _, _, cx| {
							view.request(Request::Disconnect(disconnect_key.clone()), cx)
						})),
				)
			})
			.child(
				Button::new("copy-serial")
					.ghost()
					.small()
					.label("식별자 복사")
					.on_click(move |_, _, cx| {
						cx.write_to_clipboard(ClipboardItem::new_string(serial.clone()))
					}),
			)
	}

	fn render_status_line(&self, cx: &mut Context<Self>) -> Div {
		let errors = [
			&self.snapshot.adb_issue,
			&self.snapshot.discovery_issue,
			&self.snapshot.storage_issue,
			&self.snapshot.mirror_issue,
		]
		.into_iter()
		.flatten();
		let mut line = div()
			.px_4()
			.py_2()
			.flex()
			.flex_col()
			.gap_1()
			.border_t_1()
			.border_color(cx.theme().border)
			.text_xs();

		for error in errors {
			line = line.child(div().text_color(cx.theme().warning).child(error.clone()));
		}

		if let Some(notice) = &self.notice {
			let color = if notice.error {
				cx.theme().danger
			} else {
				cx.theme().success
			};

			return line.child(div().text_color(color).child(notice.text.clone()));
		}

		let status = if self.busy {
			"ADB 작업을 처리하는 중입니다."
		} else if self.loading {
			"ADB 상태를 확인하는 중입니다."
		} else if self.snapshot.adb_issue.is_some() {
			"ADB 사용 불가"
		} else if self.snapshot.settings.auto_reconnect {
			"등록된 무선 기기 자동 재연결 켜짐"
		} else {
			"등록된 무선 기기 자동 재연결 꺼짐"
		};

		line.child(div().text_color(cx.theme().muted_foreground).child(status))
	}
}

impl Render for DeviceManager {
	fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let panel = match self.panel {
			Panel::Details => self.render_details(cx),
			Panel::Pair => self.render_pair(cx),
			Panel::Connect => self.render_connect(cx),
			Panel::Settings => self.render_settings(cx),
			Panel::Reverse => self.render_reverse(cx),
		};

		div()
			.size_full()
			.flex()
			.flex_col()
			.overflow_hidden()
			.text_sm()
			.bg(cx.theme().background)
			.text_color(cx.theme().foreground)
			.child(self.render_header(cx))
			.child(
				div()
					.flex_1()
					.min_h_0()
					.flex()
					.child(self.render_navigation(cx))
					.child(self.render_list(cx))
					.child(
						div()
							.id("details-panel")
							.w(px(if self.panel == Panel::Reverse {
								415.
							} else {
								328.
							}))
							.flex_shrink_0()
							.min_h_0()
							.overflow_y_scroll()
							.border_l_1()
							.border_color(cx.theme().border)
							.p_4()
							.child(panel),
					),
			)
			.child(self.render_status_line(cx))
	}
}

fn status_badge(status: RowStatus, cx: &Context<DeviceManager>) -> Div {
	let (label, color) = match status {
		RowStatus::Online => ("연결됨", cx.theme().success),
		RowStatus::Offline => ("오프라인", cx.theme().muted_foreground),
		RowStatus::Unauthorized => ("승인 필요", cx.theme().warning),
		RowStatus::Restricted => ("제한 상태", cx.theme().warning),
		RowStatus::Disconnected => ("연결 해제", cx.theme().muted_foreground),
		RowStatus::Discovered => ("검색됨", cx.theme().info),
		RowStatus::Unknown => ("확인 불가", cx.theme().muted_foreground),
	};

	div()
		.flex()
		.items_center()
		.flex_shrink_0()
		.gap_1()
		.px_2()
		.py_1()
		.rounded_full()
		.bg(color.opacity(0.12))
		.text_color(color)
		.text_xs()
		.child(div().size(px(5.)).rounded_full().bg(color))
		.child(label)
}

fn detail(label: &'static str, value: impl IntoElement, cx: &Context<DeviceManager>) -> Div {
	div()
		.flex()
		.flex_col()
		.gap_1()
		.child(
			div()
				.text_xs()
				.text_color(cx.theme().muted_foreground)
				.child(label),
		)
		.child(div().text_sm().child(value))
}

fn transport_label(transport: Transport) -> &'static str {
	match transport {
		Transport::Usb => "USB",
		Transport::Wifi => "Wi-Fi",
		Transport::Emulator => "에뮬레이터",
	}
}

fn render_reconnect_progress(progress: &ReconnectProgress, cx: &Context<DeviceManager>) -> Div {
	let count = format!("자동 재연결 {} / {}회", progress.used, progress.limit);
	let status = match progress.phase {
		ReconnectPhase::Ready => "다음 재연결을 준비 중입니다.",
		ReconnectPhase::WaitingToRetry => "다음 시도까지 대기 중입니다.",
		ReconnectPhase::WaitingForAddress => "기기의 무선 연결 주소를 찾는 중입니다.",
		ReconnectPhase::WaitingForAdb => "ADB가 응답할 때까지 대기 중입니다.",
		ReconnectPhase::WaitingForAuthorization => "기기에서 디버깅 연결을 승인해 주세요.",
		ReconnectPhase::Restricted => "기기가 제한된 상태여서 자동 재연결을 대기 중입니다.",
		ReconnectPhase::Exhausted => "이번 자동 재연결 시도 횟수를 모두 사용했습니다.",
	};
	let trigger = match progress.trigger {
		Some(ReconnectTrigger::AddressChanged) => {
			Some("연결 주소 변경을 감지해 재시도를 시작했습니다.")
		}
		Some(ReconnectTrigger::Rediscovered) => {
			Some("mDNS에서 기기를 다시 발견해 재시도를 시작했습니다.")
		}
		None => None,
	};

	div().flex().flex_col().gap_1().p_2().rounded_md().bg(cx.theme().muted).text_sm()
		.child(div().font_weight(FontWeight::SEMIBOLD).child(count))
		.child(status)
		.when_some(trigger, |view, trigger| view.child(div().text_xs().text_color(cx.theme().muted_foreground).child(trigger)))
		.when_some(progress.error.as_ref(), |view, error| {
			view.child(div().text_xs().text_color(cx.theme().warning).child(format!("최근 실패  {error}")))
		})
		.when(progress.phase == ReconnectPhase::Exhausted, |view| {
			view.child(div().text_xs().text_color(cx.theme().muted_foreground)
				.child("기기의 무선 디버깅과 연결 주소를 확인한 뒤 아래의 ‘연결’ 또는 상단의 ‘주소로 연결’을 사용하세요."))
		})
}

fn transport_icon(transport: Transport) -> &'static str {
	match transport {
		Transport::Usb => "icons/usb.svg",
		Transport::Wifi => "icons/wifi.svg",
		Transport::Emulator => "icons/monitor.svg",
	}
}
