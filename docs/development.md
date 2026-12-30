# ADB Device Manager 개발 안내

[사용자용 README로 돌아가기](../README.md)

Windows용 데스크톱 앱은 Rust, GPUI, GPUI Component로 구성합니다. Android 기기 통신에는 공식 ADB를, 화면 미러링에는 scrcpy를 사용합니다.

## 소스에서 개발 실행

Windows x64에서 안정 버전 Rust의 `x86_64-pc-windows-msvc` 도구 체인, Visual Studio Build Tools의 **C++를 사용한 데스크톱 개발** 워크로드와 Windows SDK를 준비합니다. [Rust 설치](https://rustup.rs/) · [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/#build-tools-for-visual-studio)

ADB와 scrcpy가 있는 폴더를 PATH에 추가하거나 앱 오른쪽 위 **설정**에서 각 실행 파일의 전체 경로를 지정합니다. scrcpy는 압축을 푼 폴더에서 서버 파일 및 DLL과 함께 사용합니다. [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools) · [scrcpy Windows 배포판](https://github.com/Genymobile/scrcpy/blob/master/doc/windows.md)

새 PowerShell에서 저장소를 내려받고 앱을 실행합니다. PATH를 사용한다면 실행 전에 각 도구의 버전을 확인할 수 있습니다.

```powershell
git clone https://github.com/hke16528/adb-device-manager.git
cd adb-device-manager
adb version
scrcpy --version
cargo run --locked
```

### Zed와 pnpm

[pnpm](https://pnpm.io/installation)을 설치하고 Zed에서 프로젝트 폴더를 엽니다. `package.json`에서 **dev** 또는 **start** 옆 실행 버튼을 누르면 앱이 실행됩니다. **installer** 옆 실행 버튼을 누르면 설치 파일을 빌드합니다. 터미널에서도 같은 작업을 실행할 수 있습니다. [Zed 실행 버튼 안내](https://zed.dev/docs/extensions/languages#runnable-code-detection)

| 명령 | 동작 |
| --- | --- |
| `pnpm dev`, `pnpm start` | 개발 빌드 후 앱 실행 |
| `pnpm build` | 개발 빌드 |
| `pnpm test` | 자동 테스트 |
| `pnpm check` | 포맷 검사와 Clippy 경고 검사 |
| `pnpm installer` | Windows x64 NSIS 설치 파일 빌드 |

## Windows x64 설치 파일 빌드

개발 실행에 필요한 도구 체인과 pnpm을 준비한 뒤 저장소 루트에서 실행합니다.

```powershell
pnpm installer
```

첫 빌드에서 외부 도구 ZIP을 내려받으려면 GitHub에 접속할 수 있어야 합니다. 스크립트는 다운로드한 ZIP의 SHA-256을 검사해 `target/installer-cache`에 저장합니다. 이후 빌드에서는 SHA-256이 일치하는 캐시를 재사용합니다.

- scrcpy 4.1 공식 Windows x64 배포판에서 `scrcpy.exe`, 공식 `adb.exe`, `scrcpy-server`, DLL과 `LICENSE.txt`를 앱 옆 `tools` 폴더에 넣습니다. [scrcpy 4.1 공식 배포](https://github.com/Genymobile/scrcpy/releases/tag/v4.1)
- 설치 파일을 만들 때 기존 `makensis.exe`를 사용합니다. 설치된 컴파일러를 찾지 못하면 NSIS 3.13 포터블을 다운로드합니다. [Tauri 미러의 NSIS 3.13 ZIP](https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip)

`dist/ADB-Device-Manager-<버전>-windows-x64-setup.exe`가 생성됩니다. 파일 이름의 버전은 `Cargo.toml`의 앱 버전을 사용합니다.

## 개발 검증

Windows 개발 환경에서 Rust 1.100.0, GPUI 0.3.0, GPUI Component 1.2.0, ADB 37.0.3, scrcpy 4.1을 사용했습니다.

```powershell
cargo fmt --check
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

### Windows 화면 회귀 확인

| 확인 방법 | 기대 결과 |
| --- | --- |
| 한 화면을 넘는 목록에서 맨 아래 오프라인 기기 선택 후 **연결 → 전체** 전환 | 마지막 기기가 선택된 채 보이고 오른쪽에도 같은 기기가 표시됨 |
| 목록을 직접 위로 스크롤한 뒤 새로 고침 | 스크롤 위치가 선택 기기로 강제 이동하지 않음 |
| 긴 한글 별칭을 선택한 뒤 창을 최소 크기 850×580으로 축소 | 제목 끝에 말줄임표가 보이고 마우스를 올리면 전체 이름을 확인할 수 있음 |
| 등록 기기가 없을 때 **등록** 필터 선택 | 등록 방법이 표시되고 다른 기기가 있으면 **전체 기기 보기**로 돌아갈 수 있음 |

### 선택 실기기 테스트

아래 선택 테스트는 전용 테스트 기기에서 실행합니다. 한/영 검증은 기기의 기본 입력기에 맞춰 Gboard에는 `ctrl_space`, 삼성 키보드에는 `shift_space` 테스트를 실행합니다. **한영 키 검증 - 이 창을 클릭하세요** 창에 포커스를 두면 전환 입력을 두 번 보냅니다. 리버스 테스트는 지정한 빈 포트의 매핑을 만들고 변경한 다음 정리합니다. PATH 이외의 실행 파일은 `ADB_DEVICE_MANAGER_TEST_ADB_PATH`와 `ADB_DEVICE_MANAGER_TEST_SCRCPY_PATH`에 전체 경로로 지정할 수 있습니다.

```powershell
adb devices -l
$env:ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL = '<테스트 기기 식별자>'
cargo test opens_tracks_and_closes_owned_scrcpy_window -- --ignored
cargo test forwards_hangul_to_scrcpy_as_shift_space -- --ignored --nocapture
cargo test forwards_hangul_to_scrcpy_as_ctrl_space -- --ignored --nocapture
$env:ADB_DEVICE_MANAGER_TEST_REVERSE_SERIAL = $env:ADB_DEVICE_MANAGER_TEST_MIRROR_SERIAL
$env:ADB_DEVICE_MANAGER_TEST_REVERSE_PORT = '<비어 있는 기기 TCP 포트>'
cargo test applies_edits_restores_and_removes_reverse_on_selected_device -- --ignored
```
