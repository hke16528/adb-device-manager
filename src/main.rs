#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adb;
mod device_model;
mod inventory;
mod mirror;
mod reconnect;
mod reverse;
mod settings;
mod tool_path;
mod view;
mod worker;

use gpui::{
	App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_component::Root;
use gpui_kit_assets::AllAssets;
use gpui_platform::application;
#[cfg(windows)]
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
#[cfg(windows)]
use windows::core::{PCWSTR, w};

use crate::view::DeviceManager;

#[cfg(windows)]
const APP_USER_MODEL_ID: PCWSTR = w!("Hke16528.AdbDeviceManager");

fn main() {
	#[cfg(windows)]
	{
		// 창을 만들기 전에 정적 UTF-16 문자열로 프로세스의 작업 표시줄 ID를 지정한다.
		let result = unsafe { SetCurrentProcessExplicitAppUserModelID(APP_USER_MODEL_ID) };

		if let Err(error) = result {
			eprintln!("ADB 기기 관리자의 작업 표시줄 ID를 지정할 수 없습니다. {error}");
		}
	}

	application().with_assets(AllAssets).run(|cx: &mut App| {
		gpui_component::init(cx);
		view::bind_keys(cx);

		let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
		let options = WindowOptions {
			window_bounds: Some(WindowBounds::Windowed(bounds)),
			window_min_size: Some(size(px(850.), px(580.))),
			titlebar: Some(TitlebarOptions {
				title: Some("ADB 기기 관리자".into()),
				..Default::default()
			}),
			..Default::default()
		};

		cx.open_window(options, |window, cx| {
			let view = cx.new(|cx| DeviceManager::new(window, cx));
			cx.new(|cx| Root::new(view, window, cx))
		})
		.detach_and_log_err(cx);

		cx.activate(true);
	});
}
