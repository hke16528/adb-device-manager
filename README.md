# ADB Device Manager

Windows에서 USB와 Wi-Fi로 연결한 Android 기기를 관리하는 한국어 데스크톱 앱입니다. 왼쪽 목록에서 기기를 선택하고 오른쪽에서 화면 미러링, 포트 매핑, 별칭 등록을 할 수 있습니다.

Rust, GPUI, GPUI Component로 네이티브 화면을 구성합니다. 기기 통신에는 공식 ADB를, 화면 미러링에는 scrcpy를 사용합니다.

## Windows x64에서 설치하기

1. `ADB-Device-Manager-0.1.1-windows-x64-setup.exe`를 실행합니다. 설치 파일은 코드 서명되지 않았습니다.
2. **설치 범위 선택**에서 **현재 사용자만** 또는 **모든 사용자**를 선택합니다. 기본 선택은 **현재 사용자만**입니다. 모든 사용자 설치와 제거에는 관리자 권한이 필요합니다.
3. 처음 설치할 때 **설치 위치 선택**에서 폴더를 지정합니다. 개인 설치의 기본 위치는 `%LOCALAPPDATA%\Programs\ADB Device Manager`이며 새 폴더나 빈 폴더를 선택할 수 있습니다. 모든 사용자 설치의 기본 위치는 `%ProgramFiles%\ADB Device Manager`이며 일반 사용자가 수정할 수 없는 상위 폴더 아래에 새 폴더를 지정합니다.
4. 선택한 범위에 이미 설치된 경우 두 버전과 설치 경로를 확인합니다. 새 버전이면 업데이트, 같은 버전이면 재설치를 선택할 수 있습니다. **예**를 선택하면 기존 경로에 설치합니다. 더 최신 버전이 이미 설치되어 있으면 안내를 확인하고 설치 마법사를 닫습니다.
5. 설치를 마친 뒤 시작 메뉴나 바탕 화면에서 **ADB Device Manager**를 엽니다.
6. 제거하려면 Windows **설정 → 앱 → 설치된 앱**에서 **ADB Device Manager**를 제거합니다. 제거 후에도 `%LOCALAPPDATA%\ADB Device Manager\settings.json`의 설정은 보존됩니다.

설치본에는 ADB와 scrcpy가 포함됩니다. 앱은 **설정**에 입력한 실행 파일의 전체 경로를 우선 사용합니다. 경로를 비워 두면 앱 실행 파일 옆 `tools` 폴더에서 찾고, 거기에 없으면 시스템 PATH를 검색합니다. 기존에 지정한 경로가 잘못되었으면 **설정**에서 해당 값을 비우고 저장해 자동 검색을 사용하세요.

## Windows x64 설치 파일 빌드

