!define MACHINE_LEAF_WRITE_MASK 0x500D0156
!define MACHINE_PARENT_WRITE_MASK 0x500D0150
!define /math SECURITY_ATTRIBUTES_SIZE ${NSIS_PTR_SIZE} * 3

Var MachineSecurityPath
Var MachineSecurityMask

!macro MachineLocationChecks PREFIX
Function ${PREFIX}IsTrustedMachineSid
	System::Call 'advapi32::IsWellKnownSid(p r0, i 26) i .r1'

	${If} $1 == 0
		System::Call 'advapi32::IsWellKnownSid(p r0, i 22) i .r1'
	${EndIf}

	${If} $1 == 0
		; Windows 구성 요소인 TrustedInstaller가 소유한 Program Files도 허용한다.
		System::Call 'advapi32::ConvertStringSidToSidW(w "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464", *p .r2) i .r1'

		${If} $1 != 0
			System::Call 'advapi32::EqualSid(p r0, p r2) i .r1'
			System::Call 'kernel32::LocalFree(p r2)'
		${EndIf}
	${EndIf}
FunctionEnd

Function ${PREFIX}CheckMachineObject
	System::Call 'kernel32::GetFileAttributesW(w "$MachineSecurityPath") i .r0'
	IntOp $1 $0 & 0x400

	${If} $1 != 0
		SetErrors

		Return
	${EndIf}

	System::Call 'advapi32::GetNamedSecurityInfoW(w "$MachineSecurityPath", i 1, i 5, *p .r0, p 0, *p .r3, p 0, *p .r4) i .r2'

	${If} $2 != 0
		SetErrors

		Return
	${EndIf}

	${If} $3 == 0
		Goto invalid
	${EndIf}

	Call ${PREFIX}IsTrustedMachineSid

	${If} $1 == 0
		Goto invalid
	${EndIf}

	System::Call '*$3(&i1, &i1, &i2, &i2 .r5, &i2)'
	StrCpy $6 0

	${While} $6 < $5
		System::Call 'advapi32::GetAce(p r3, i r6, *p .r7) i .r8'

		${If} $8 == 0
			Goto invalid
		${EndIf}

		System::Call '*$7(&i1 .r8, &i1 .r9, &i2, i .r2)'
		IntOp $9 $9 & 8

		; 상위 폴더의 상속 전용 항목은 보호된 설치 폴더로 상속되지 않는다.
		${If} $MachineSecurityMask == ${MACHINE_LEAF_WRITE_MASK}
		${OrIf} $9 == 0
			${If} $8 == 0
				IntOp $2 $2 & $MachineSecurityMask

				${If} $2 != 0
					System::Int64Op $7 + 8
					Pop $0
					Call ${PREFIX}IsTrustedMachineSid

					${If} $1 == 0
						Goto invalid
					${EndIf}
				${EndIf}
			${ElseIf} $8 != 1
				Goto invalid
			${EndIf}
		${EndIf}

		IntOp $6 $6 + 1
	${EndWhile}

	System::Call 'kernel32::LocalFree(p r4)'
	ClearErrors

	Return

invalid:
	System::Call 'kernel32::LocalFree(p r4)'
	SetErrors
FunctionEnd

Function ${PREFIX}CheckMachineLocation
	StrCpy $DirectoryError "모든 사용자 설치에는 일반 사용자가 수정할 수 없는 로컬 상위 폴더가 필요합니다."
	StrCpy $MachineSecurityPath "$INSTDIR"

	${If} $DirectoryExists == 1
		StrCpy $MachineSecurityMask ${MACHINE_LEAF_WRITE_MASK}
		Call ${PREFIX}CheckMachineObject

		${If} ${Errors}
			Return
		${EndIf}
	${EndIf}

	StrCpy $MachineSecurityMask ${MACHINE_PARENT_WRITE_MASK}

	${Do}
		${GetParent} "$MachineSecurityPath" $MachineSecurityPath
		StrLen $0 $MachineSecurityPath

		${If} $0 == 2
			StrCpy $MachineSecurityPath "$MachineSecurityPath\"
			Call ${PREFIX}CheckMachineObject

			${IfNot} ${Errors}
				StrCpy $DirectoryError ""
			${EndIf}

			Return
		${EndIf}

		${If} $0 < 2
			Return
		${EndIf}

		Call ${PREFIX}CheckMachineObject

		${If} ${Errors}
			Return
		${EndIf}
	${Loop}
FunctionEnd
!macroend

!insertmacro MachineLocationChecks ""
!insertmacro MachineLocationChecks "un."

Function CreateMachineDirectory
	; 관리자와 시스템만 변경할 수 있고 일반 사용자는 읽고 실행할 수 있다.
	System::Call 'advapi32::ConvertStringSecurityDescriptorToSecurityDescriptorW(w "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)", i 1, *p .r0, p 0) i .r2'

	${If} $2 == 0
		SetErrors

		Return
	${EndIf}

	System::Call '*(i ${SECURITY_ATTRIBUTES_SIZE}, p r0, i 0) p .r1'
	System::Call 'kernel32::CreateDirectoryW(w "$INSTDIR", p r1) i .r2'
	System::Free $1
	System::Call 'kernel32::LocalFree(p r0)'

	${If} $2 == 0
		SetErrors
	${EndIf}
FunctionEnd
