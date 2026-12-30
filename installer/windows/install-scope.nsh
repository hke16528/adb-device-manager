!macro LockInstaller
	System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\${APP_NAME} Setup") p .r3 ?e'
	Pop $2

	${If} $3 == 0
	${OrIf} $2 == 183
		MessageBox MB_OK|MB_ICONEXCLAMATION "다른 ${APP_NAME} 설치 또는 제거가 진행 중입니다." /SD IDOK
		SetErrorLevel 2
		Quit
	${EndIf}

	StrCpy $SetupMutex $3
!macroend

!macro ConfigureScope
	${If} $InstallForAll == 1
		SetRegView 64
		StrCpy $ScopeDescription "모든 사용자"
		!ifdef TEST_INSTALL
			StrCpy $StartMenuDirectory "${TEST_SHORTCUT_DIR} (모든 사용자)\Start Menu"
			StrCpy $DesktopDirectory "${TEST_SHORTCUT_DIR} (모든 사용자)\Desktop"
		!else
			SetShellVarContext all
			StrCpy $StartMenuDirectory "$SMPROGRAMS"
			StrCpy $DesktopDirectory "$DESKTOP"
		!endif
	${Else}
		SetRegView 32
		SetShellVarContext current
		StrCpy $ScopeDescription "현재 사용자만"
		StrCpy $StartMenuDirectory "${START_MENU_DIR}"
		StrCpy $DesktopDirectory "${DESKTOP_DIR}"
	${EndIf}
!macroend

!macro RegisterInstallation REG_ROOT REG_KEY
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "DisplayName" "${APP_NAME}"
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "DisplayVersion" "${APP_VERSION}"
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "Publisher" "${APP_PUBLISHER}"
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "DisplayIcon" '"$INSTDIR\${APP_EXE}",0'
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "InstallLocation" "$INSTDIR"
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
	WriteRegStr ${REG_ROOT} "${REG_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
	WriteRegDWORD ${REG_ROOT} "${REG_KEY}" "NoModify" 1
	WriteRegDWORD ${REG_ROOT} "${REG_KEY}" "NoRepair" 1
!macroend

Function PrepareInstallation
	!insertmacro LockInstaller
	!insertmacro ConfigureScope

	${If} $InstallForAll == 1
		ReadRegStr $RegisteredDirectory ${MACHINE_REGISTRY_ROOT} "${MACHINE_UNINSTALL_KEY}" "InstallLocation"
		ReadRegStr $InstalledVersion ${MACHINE_REGISTRY_ROOT} "${MACHINE_UNINSTALL_KEY}" "DisplayVersion"
	${Else}
		ReadRegStr $RegisteredDirectory HKCU "${UNINSTALL_KEY}" "InstallLocation"
		ReadRegStr $InstalledVersion HKCU "${UNINSTALL_KEY}" "DisplayVersion"
	${EndIf}

	${If} $RegisteredDirectory == ""
	${AndIf} $InstalledVersion == ""
		Return
	${EndIf}

	${If} $RegisteredDirectory == ""
	${OrIf} $InstalledVersion == ""
		MessageBox MB_OK|MB_ICONSTOP "선택한 범위에서 기존 설치의 버전과 경로를 확인할 수 없습니다." /SD IDOK
		SetErrorLevel 2
		Quit
	${EndIf}

	StrCpy $INSTDIR $RegisteredDirectory
	Call ConfirmExistingInstallation
FunctionEnd

Function ShowInstallScope
	!ifndef TEST_INSTALL
		${If} $ElevatedInstallation == 1
			Abort
		${EndIf}
	!endif

	${If} $SetupMutex != ""
		System::Call 'kernel32::CloseHandle(p $SetupMutex)'
		StrCpy $SetupMutex ""
	${EndIf}

	nsDialogs::Create 1018
	Pop $0

	${If} $0 == error
		SetErrorLevel 2
		Quit
	${EndIf}

	!insertmacro MUI_HEADER_TEXT "설치 범위 선택" "이 앱을 사용할 Windows 계정을 선택하세요."

	${NSD_CreateFirstRadioButton} 0 10u 100% 14u "현재 사용자만"
	Pop $0

	${If} $InstallForAll != 1
		${NSD_Check} $0
	${EndIf}

	${NSD_CreateLabel} 12u 27u 94% 19u "현재 Windows 계정에 설치합니다."
	Pop $0
	${NSD_CreateAdditionalRadioButton} 0 54u 100% 14u "모든 사용자"
	Pop $AllUsersRadio

	${If} $InstallForAll == 1
		${NSD_Check} $AllUsersRadio
	${EndIf}

	${NSD_CreateLabel} 12u 71u 94% 28u "이 PC의 모든 Windows 계정에서 사용할 수 있습니다. 관리자 권한이 필요합니다."
	Pop $0

	nsDialogs::Show
FunctionEnd

