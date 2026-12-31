Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "nsDialogs.nsh"
!include "WordFunc.nsh"
!include "x64.nsh"

!ifdef TEST_INSTALL
	!define APP_NAME "ADB Device Manager Installer Test"
	!define INSTALL_DIR "${TEST_INSTALL_DIR}"
	!define START_MENU_DIR "${TEST_SHORTCUT_DIR}\Start Menu"
	!define DESKTOP_DIR "${TEST_SHORTCUT_DIR}\Desktop"
	!define UNINSTALL_KEY "Software\ADB Device Manager Installer Test\Uninstall"
	!define MACHINE_REGISTRY_ROOT HKCU
	!define MACHINE_UNINSTALL_KEY "Software\ADB Device Manager Installer Test\AllUsers\Uninstall"
	!define MACHINE_INSTALL_DIR "${TEST_INSTALL_DIR} (모든 사용자)"
!else
	!define APP_NAME "ADB Device Manager"
	!define INSTALL_DIR "$LOCALAPPDATA\Programs\${APP_NAME}"
	!define START_MENU_DIR "$SMPROGRAMS"
	!define DESKTOP_DIR "$DESKTOP"
	!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
	!define MACHINE_REGISTRY_ROOT HKLM
	!define MACHINE_UNINSTALL_KEY "${UNINSTALL_KEY}"
	!define MACHINE_INSTALL_DIR "$PROGRAMFILES64\${APP_NAME}"
!endif
!define APP_EXE "adb-device-manager.exe"
!define APP_PUBLISHER "DEV HKE"
!define APP_ICON "${__FILEDIR__}\..\..\assets\windows\app.ico"

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"

Name "${APP_NAME}"
OutFile "${OUTPUT_FILE}"
InstallDir "${INSTALL_DIR}"

Var RegisteredDirectory
Var InstalledVersion
Var NewerVersionInstalled
Var DirectoryError
Var DirectoryExists
Var AllUsersRadio
Var InstallForAll
!ifndef TEST_INSTALL
	Var ElevatedInstallation
!endif
Var ScopeDescription
Var SetupMutex
Var StartMenuDirectory
Var DesktopDirectory

!define MUI_CUSTOMFUNCTION_ABORT CloseNewerVersionOnAbort
Page custom ShowInstallScope SelectInstallScope
Page custom ShowNewerVersionPage CloseNewerVersionPage
!define MUI_DIRECTORYPAGE_TEXT_TOP "ADB Device Manager를 설치할 새 폴더 또는 빈 폴더를 선택하세요."
!define MUI_DIRECTORYPAGE_VERIFYONLEAVE
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipRegisteredInstallationPage
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE VerifySelectedDirectory
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey /LANG=${LANG_KOREAN} "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey /LANG=${LANG_KOREAN} "FileDescription" "${APP_NAME} 설치 및 제거"
VIAddVersionKey /LANG=${LANG_KOREAN} "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=${LANG_KOREAN} "LegalCopyright" ""
VIAddVersionKey /LANG=${LANG_KOREAN} "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=${LANG_KOREAN} "ProductVersion" "${APP_VERSION}"

!macro InspectInstallDirectory FUNCTION_NAME
Function ${FUNCTION_NAME}
	StrCpy $DirectoryError "드라이브의 최상위 폴더가 아닌 로컬 설치 경로를 선택하세요."
	StrCpy $DirectoryExists 0
	StrCpy $0 $INSTDIR 2 1

	${If} $0 != ":\"
		Return
	${EndIf}

	; NSIS GetFullPathName은 새 설치 폴더처럼 마지막 항목이 없으면 실패할 수 있다.
	System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR", i ${NSIS_MAX_STRLEN}, w .r1, p 0) i .r0'

	${If} $0 <= 3
	${OrIf} $0 >= ${NSIS_MAX_STRLEN}
		Return
	${EndIf}

	StrCpy $0 $1 1 -1

	${If} $0 == "\"
		StrCpy $1 $1 -1
	${EndIf}

	StrCpy $0 $1 3
	System::Call 'kernel32::GetDriveTypeW(w r0) i .r0'

	${If} $0 != 2
	${AndIf} $0 != 3
	${AndIf} $0 != 6
		Return
	${EndIf}

	StrCpy $INSTDIR $1
	StrCpy $DirectoryError "설치 폴더에 접근할 수 없습니다. 다른 폴더를 선택하세요."
	System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR") i .r0 ?e'
	Pop $1

	${If} $0 == -1
		${If} $1 == 2
		${OrIf} $1 == 3
			StrCpy $DirectoryError ""
		${EndIf}

		Return
	${EndIf}

	; 기존 설치 파일을 링크의 대상 경로에서 수정하거나 제거하는 일을 방지한다.
	IntOp $1 $0 & 0x410

	${If} $1 = 16
		StrCpy $DirectoryExists 1
		StrCpy $DirectoryError ""
	${EndIf}
