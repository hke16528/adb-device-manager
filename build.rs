use std::{env, ffi::OsStr};

use embed_resource::{CompilationResult, ParamsMacrosAndIncludeDirs, compile_for};

fn main() -> Result<(), CompilationResult> {
	println!("cargo::rerun-if-changed=assets/windows/app.rc");
	println!("cargo::rerun-if-changed=assets/windows/app.ico");

	if env::var_os("CARGO_CFG_TARGET_OS").as_deref() != Some(OsStr::new("windows")) {
		return Ok(());
	}

	let version_numbers = format!(
		"APP_VERSION_NUMERIC={},{},{},0",
		env!("CARGO_PKG_VERSION_MAJOR"),
		env!("CARGO_PKG_VERSION_MINOR"),
		env!("CARGO_PKG_VERSION_PATCH"),
	);
	let version_string = concat!("APP_VERSION_STRING=\"", env!("CARGO_PKG_VERSION"), "\"");

	// GPUI는 실행 파일의 아이콘 리소스 ID 1을 Windows 창 클래스에 사용한다.
	compile_for(
		"assets/windows/app.rc",
		["adb-device-manager"],
		ParamsMacrosAndIncludeDirs(
			[version_numbers.as_str(), version_string],
			["assets/windows"],
		),
	)
	.manifest_required()
}
