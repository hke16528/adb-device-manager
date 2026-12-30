Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!ifdef TEST_INSTALL
	!define APP_NAME "ADB Device Manager Installer Test"
	!define INSTALL_DIR "${TEST_INSTALL_DIR}"
	!define START_MENU_DIR "${TEST_SHORTCUT_DIR}\Start Menu"
	!define DESKTOP_DIR "${TEST_SHORTCUT_DIR}\Desktop"
!else
	!define APP_NAME "ADB Device Manager"
	!define INSTALL_DIR "$LOCALAPPDATA\Programs\${APP_NAME}"
	!define START_MENU_DIR "$SMPROGRAMS"
	!define DESKTOP_DIR "$DESKTOP"
	!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_NAME}"
!endif
!define APP_EXE "adb-device-manager.exe"

Name "${APP_NAME}"
OutFile "${OUTPUT_FILE}"
InstallDir "${INSTALL_DIR}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"

!macro LockInstaller
	System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\${APP_NAME} Setup") p .r3 ?e'
	Pop $2

	${If} $3 == 0
	${OrIf} $2 == 183
		MessageBox MB_OK|MB_ICONEXCLAMATION "다른 ${APP_NAME} 설치 또는 제거가 진행 중입니다." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}
!macroend

Function .onInit
	${IfNot} ${RunningX64}
		MessageBox MB_OK|MB_ICONSTOP "이 설치 파일에는 64비트 Windows가 필요합니다." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

	SetShellVarContext current
	StrCpy $INSTDIR "${INSTALL_DIR}"
	!insertmacro LockInstaller
FunctionEnd

Function un.onInit
	SetShellVarContext current

	${If} $INSTDIR != "${INSTALL_DIR}"
		MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} 설치 폴더에서 제거 프로그램을 실행하세요." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

	!insertmacro LockInstaller
FunctionEnd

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

Function CheckReplacement
	IfFileExists "$0" 0 done

	; 같은 구성 요소를 그대로 두어 실행 중인 번들 ADB와 충돌하지 않도록 한다.
	nsExec::Exec '"$SYSDIR\fc.exe" /B "$1" "$0"'
	Pop $2

	${If} $2 == 0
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

	!insertmacro UseAppFile "CheckReplacement"
	!macro ToolFile FILE_NAME
		StrCpy $0 "$INSTDIR\tools\${FILE_NAME}"
		StrCpy $1 "$PLUGINSDIR\payload\tools\${FILE_NAME}"
		Call CheckReplacement
	!macroend
	!include "${TOOL_LIST}"
	!macroundef ToolFile

	ClearErrors
	SetOutPath "$INSTDIR"
	CreateDirectory "$INSTDIR\tools"
	IfErrors failed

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
		CreateDirectory "${START_MENU_DIR}"
		CreateDirectory "${DESKTOP_DIR}"
	!endif
	CreateShortcut "${START_MENU_DIR}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
	CreateShortcut "${DESKTOP_DIR}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"

	!ifndef TEST_INSTALL
		WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
		WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
		WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
		WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
		WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
		WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
		WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
		WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
	!endif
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
	Delete "${DESKTOP_DIR}\${APP_NAME}.lnk"
	Delete "${START_MENU_DIR}\${APP_NAME}.lnk"
	IfErrors failed

	Delete "$INSTDIR\uninstall.exe"
	IfErrors failed

	!ifdef TEST_INSTALL
		RMDir "${DESKTOP_DIR}"
		RMDir "${START_MENU_DIR}"
		RMDir "${TEST_SHORTCUT_DIR}"
	!else
		DeleteRegKey HKCU "${UNINSTALL_KEY}"
	!endif

	RMDir "$INSTDIR\tools"
	RMDir "$INSTDIR"
	Goto done

failed:
	MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} 제거를 완료하지 못했습니다. 앱이나 이 경로의 ADB 또는 scrcpy를 종료하고 다시 시도하세요." /SD IDOK
	SetErrorLevel 2
	Abort

done:
SectionEnd