FunctionEnd
!macroend

!insertmacro InspectInstallDirectory "InspectInstallDirectory"
!insertmacro InspectInstallDirectory "un.InspectInstallDirectory"

Function CheckInstallDirectory
	Call InspectInstallDirectory

	${If} $DirectoryError != ""
		Return
	${EndIf}

	Call CheckScopeDestination

	${If} $DirectoryError != ""
	${OrIf} $DirectoryExists == 0
		Return
	${EndIf}

	${If} $RegisteredDirectory != ""
		; 본체가 누락된 설치도 남아 있는 제거기로 설치 폴더인지 확인한다.
		System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\uninstall.exe") i .r0'
		IntOp $1 $0 & 0x410

		${If} $1 == 0
			Return
		${EndIf}
	${EndIf}

	${If} $InstallForAll == 1
		StrCpy $DirectoryError "모든 사용자 설치에는 아직 없는 새 폴더를 선택하세요."

		Return
	${EndIf}

	StrCpy $DirectoryError "설치 폴더를 확인할 수 없습니다. 새 폴더 또는 빈 폴더를 선택하세요."
	ClearErrors
	FindFirst $0 $1 "$INSTDIR\*"
	IfErrors done

next:
	${If} $1 != "."
	${AndIf} $1 != ".."
		FindClose $0

		Return
	${EndIf}

	FindNext $0 $1
	IfErrors 0 next

	FindClose $0
	StrCpy $DirectoryError ""
	ClearErrors

done:
FunctionEnd

Function SkipRegisteredInstallationPage
	${If} $RegisteredDirectory != ""
		Abort
	${EndIf}
FunctionEnd

Function VerifySelectedDirectory
	Call CheckInstallDirectory

	${If} $DirectoryError != ""
		MessageBox MB_OK|MB_ICONEXCLAMATION "$DirectoryError$\r$\n$\r$\n$INSTDIR" /SD IDOK
		Abort
	${EndIf}

FunctionEnd

Function ConfirmExistingInstallation
	${VersionCompare} "${APP_VERSION}" "$InstalledVersion" $0

	${If} $0 == 2
		${If} ${Silent}
			SetErrorLevel 2
			Abort
		${EndIf}

		StrCpy $NewerVersionInstalled 1

		Return
	${EndIf}

	${If} $0 == 0
		StrCpy $0 "같은 버전을 다시 설치하시겠습니까?"
	${Else}
		StrCpy $0 "새 버전으로 업데이트하시겠습니까?"
	${EndIf}

	MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$0$\r$\n$\r$\n현재 버전: $InstalledVersion$\r$\n설치 파일 버전: ${APP_VERSION}$\r$\n설치 범위: $ScopeDescription$\r$\n설치 경로: $INSTDIR" /SD IDNO IDYES confirmed
	SetErrorLevel 1
	Quit

confirmed:
FunctionEnd

Function ShowNewerVersionPage
	${If} $NewerVersionInstalled != 1
		Abort
	${EndIf}

	nsDialogs::Create 1018
	Pop $0

	${If} $0 == error
		SetErrorLevel 2
		Quit
	${EndIf}

	!insertmacro MUI_HEADER_TEXT "설치 안내" "설치된 버전을 확인했습니다."

	${NSD_CreateLabel} 0 5u 100% 24u "더 최신 버전이 이미 설치되어 있어 설치할 필요가 없습니다."
	Pop $0
	${NSD_CreateLabel} 0 33u 100% 35u "현재 버전: $InstalledVersion$\r$\n설치 파일 버전: ${APP_VERSION}$\r$\n설치 범위: $ScopeDescription"
	Pop $0
	${NSD_CreateLabel} 0 76u 100% 12u "설치 경로"
	Pop $0
	${NSD_CreateText} 0 90u 100% 13u "$INSTDIR"
	Pop $0
	SendMessage $0 ${EM_SETREADONLY} 1 0

	GetDlgItem $0 $HWNDPARENT 1
	SendMessage $0 ${WM_SETTEXT} 0 "STR:닫기"
	GetDlgItem $0 $HWNDPARENT 2
	ShowWindow $0 ${SW_HIDE}
	GetDlgItem $0 $HWNDPARENT 3
	ShowWindow $0 ${SW_HIDE}

	nsDialogs::Show
