param(
	[switch] $TestInstall
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Get-VerifiedArchive {
	param(
		[string] $Path,
		[string] $Url,
		[string] $Sha256,
		[string] $DownloadDirectory
	)

	if ((Test-Path -LiteralPath $Path -PathType Leaf) -and (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $Sha256) {
		return
	}

	$downloadPath = Join-Path $DownloadDirectory ([IO.Path]::GetFileName($Path))
	Write-Host "공식 배포 파일 다운로드 중 $Url"
	Invoke-WebRequest -Uri $Url -OutFile $downloadPath -UseBasicParsing

	if ((Get-FileHash -LiteralPath $downloadPath -Algorithm SHA256).Hash -ne $Sha256) {
		throw "공식 배포 파일의 SHA-256이 일치하지 않습니다. $Url"
	}

	Move-Item -LiteralPath $downloadPath -Destination $Path -Force
}

function Find-MakeNsis {
	$command = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1

	if ($null -ne $command) {
		return $command.Source
	}

	foreach ($programFiles in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
		if (!$programFiles) {
			continue
		}

		$compilerPath = Join-Path $programFiles 'NSIS\makensis.exe'

		if (Test-Path -LiteralPath $compilerPath -PathType Leaf) {
			return $compilerPath
		}
	}

	return $null
}

$projectPath = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$manifestPath = Join-Path $projectPath 'Cargo.toml'
$targetTriple = 'x86_64-pc-windows-msvc'
$targetPath = Join-Path $projectPath 'target'
$cachePath = Join-Path $targetPath 'installer-cache'
$stagePath = Join-Path $targetPath ("installer-stage-" + [guid]::NewGuid().ToString('N'))

$originalModulePath = $env:PSModulePath
$windowsPowerShellModules = Join-Path $PSHOME 'Modules'
Push-Location -LiteralPath $projectPath

try {
	# pnpm을 실행한 셸에서 넘긴 모듈보다 현재 PowerShell용 기본 모듈을 먼저 찾는다.
	$env:PSModulePath = "$windowsPowerShellModules;$originalModulePath"
	$consoleEncoding = [Console]::OutputEncoding

	try {
		[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
		$metadataJson = & cargo metadata --no-deps --format-version 1 --locked
		$metadataExitCode = $LASTEXITCODE
	} finally {
		[Console]::OutputEncoding = $consoleEncoding
	}

	if ($metadataExitCode -ne 0) {
		throw "Cargo 프로젝트 정보를 읽지 못했습니다. 종료 코드 $metadataExitCode"
	}

	$metadata = $metadataJson | ConvertFrom-Json
	$appPackage = $metadata.packages | Where-Object { $_.manifest_path -eq $manifestPath }
	$version = $appPackage.version
	$appExecutable = Join-Path $metadata.target_directory ("$targetTriple\release\adb-device-manager.exe")

	$targetFlagVariable = 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS'
	$flagVariables = @('CARGO_ENCODED_RUSTFLAGS', 'RUSTFLAGS', $targetFlagVariable, 'CARGO_BUILD_RUSTFLAGS')
	$flagVariable = $flagVariables | Where-Object { $null -ne [Environment]::GetEnvironmentVariable($_) } | Select-Object -First 1

	if (!$flagVariable) {
		$flagVariable = $targetFlagVariable
	}

	$originalFlags = [Environment]::GetEnvironmentVariable($flagVariable)
	$flagSeparator = if ($flagVariable -eq 'CARGO_ENCODED_RUSTFLAGS') { [char]0x1F } else { ' ' }
	$staticCrtFlag = '-Ctarget-feature=+crt-static'
	$releaseFlags = if ($originalFlags) { "$originalFlags$flagSeparator$staticCrtFlag" } else { $staticCrtFlag }

	try {
		# 별도의 Visual C++ 재배포 패키지를 요구하지 않도록 런타임을 실행 파일에 연결한다.
		[Environment]::SetEnvironmentVariable($flagVariable, $releaseFlags)
		& cargo build --release --locked --target $targetTriple
		$buildExitCode = $LASTEXITCODE
	} finally {
		[Environment]::SetEnvironmentVariable($flagVariable, $originalFlags)
	}

	if ($buildExitCode -ne 0) {
		throw "Windows x64 릴리스 빌드에 실패했습니다. 종료 코드 $buildExitCode"
	}

	if (!(Test-Path -LiteralPath $appExecutable -PathType Leaf)) {
		throw "Windows x64 릴리스 실행 파일을 찾을 수 없습니다. $appExecutable"
	}

	$payloadPath = Join-Path $stagePath 'payload'
	$toolsPath = Join-Path $payloadPath 'tools'
	$downloadPath = Join-Path $stagePath 'downloads'
	New-Item -ItemType Directory -Force -Path $cachePath, $toolsPath, $downloadPath | Out-Null
	Copy-Item -LiteralPath $appExecutable -Destination $payloadPath

	$scrcpyVersion = '4.1'
	$scrcpyFileName = "scrcpy-win64-v$scrcpyVersion.zip"
	$scrcpyArchive = Join-Path $cachePath $scrcpyFileName
	$scrcpyUrl = "https://github.com/Genymobile/scrcpy/releases/download/v$scrcpyVersion/$scrcpyFileName"
	$scrcpySha256 = '5b12172b3264b2889f4583ee64752ce832e29bc8b1089dca81093459697165db'
	Get-VerifiedArchive -Path $scrcpyArchive -Url $scrcpyUrl -Sha256 $scrcpySha256 -DownloadDirectory $downloadPath

	$scrcpyExpandedPath = Join-Path $stagePath 'scrcpy'
	Expand-Archive -LiteralPath $scrcpyArchive -DestinationPath $scrcpyExpandedPath
	$scrcpyFilesPath = Join-Path $scrcpyExpandedPath "scrcpy-win64-v$scrcpyVersion"
	$toolFiles = Get-ChildItem -LiteralPath $scrcpyFilesPath -File | Where-Object { $_.Extension -notin @('.bat', '.vbs') }
	$requiredToolFiles = @('adb.exe', 'AdbWinApi.dll', 'AdbWinUsbApi.dll', 'scrcpy.exe', 'scrcpy-server', 'LICENSE.txt')

	foreach ($requiredFile in $requiredToolFiles) {
		if ($requiredFile -notin $toolFiles.Name) {
			throw "공식 scrcpy 배포 파일에 필요한 구성 요소가 없습니다. $requiredFile"
		}
	}

	$toolList = Join-Path $stagePath 'tool-files.nsh'
	$toolEntries = foreach ($toolFile in $toolFiles) {
		if ($toolFile.Name -notmatch '^[a-zA-Z0-9._-]+$') {
			throw "설치 스크립트에서 지원하지 않는 배포 파일 이름입니다. $($toolFile.Name)"
		}

		Copy-Item -LiteralPath $toolFile.FullName -Destination $toolsPath
		'!insertmacro ToolFile "{0}"' -f $toolFile.Name
	}

	Set-Content -LiteralPath $toolList -Value $toolEntries -Encoding UTF8
	$compilerPath = Find-MakeNsis

	if (!$compilerPath) {
		$nsisVersion = '3.13'
		$nsisArchive = Join-Path $cachePath "nsis-$nsisVersion.zip"
		$nsisUrl = "https://github.com/tauri-apps/binary-releases/releases/download/nsis-$nsisVersion/nsis-$nsisVersion.zip"
		$nsisSha256 = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
		Get-VerifiedArchive -Path $nsisArchive -Url $nsisUrl -Sha256 $nsisSha256 -DownloadDirectory $downloadPath

		$nsisExpandedPath = Join-Path $stagePath 'nsis'
		Expand-Archive -LiteralPath $nsisArchive -DestinationPath $nsisExpandedPath
		$compilerPath = Join-Path $nsisExpandedPath "nsis-$nsisVersion\Bin\makensis.exe"

		if (!(Test-Path -LiteralPath $compilerPath -PathType Leaf)) {
			throw "공식 NSIS 배포 파일에 makensis.exe가 없습니다. $compilerPath"
		}
	}

	$outputName = "ADB-Device-Manager-$version-windows-x64-setup.exe"
	$outputDirectory = Join-Path $projectPath 'dist'
	$installerArguments = @()

	if ($TestInstall) {
		$outputName = "ADB-Device-Manager-$version-windows-x64-setup-test.exe"
		$outputDirectory = $targetPath
		$testInstallPath = Join-Path $targetPath '설치 확인 ADB Device Manager'
	$testShortcutPath = Join-Path $targetPath '설치 확인 ADB Device Manager 바로가기'
	$installerArguments += @(
		'/DTEST_INSTALL'
		"/DTEST_INSTALL_DIR=$testInstallPath"
		"/DTEST_SHORTCUT_DIR=$testShortcutPath"
	)
	}

	$installerPath = Join-Path $stagePath $outputName
	$installerScript = Join-Path $PSScriptRoot 'setup.nsi'
	$installerArguments += @(
		"/DAPP_VERSION=$version"
		"/DPAYLOAD_DIR=$payloadPath"
		"/DTOOL_LIST=$toolList"
		"/DOUTPUT_FILE=$installerPath"
		$installerScript
	)

	& $compilerPath @installerArguments

	if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $installerPath -PathType Leaf)) {
		throw "NSIS 설치 파일을 생성하지 못했습니다. 종료 코드 $LASTEXITCODE"
	}

	New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
	$outputPath = Join-Path $outputDirectory $outputName
	[IO.File]::Copy($installerPath, $outputPath, $true)
	Write-Host "Windows 설치 파일 생성 완료 $outputPath"
} finally {
	$env:PSModulePath = $originalModulePath
	Pop-Location

	if (Test-Path -LiteralPath $stagePath -PathType Container) {
		$resolvedTargetPath = (Resolve-Path -LiteralPath $targetPath).ProviderPath
		$resolvedStagePath = (Resolve-Path -LiteralPath $stagePath).ProviderPath

		if ([IO.Path]::GetDirectoryName($resolvedStagePath) -ne $resolvedTargetPath) {
			throw "임시 설치 파일의 위치를 확인할 수 없습니다. $resolvedStagePath"
		}

		Remove-Item -LiteralPath $resolvedStagePath -Recurse -Force
	}
}