Windows x64에서 pnpm, 안정 버전 Rust의 `x86_64-pc-windows-msvc` 도구 체인, Visual Studio Build Tools의 **C++를 사용한 데스크톱 개발** 워크로드와 Windows SDK를 준비합니다. [pnpm 설치](https://pnpm.io/installation) · [Rust 설치](https://rustup.rs/) · [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/#build-tools-for-visual-studio)

```powershell
git clone https://github.com/hke16528/adb-device-manager.git
cd adb-device-manager
pnpm installer
```

첫 빌드에서 외부 도구 ZIP을 내려받으려면 GitHub에 접속할 수 있어야 합니다. 스크립트는 다운로드한 ZIP의 SHA-256을 검사해 `target/installer-cache`에 저장합니다. 이후 빌드에서는 SHA-256이 일치하는 캐시를 재사용합니다.

- scrcpy 4.1 공식 Windows x64 배포판에서 `scrcpy.exe`, 공식 `adb.exe`, `scrcpy-server`, DLL과 `LICENSE.txt`를 앱 옆 `tools` 폴더에 넣습니다. [scrcpy 4.1 공식 배포](https://github.com/Genymobile/scrcpy/releases/tag/v4.1)
- 설치 파일을 만들 때 기존 `makensis.exe`를 사용합니다. 설치된 컴파일러를 찾지 못하면 NSIS 3.13 포터블을 다운로드합니다. [Tauri 미러의 NSIS 3.13 ZIP](https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip)

설치 파일 이름에 `Cargo.toml`의 앱 버전을 사용합니다. 현재 산출물은 `dist/ADB-Device-Manager-0.1.1-windows-x64-setup.exe`입니다.

## 소스에서 개발 실행

소스에서 앱을 실행할 때는 ADB와 scrcpy의 실행 환경을 준비합니다. scrcpy는 압축을 푼 폴더에서 서버 파일 및 DLL과 함께 사용합니다. 두 실행 파일이 있는 폴더를 PATH에 추가하거나 앱 오른쪽 위 **설정**에서 각 실행 파일의 전체 경로를 지정합니다. [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools) · [scrcpy Windows 배포판](https://github.com/Genymobile/scrcpy/blob/master/doc/windows.md)

PATH를 설정했다면 새 PowerShell에서 실행 파일을 확인하고 프로젝트 폴더에서 앱을 시작합니다.

```powershell
adb version
scrcpy --version
cargo run --locked
```

### Zed와 pnpm

Zed에서 프로젝트 폴더를 열고 `package.json`에서 **dev** 또는 **start** 옆 실행 버튼을 누르면 앱이 실행됩니다. **installer** 옆 실행 버튼을 누르면 설치 파일을 빌드합니다. 터미널에서 같은 작업을 실행할 수 있습니다. [Zed 실행 버튼 안내](https://zed.dev/docs/extensions/languages#runnable-code-detection)

| 명령 | 동작 |
| --- | --- |
| `pnpm dev`, `pnpm start` | 개발 빌드 후 앱 실행 |
| `pnpm build` | 개발 빌드 |
| `pnpm test` | 자동 테스트 |
| `pnpm check` | 포맷 검사와 Clippy 경고 검사 |
| `pnpm installer` | Windows x64 NSIS 설치 파일 빌드 |

## 기기 관리 화면

목록 상단의 필터 옆 숫자는 각 조건에 맞는 기기 수입니다. 등록한 기기가 연결되어 있으면 **등록**과 **연결** 양쪽에 표시됩니다.

| 필터 | 표시되는 기기 |
| --- | --- |
| 전체 | ADB가 감지한 기기, 무선으로 발견한 기기, 오프라인 등록 기기 |
| 등록 | 이 PC의 앱에 저장한 기기 |
| 연결 | 현재 ADB로 작업할 수 있는 기기 |

목록에는 별칭을 우선 표시합니다. 별칭이 없으면 제품명이나 모델 번호로 기기를 구분합니다. 갤럭시 S22 Ultra(SM-S908N), 갤럭시 S24+(SM-S926N), 갤럭시 탭 A 10.1 2019(SM-T510)는 한국어 제품명을 표시합니다.

- **기기 선택** — 필터를 바꿔 선택한 기기가 잠시 사라져도 원래 필터로 돌아오면 해당 행과 상세 정보가 함께 복원됩니다. 새로 고침은 사용자가 스크롤한 위치를 유지합니다.
- **이름과 식별자** — 긴 이름은 말줄임표로 표시됩니다. 상세 제목에 마우스를 올리면 전체 이름을 볼 수 있습니다. ADB 식별자 옆 **복사**를 누르면 전체 값이 복사됩니다.
- **별칭** — 상세 화면에서 기기 이름 옆 연필 아이콘을 눌러 편집합니다. `Enter`로 저장하고 `Esc`로 취소합니다. 별칭을 비우거나 공백만 입력해 저장하면 기기 등록은 유지되며, 목록과 상세에 제품명, 모델 번호, ADB 식별자 순으로 확인 가능한 기본 이름을 표시합니다. 저장 전 입력은 기기별로 유지됩니다.
- **화면 이동** — 주소 연결, 페어링, 설정, 포트 매핑 화면에서 `Esc`를 누르면 기기 정보로 돌아갑니다. 목록과 작업 영역은 독립적으로 스크롤할 수 있습니다.

## 기기 연결

- **USB**로 연결하려면 기기 개발자 옵션에서 USB 디버깅을 켜고 PC 인증 요청을 확인합니다. ADB에 오프라인으로 남아 있는 USB 기기는 **USB 재연결**을 시도할 수 있습니다.
- **무선 페어링**에서 Android의 ‘페어링 코드로 기기 페어링’ 화면에 나온 주소와 6자리 코드를 사용합니다. 페어링 코드는 JSON이나 명령줄 인수에 남기지 않습니다.
- **주소로 연결**에서는 무선 디버깅 기본 화면의 IP 주소와 연결 포트를 `IP:포트` 형식으로 입력합니다. 페어링 화면의 임시 포트와 구분하세요.
- 상세의 **기기 정보**에서 **기기 등록**을 누르면 별칭 없이도 기기를 등록할 수 있습니다. 등록된 기기는 연결을 끊은 뒤에도 목록에 남습니다. 앱에서 등록을 삭제해도 기기의 ADB 페어링은 유지됩니다.

### 검색된 기기에서 페어링하기

목록과 상세 화면에 이 PC의 ADB 기록을 기준으로 **페어링됨**, **미페어링**, **페어링 확인 불가**를 표시합니다. USB 기기나 무선 디버깅 서비스로 식별되지 않은 단순 TCP 주소에는 표시하지 않습니다. 기기에서 PC를 삭제해도 PC 쪽 기록이 남을 수 있습니다.

1. 검색된 기기를 선택하고 **페어링**을 누릅니다. 기록이 있는데도 연결되지 않으면 **다시 페어링**을 사용합니다.
2. Android의 **무선 디버깅 → 페어링 코드로 기기 페어링**을 엽니다.
3. 기기의 페어링 주소를 하나로 확인하면 자동으로 채웁니다. 자동으로 채워지지 않으면 기기 화면에 표시된 주소와 포트를 선택하거나 직접 입력합니다.
4. 기기의 6자리 코드를 입력하고 **페어링 시작**을 누릅니다. 성공하면 기기가 등록되고 연결 주소가 확인되면 연결을 시도합니다.

### 무선 재연결

ADB가 알리는 mDNS 서비스 이름을 기준으로 연결 포트 변경을 추적합니다. mDNS를 사용할 수 없는 네트워크에서 주소로만 등록한 경우 변경된 주소를 직접 입력해야 할 수 있습니다. USB와 무선은 별도 연결로 표시됩니다.

등록된 무선 기기의 연결이 끊기면 한 회차에 최대 세 번 재시도합니다. 주소가 바뀌거나 mDNS 광고가 사라졌다가 다시 발견되면 같은 장애 동안 최대 두 회차를 추가로 시작합니다. **기기 정보**에서 시도 횟수, 대기 상태, 최근 실패 원인을 확인할 수 있습니다. 시도 횟수를 모두 사용한 경우 기기의 무선 디버깅과 연결 주소를 확인하고 **연결** 또는 **주소로 연결**을 사용하세요. 앱에서 직접 연결을 해제하면 해당 기기의 자동 재시도를 멈춥니다.

목록에서 **검색됨**으로 표시되어도 ADB 연결이 완료된 상태는 아닙니다. 연결에 실패하면 아래 명령으로 기기 상태와 무선 디버깅 서비스의 현재 주소를 확인하세요. 설치본의 ADB로 확인할 때는 설치 폴더의 `tools\adb.exe`를 사용하세요.

```powershell
adb devices -l
adb mdns services
```

## 미러링

연결된 기기를 선택하고 **미러링 열기**를 누릅니다. 기기마다 독립된 scrcpy 창이 열립니다. 창 위치와 크기는 기기별로 기억하며, 설정의 **새 미러링 창을 항상 위에 표시**를 켜면 다음에 열리는 창부터 적용됩니다. **미러링 닫기**로 선택한 창을 닫을 수 있으며, 앱을 닫으면 앱이 연 미러링 창도 종료됩니다.

Windows에서는 앱이 연 미러링 창에 기기 관리자와 같은 작업 표시줄 앱 ID를 지정합니다. 여러 창은 각각 독립적으로 움직일 수 있습니다. 단추를 하나로 합칠지는 Windows 작업 표시줄 설정을 따릅니다.

### 한글 입력

scrcpy의 UHID 모드는 PC의 키 입력을 Android 물리 키보드로 전달합니다. 한글 조합은 Android 입력기가 처리하며 Windows와 Android의 현재 입력 언어는 서로 다를 수 있습니다. [scrcpy 키보드 안내](https://github.com/Genymobile/scrcpy/blob/master/doc/keyboard.md)

1. 미러링 창에 포커스를 두고 **왼쪽 Alt+K**로 물리 키보드 설정을 엽니다.
2. 기기 입력기에 한국어와 영어가 활성화돼 있는지 확인합니다. 갤럭시는 물리 키보드의 언어 변경 단축키도 확인합니다.
3. 앱에서 연 미러링 창에 포커스를 두고 **한/영** 키를 누르면 입력 언어가 전환됩니다. 앱은 미러링을 열 때 기기의 기본 입력기를 확인해 Gboard에는 **Ctrl+Space**를, 삼성 키보드 등 그 외 입력기에는 **Shift+Space**를 보냅니다. 상세 화면에 표시된 단축키를 직접 사용할 수도 있습니다. 기기의 기본 입력기를 바꿨다면 미러링을 닫았다가 다시 여세요.
4. 클립보드 붙여넣기는 **Ctrl+V** 또는 **왼쪽 Alt+V**를 사용합니다. [scrcpy 클립보드 안내](https://github.com/Genymobile/scrcpy/blob/master/doc/control.md#copy-paste)

## ADB 리버스

기기에서 실행하는 앱이 PC의 개발 서버에 접속할 때 사용합니다. 예를 들어 기기 포트 8080을 PC 포트 3000으로 연결하면 기기의 `127.0.0.1:8080` 요청이 PC의 3000번 포트로 전달됩니다.

기기 상세 화면에서 **포트 매핑**을 보면 기기 포트에서 PC 포트로 이어지는 규칙과 적용 상태를 확인할 수 있습니다. **관리**를 눌러 TCP 포트를 추가·수정·삭제합니다. 포트 번호는 각각 1~65535 범위입니다. 저장한 규칙은 기기가 다시 연결되면 복원을 시도합니다. 복원이 실패하면 목록에서 원인을 확인하고 **저장한 매핑 복원**을 누릅니다. 다른 대상이 같은 기기 포트를 사용 중이면 기존 매핑을 유지하고 충돌을 표시합니다.

기기 등록과 포트 매핑은 따로 관리합니다. 기기 등록을 삭제해도 저장한 규칙은 유지됩니다. 자동 복원을 중지하려면 해당 기기의 **포트 매핑**에서 **관리**를 열고 저장한 규칙을 삭제하세요.

## 로컬 데이터

설정 파일은 `%LOCALAPPDATA%\ADB Device Manager\settings.json`입니다. 연결 주소, 기기 식별자, 별칭, 미러링 창 위치와 포트 매핑이 저장됩니다. 설정 파일을 읽을 수 없으면 원본을 보존하고 앱에 오류를 표시합니다.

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

## 라이선스

프로젝트 라이선스는 아직 정하지 않았습니다. 외부 도구와 라이브러리에는 각각의 라이선스가 적용됩니다.