FunctionEnd

Function CloseNewerVersionPage
	SetErrorLevel 0
	Quit
FunctionEnd

Function CloseNewerVersionOnAbort
	${If} $NewerVersionInstalled == 1
		Call CloseNewerVersionPage
	${EndIf}
FunctionEnd

!ifndef TEST_INSTALL
	!include "${__FILEDIR__}\machine-location.nsh"
!endif
!include "${__FILEDIR__}\install-scope.nsh"

!macro CheckFileForWrite FUNCTION_NAME
Function ${FUNCTION_NAME}
	IfFileExists "$0" 0 done

	System::Call 'kernel32::CreateFileW(w r0, i 0x40000000, i 7, p 0, i 3, i 128, p 0) p .r2'

	${If} $2 == -1
		MessageBox MB_OK|MB_ICONSTOP "파일을 변경할 수 없습니다.$\r$\n$0$\r$\n앱이나 이 경로의 ADB 또는 scrcpy를 종료하고 다시 시도하세요." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

	System::Call 'kernel32::CloseHandle(p r2)'

done:
FunctionEnd
!macroend

!insertmacro CheckFileForWrite "CheckExistingFile"
!insertmacro CheckFileForWrite "un.CheckExistingFile"

Function MapComparisonFile
	StrCpy $3 0
	System::Call 'kernel32::CreateFileW(w r6, i 0x80000000, i 7, p 0, i 3, i 128, p 0) p .r5'

	${If} $5 == -1
		Return
	${EndIf}

	System::Call 'kernel32::GetFileSize(p r5, *i .r8) i .r4'

	; 32비트 설치 프로그램에서 128MiB 이하의 파일만 읽기 전용으로 매핑한다.
	${If} $8 == 0
	${AndIf} $4 > 0
	${AndIf} $4 <= 0x08000000
		System::Call 'kernel32::CreateFileMappingW(p r5, p 0, i 2, i 0, i 0, p 0) p .r7'

		${If} $7 != 0
			System::Call 'kernel32::MapViewOfFile(p r7, i 4, i 0, i 0, p r4) p .r3'
			System::Call 'kernel32::CloseHandle(p r7)'
		${EndIf}
	${EndIf}

	System::Call 'kernel32::CloseHandle(p r5)'
FunctionEnd

Function CheckReplacement
	IfFileExists "$0" 0 done

	; 같은 구성 요소는 실행 중인 번들 ADB와 충돌하지 않도록 유지한다.
	StrCpy $6 $1
	Call MapComparisonFile
	StrCpy $R0 $3
	StrCpy $R1 $4
	StrCpy $6 $0
	Call MapComparisonFile
	StrCpy $2 0

	${If} $R0 != 0
	${AndIf} $3 != 0
	${AndIf} $R1 == $4
		; 첫 차이에서 비교를 끝내고 바이트별 차이를 출력하지 않는다.
		System::Call 'ntdll::RtlCompareMemory(p r10, p r3, p r4) p .r2'
	${EndIf}

	${If} $3 != 0
		System::Call 'kernel32::UnmapViewOfFile(p r3)'
	${EndIf}

	${If} $R0 != 0
		System::Call 'kernel32::UnmapViewOfFile(p r10)'
	${EndIf}

	${If} $2 > 0
	${AndIf} $2 == $4
		Delete "$1"
	${Else}
		Call CheckExistingFile
	${EndIf}

done:
FunctionEnd

Function InstallFile
	IfFileExists "$1" 0 done

	System::Call 'kernel32::CopyFileW(w r1, w r0, i 0) i .r2'

	${If} $2 == 0
		MessageBox MB_OK|MB_ICONSTOP "설치 파일을 복사할 수 없습니다.$\r$\n$0$\r$\n앱이나 이 경로의 ADB 또는 scrcpy를 종료하고 다시 시도하세요." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

done:
FunctionEnd

!macro UseAppFile FUNCTION_NAME
	StrCpy $0 "$INSTDIR\${APP_EXE}"
	StrCpy $1 "$PLUGINSDIR\payload\${APP_EXE}"
	Call ${FUNCTION_NAME}