Function SelectInstallScope
	${NSD_GetState} $AllUsersRadio $InstallForAll

	${If} $InstallForAll == 1
		!ifndef TEST_INSTALL
			System::Call 'shell32::IsUserAnAdmin() i .r0'

			${If} $0 == 0
				SetOutPath "$WINDIR"
				ClearErrors
				ExecShell "runas" "$EXEPATH" "/ALLUSERS"

				${If} ${Errors}
					MessageBox MB_OK|MB_ICONINFORMATION "모든 사용자 설치를 시작하려면 관리자 권한을 승인하세요."
					Abort
				${EndIf}

				Quit
			${EndIf}
		!endif

		StrCpy $INSTDIR "${MACHINE_INSTALL_DIR}"
	${Else}
		StrCpy $INSTDIR "${INSTALL_DIR}"
	${EndIf}

	Call PrepareInstallation
FunctionEnd

Function .onInit
	${IfNot} ${RunningX64}
		MessageBox MB_OK|MB_ICONSTOP "이 설치 파일에는 64비트 Windows가 필요합니다." /SD IDOK
		SetErrorLevel 2
		Abort
	${EndIf}

	SetShellVarContext current

	!ifndef TEST_INSTALL
		${GetParameters} $0
		${GetOptions} $0 "/ALLUSERS" $1

		${IfNot} ${Errors}
			System::Call 'shell32::IsUserAnAdmin() i .r0'

			${If} $0 == 0
				SetErrorLevel 2
				Abort
			${EndIf}

			StrCpy $InstallForAll 1
			StrCpy $ElevatedInstallation 1
			StrCpy $INSTDIR "${MACHINE_INSTALL_DIR}"
			Call PrepareInstallation

			Return
		${EndIf}
	!endif

	${If} ${Silent}
		Call PrepareInstallation
	${EndIf}
FunctionEnd

Function un.onInit
	SetShellVarContext current
	Call un.InspectInstallDirectory

	${If} $DirectoryError != ""
	${OrIf} $DirectoryExists == 0
		Goto invalid
	${EndIf}

	SetRegView 64
	ReadRegStr $0 ${MACHINE_REGISTRY_ROOT} "${MACHINE_UNINSTALL_KEY}" "InstallLocation"

	${If} $INSTDIR == $0
		StrCpy $InstallForAll 1

		!ifndef TEST_INSTALL
			Call un.CheckMachineLocation

			${If} $DirectoryError != ""
				Goto invalid
			${EndIf}

			StrCpy $MachineSecurityPath "$INSTDIR\uninstall.exe"
			StrCpy $MachineSecurityMask 0x500D0156
			Call un.CheckMachineObject

			${If} ${Errors}
				Goto invalid
			${EndIf}

			System::Call 'shell32::IsUserAnAdmin() i .r0'

			${If} $0 == 0
				StrCpy $0 ""

				${If} ${Silent}
					StrCpy $0 "/S"
				${EndIf}

				SetOutPath "$WINDIR"
				ClearErrors
				ExecShell "runas" "$INSTDIR\uninstall.exe" "$0"

				${If} ${Errors}
					MessageBox MB_OK|MB_ICONINFORMATION "모든 사용자 설치를 제거하려면 관리자 권한을 승인하세요." /SD IDOK
					SetErrorLevel 1
				${EndIf}

				Quit
			${EndIf}
		!endif
	${Else}
		SetRegView 32
		ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"

		${If} $INSTDIR != $0
			Goto invalid
		${EndIf}
	${EndIf}

	!insertmacro LockInstaller
	!insertmacro ConfigureScope

	Return

invalid:
	MessageBox MB_OK|MB_ICONSTOP "${APP_NAME}의 등록된 설치 폴더에서 제거 프로그램을 실행하세요." /SD IDOK
	SetErrorLevel 2
	Abort
FunctionEnd

!macro RejectOtherScopeDirectory ROOT KEY DEFAULT_PATH
	ReadRegStr $0 ${ROOT} "${KEY}" "InstallLocation"

	${If} $0 == ""
		StrCpy $0 "${DEFAULT_PATH}"
	${EndIf}

	StrCpy $0 "$0\"
	StrLen $1 $0
	StrCpy $2 "$INSTDIR\"
	StrCpy $2 $2 $1

	${If} $2 == $0
		StrCpy $DirectoryError "다른 설치 범위의 폴더입니다. 별도의 설치 폴더를 선택하세요."
	${EndIf}
!macroend

Function CheckScopeDestination
	${If} $InstallForAll == 1
		!ifdef TEST_INSTALL
			!insertmacro RejectOtherScopeDirectory HKCU "${UNINSTALL_KEY}" "${INSTALL_DIR}"
		!else
			Call CheckMachineLocation
		!endif
	${Else}
		SetRegView 64
		!insertmacro RejectOtherScopeDirectory "${MACHINE_REGISTRY_ROOT}" "${MACHINE_UNINSTALL_KEY}" "${MACHINE_INSTALL_DIR}"
		SetRegView 32
	${EndIf}
FunctionEnd
