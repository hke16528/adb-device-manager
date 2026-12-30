use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub(crate) fn resolve_executable(configured: &str, tool: &str) -> Option<PathBuf> {
	let executable = format!("{tool}{}", env::consts::EXE_SUFFIX);
	let application = env::current_exe().ok();
	let paths = env::var_os("PATH");

	find_executable(
		configured,
		&executable,
		application.as_deref(),
		paths.as_deref(),
	)
}

fn find_executable(
	configured: &str,
	executable: &str,
	application: Option<&Path>,
	paths: Option<&OsStr>,
) -> Option<PathBuf> {
	if !configured.is_empty() {
		let path = Path::new(configured);
		let has_valid_extension = !cfg!(windows)
			|| path
				.extension()
				.is_some_and(|suffix| suffix.eq_ignore_ascii_case("exe"));

		return (path.is_absolute() && path.is_file() && has_valid_extension)
			.then(|| path.to_path_buf());
	}

	if let Some(directory) = application.and_then(Path::parent) {
		let bundled = directory.join("tools").join(executable);

		if bundled.is_file() {
			return Some(bundled);
		}
	}

	env::split_paths(paths?)
		.filter(|path| path.is_absolute())
		.map(|path| path.join(executable))
		.find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
	use std::env;
	use std::fs::{self, File};

	use super::find_executable;

	#[test]
	fn selects_configured_then_bundled_then_path_for_each_tool() {
		let directory = tempfile::tempdir().unwrap();
		let installation = directory.path().join("한글 설치 경로");
		let bundled_directory = installation.join("tools");
		let path_directory = directory.path().join("시스템 도구");
		fs::create_dir_all(&bundled_directory).unwrap();
		fs::create_dir(&path_directory).unwrap();

		let application = installation.join("adb-device-manager.exe");
		let paths = env::join_paths([&path_directory]).unwrap();

		for executable in ["adb.exe", "scrcpy.exe"] {
			let configured = directory.path().join(format!("직접 지정한 {executable}"));
			let bundled = bundled_directory.join(executable);
			let path_tool = path_directory.join(executable);
			File::create(&configured).unwrap();
			File::create(&bundled).unwrap();
			File::create(&path_tool).unwrap();

			assert_eq!(
				find_executable(
					configured.to_str().unwrap(),
					executable,
					Some(&application),
					Some(&paths),
				),
				Some(configured),
			);
			assert_eq!(
				find_executable("", executable, Some(&application), Some(&paths)),
				Some(bundled.clone()),
			);

			fs::remove_file(bundled).unwrap();

			assert_eq!(
				find_executable("", executable, Some(&application), Some(&paths)),
				Some(path_tool),
			);
		}
	}

	#[test]
	fn rejects_unavailable_overrides_and_relative_search_paths() {
		let directory = tempfile::tempdir().unwrap();
		let executable = "adb.exe";
		let application = directory.path().join("adb-device-manager.exe");
		let bundled_directory = directory.path().join("tools");
		fs::create_dir(&bundled_directory).unwrap();
		File::create(bundled_directory.join(executable)).unwrap();

		let missing = directory.path().join("missing adb.exe");
		let relative_paths = env::join_paths([".", "tools"]).unwrap();

		assert_eq!(
			find_executable(
				missing.to_str().unwrap(),
				executable,
				Some(&application),
				None
			),
			None,
		);
		assert_eq!(
			find_executable(executable, executable, Some(&application), None),
			None
		);
		assert_eq!(
			find_executable("", executable, None, Some(&relative_paths)),
			None
		);
	}
}