!macroend

Section "${APP_NAME}"
	InitPluginsDir
	ClearErrors
	SetOutPath "$PLUGINSDIR\payload"
	File "${PAYLOAD_DIR}\${APP_EXE}"
	SetOutPath "$PLUGINSDIR\payload\tools"
	!macro ToolFile FILE_NAME
		File "${PAYLOAD_DIR}\tools\${FILE_NAME}"
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile
	IfErrors failed

	DetailPrint "기존 설치 파일을 확인하는 중입니다."
	Call CheckInstallDirectory

	${If} $DirectoryError != ""
		MessageBox MB_OK|MB_ICONSTOP "$DirectoryError$\r$\n$\r$\n$INSTDIR" /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

	!insertmacro UseAppFile "CheckReplacement"
	!macro ToolFile FILE_NAME
		StrCpy $0 "$INSTDIR\tools\${FILE_NAME}"
		StrCpy $1 "$PLUGINSDIR\payload\tools\${FILE_NAME}"
		Call CheckReplacement
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile

	ClearErrors
	!ifndef TEST_INSTALL
		${If} $InstallForAll == 1
		${AndIf} $DirectoryExists == 0
			Call CreateMachineDirectory
			IfErrors failed
		${EndIf}
	!endif

	SetOutPath "$INSTDIR"
	CreateDirectory "$INSTDIR\tools"
	IfErrors failed

	DetailPrint "새 설치 파일을 복사하는 중입니다."
	!insertmacro UseAppFile "InstallFile"
	!macro ToolFile FILE_NAME
		StrCpy $0 "$INSTDIR\tools\${FILE_NAME}"
		StrCpy $1 "$PLUGINSDIR\payload\tools\${FILE_NAME}"
		Call InstallFile
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile

	ClearErrors
	WriteUninstaller "$INSTDIR\uninstall.exe"
	!ifdef TEST_INSTALL
		CreateDirectory "$StartMenuDirectory"
		CreateDirectory "$DesktopDirectory"
	!endif
	CreateShortcut "$StartMenuDirectory\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
	CreateShortcut "$DesktopDirectory\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"

	${If} $InstallForAll == 1
		!insertmacro RegisterInstallation "${MACHINE_REGISTRY_ROOT}" "${MACHINE_UNINSTALL_KEY}"
	${Else}
		!insertmacro RegisterInstallation "HKCU" "${UNINSTALL_KEY}"
	${EndIf}
	IfErrors failed done

failed:
	MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} 설치를 완료하지 못했습니다." /SD IDOK
	SetErrorLevel 2
	Abort

done:
SectionEnd

Section "Uninstall"
	StrCpy $0 "$INSTDIR\${APP_EXE}"
	Call un.CheckExistingFile
	!macro ToolFile FILE_NAME
		StrCpy $0 "$INSTDIR\tools\${FILE_NAME}"
		Call un.CheckExistingFile
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile

	SetOutPath "$TEMP"
	ClearErrors
	Delete "$INSTDIR\${APP_EXE}"
	!macro ToolFile FILE_NAME
		Delete "$INSTDIR\tools\${FILE_NAME}"
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile
	Delete "$DesktopDirectory\${APP_NAME}.lnk"
	Delete "$StartMenuDirectory\${APP_NAME}.lnk"
	IfErrors failed

	Delete "$INSTDIR\uninstall.exe"
	IfErrors failed

	!ifdef TEST_INSTALL
		RMDir "$DesktopDirectory"
		RMDir "$StartMenuDirectory"

		${If} $InstallForAll == 1
			RMDir "${TEST_SHORTCUT_DIR} (모든 사용자)"
		${Else}
			RMDir "${TEST_SHORTCUT_DIR}"
		${EndIf}
	!endif

	${If} $InstallForAll == 1
		DeleteRegKey ${MACHINE_REGISTRY_ROOT} "${MACHINE_UNINSTALL_KEY}"
	${Else}
		DeleteRegKey HKCU "${UNINSTALL_KEY}"
	${EndIf}

	RMDir "$INSTDIR\tools"
	RMDir "$INSTDIR"
	Goto done

failed:
	MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} 제거를 완료하지 못했습니다. 앱이나 이 경로의 ADB 또는 scrcpy를 종료하고 다시 시도하세요." /SD IDOK
	SetErrorLevel 2
	Abort

done:
SectionEnd
