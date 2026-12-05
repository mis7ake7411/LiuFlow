$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$sourceScript = Join-Path $projectRoot 'scripts/package-windows.ps1'
$toolRoot = Join-Path $projectRoot '.tools'
$cargoHome = Join-Path $toolRoot 'cargo'
$rustupHome = Join-Path $toolRoot 'rustup'
if (-not [IO.File]::Exists((Join-Path $cargoHome 'bin/cargo.exe')) -or
    -not (Test-Path -LiteralPath (Join-Path $rustupHome 'toolchains') -PathType Container)) {
    throw 'Project-local Rust toolchain is required. Run .\scripts\setup-rust.ps1 first.'
}
function Get-PackageSnapshot {
    param([Parameter(Mandatory = $true)][string]$Path)
    $records = @(
        Get-ChildItem -LiteralPath $Path -Force -Recurse | ForEach-Object {
            $relative = $_.FullName.Substring($Path.Length + 1).Replace('\', '/')
            if ($_.PSIsContainer) { "D|$relative" }
            else { "F|$relative|$([Convert]::ToBase64String([IO.File]::ReadAllBytes($_.FullName)))" }
        }
    )
    return ($records | Sort-Object) -join [Environment]::NewLine
}
$powerShellExecutable = (Get-Process -Id $PID -ErrorAction Stop).Path
if (-not [IO.File]::Exists($powerShellExecutable)) {
    throw 'Could not resolve the current PowerShell executable for the packaging fixture.'
}
function Invoke-FixturePackager {
    param(
        [switch]$OmitDictionary,
        [switch]$OmitPinyin,
        [string]$DictionarySourcePath,
        [string]$PinyinSourcePath,
        [switch]$EmptyDictionaryPath,
        [switch]$EmptyPinyinPath
    )

    $previousErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $fixtureScript)
        if (-not $OmitDictionary) {
            if ($EmptyDictionaryPath) { $dictionarySource = '' }
            elseif ($PSBoundParameters.ContainsKey('DictionarySourcePath')) { $dictionarySource = $DictionarySourcePath }
            else { $dictionarySource = $dictionaryPath }
            $arguments += @('-DictionaryPath', $dictionarySource)
        }
        if (-not $OmitPinyin) {
            $hasPinyinSource = $EmptyPinyinPath -or $PSBoundParameters.ContainsKey('PinyinSourcePath') -or
                (Test-Path -LiteralPath $pinyinPath -PathType Leaf)
            if ($hasPinyinSource) {
                if ($EmptyPinyinPath) { $pinyinSource = '' }
                elseif ($PSBoundParameters.ContainsKey('PinyinSourcePath')) { $pinyinSource = $PinyinSourcePath }
                else { $pinyinSource = $pinyinPath }
                $arguments += @('-PinyinPath', $pinyinSource)
            }
        }
        $output = @(& $powerShellExecutable @arguments 2>&1)
        $exitCode = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousErrorActionPreference
    }
    return [pscustomobject]@{ ExitCode = $exitCode; Output = ($output | Out-String -Width 4096) }
}
$tempParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
$testRoot = Join-Path $tempParent ('liuflow-package-replacement-' + [guid]::NewGuid().ToString('N'))
$fixtureRoot = Join-Path $testRoot 'fixture'
$fixtureScript = Join-Path $fixtureRoot 'scripts/package-windows.ps1'
$dictionaryPath = Join-Path $testRoot 'new-dictionary.json'
$pinyinPath = Join-Path $testRoot 'new-pinyi.txt'
$portablePath = Join-Path $fixtureRoot 'target/release/portable'
$runningProcess = $null
try {
    New-Item -ItemType Directory -Path $testRoot -ErrorAction Stop | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $fixtureRoot 'scripts') -ErrorAction Stop | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $fixtureRoot 'licenses') -ErrorAction Stop | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $fixtureRoot 'src') -ErrorAction Stop | Out-Null
    Copy-Item -LiteralPath $sourceScript -Destination $fixtureScript -ErrorAction Stop
    Copy-Item -LiteralPath (Join-Path $projectRoot 'licenses/THIRD_PARTY_NOTICES.md') -Destination (Join-Path $fixtureRoot 'licenses/THIRD_PARTY_NOTICES.md') -ErrorAction Stop
    Copy-Item -LiteralPath (Join-Path $projectRoot 'licenses/Apache-2.0.txt') -Destination (Join-Path $fixtureRoot 'licenses/Apache-2.0.txt') -ErrorAction Stop
    $targetSetupLine = '$env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot ' + [char]39 + '../target' + [char]39
    $rustSetupLines = @(
        '$ErrorActionPreference = ''Stop'''
        '$env:CARGO_HOME = ''' + $cargoHome.Replace("'", "''") + ''''
        '$env:RUSTUP_HOME = ''' + $rustupHome.Replace("'", "''") + ''''
        '$env:PATH = (Join-Path $env:CARGO_HOME ''bin'') + '';'' + $env:PATH'
        $targetSetupLine
    )
    Set-Content -LiteralPath (Join-Path $fixtureRoot 'scripts/use-rust.ps1') -Value ($rustSetupLines -join [Environment]::NewLine) -Encoding ASCII
    $manifest = '[package]' + [Environment]::NewLine +
        'name = "liuflow"' + [Environment]::NewLine +
        'version = "0.1.0"' + [Environment]::NewLine +
        'edition = "2021"' + [Environment]::NewLine
    Set-Content -LiteralPath (Join-Path $fixtureRoot 'Cargo.toml') -Value $manifest -Encoding ASCII
    $lockfile = '# This file is automatically @generated by Cargo.' + [Environment]::NewLine +
        '# It is not intended for manual editing.' + [Environment]::NewLine +
        'version = 3' + [Environment]::NewLine + [Environment]::NewLine +
        '[[package]]' + [Environment]::NewLine + 'name = "liuflow"' + [Environment]::NewLine + 'version = "0.1.0"'
    Set-Content -LiteralPath (Join-Path $fixtureRoot 'Cargo.lock') -Value $lockfile -Encoding ASCII
    $fixtureMain = 'fn main() { let mut line = String::new(); let _ = std::io::stdin().read_line(&mut line); }'; Set-Content -LiteralPath (Join-Path $fixtureRoot 'src/main.rs') -Value $fixtureMain -Encoding ASCII
    [IO.File]::WriteAllText($dictionaryPath, '{"fixture":"old"}', [Text.Encoding]::UTF8)
    $initialResult = Invoke-FixturePackager
    if ($initialResult.ExitCode -ne 0) {
        throw ("Initial fixture package failed with exit code $($initialResult.ExitCode)." + [Environment]::NewLine + $initialResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"fixture":"old"}') {
        throw 'Initial fixture package did not contain the old dictionary.'
    }
    if ([IO.File]::Exists((Join-Path $portablePath 'liuflow.json'))) {
        throw 'A fresh fixture package generated liuflow.json without an existing settings file.'
    }

    [IO.File]::WriteAllText($dictionaryPath, '{"fixture":"new"}', [Text.Encoding]::UTF8)
    $releasePath = Join-Path $fixtureRoot 'target/release'
    $mutexHashProvider = [Security.Cryptography.SHA256]::Create()
    try {
        $mutexPath = [IO.Path]::GetFullPath($releasePath).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)).ToUpperInvariant()
        $mutexHash = [BitConverter]::ToString($mutexHashProvider.ComputeHash([Text.Encoding]::UTF8.GetBytes($mutexPath))).Replace('-', '')
    }
    finally {
        $mutexHashProvider.Dispose()
    }
    $testMutex = [Threading.Mutex]::new($false, "Local\LiuFlowPackage-$mutexHash")
    if (-not $testMutex.WaitOne(0)) { throw 'Could not acquire the fixture publication mutex for its contention check.' }
    try {
        $beforeMutexAttempt = Get-PackageSnapshot -Path $portablePath
        $mutexResult = Invoke-FixturePackager
    }
    finally {
        $testMutex.ReleaseMutex()
        $testMutex.Dispose()
    }
    if ($mutexResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeMutexAttempt) {
        throw ("Concurrent packaging was not refused without changing the installed package." + [Environment]::NewLine + $mutexResult.Output)
    }
    if ($mutexResult.Output -notmatch 'Another Windows package operation is already in progress') {
        throw ("Mutex contention did not produce the expected refusal." + [Environment]::NewLine + $mutexResult.Output)
    }

    $beforeShareLockAttempt = Get-PackageSnapshot -Path $portablePath
    $shareLock = [IO.File]::Open((Join-Path $portablePath 'liuflow.exe'), [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try { $shareLockResult = Invoke-FixturePackager }
    finally { $shareLock.Dispose() }
    if ($shareLockResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeShareLockAttempt) {
        throw ("A no-share-delete handle changed the old package." + [Environment]::NewLine + $shareLockResult.Output)
    }

    $fixtureExecutable = Join-Path $portablePath 'liuflow.exe'
    $originalExecutableAttributes = [IO.File]::GetAttributes($fixtureExecutable)
    try {
        [IO.File]::SetAttributes($fixtureExecutable, ($originalExecutableAttributes -bor [IO.FileAttributes]::ReadOnly))
        $beforeReadOnlyAttempt = Get-PackageSnapshot -Path $portablePath
        $readOnlyResult = Invoke-FixturePackager
        if ($readOnlyResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeReadOnlyAttempt) {
            throw ("A read-only executable replacement changed the old package." + [Environment]::NewLine + $readOnlyResult.Output)
        }
        if (([IO.File]::GetAttributes($fixtureExecutable) -band [IO.FileAttributes]::ReadOnly) -eq 0) {
            throw 'The packaging attempt changed the old executable read-only attribute.'
        }
    }
    finally {
        [IO.File]::SetAttributes($fixtureExecutable, $originalExecutableAttributes)
    }
    $beforeLockedAttempt = Get-PackageSnapshot -Path $portablePath
    $processStartInfo = New-Object System.Diagnostics.ProcessStartInfo
    $processStartInfo.FileName = Join-Path $portablePath 'liuflow.exe'
    $processStartInfo.UseShellExecute = $false
    $processStartInfo.CreateNoWindow = $true
    $processStartInfo.RedirectStandardInput = $true
    $runningProcess = [Diagnostics.Process]::Start($processStartInfo)
    if ($null -eq $runningProcess -or $runningProcess.HasExited) {
        throw 'The old fixture executable did not remain running while waiting for stdin.'
    }
    $lockedResult = Invoke-FixturePackager
    if ($lockedResult.ExitCode -eq 0) {
        throw ("Packaging unexpectedly succeeded while the old fixture executable was running." + [Environment]::NewLine + $lockedResult.Output)
    }
    if ($lockedResult.Output -notmatch 'liuflow.exe is running or is not writable') {
        throw ("The live-executable refusal did not reach the write gate." + [Environment]::NewLine + $lockedResult.Output)
    }
    if (-not (Test-Path -LiteralPath $portablePath -PathType Container) -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeLockedAttempt) {
        throw ("A running-executable replacement changed or removed content from the old package." + [Environment]::NewLine + $lockedResult.Output)
    }
    if (@(Get-ChildItem -LiteralPath (Join-Path $fixtureRoot 'target/release') -Directory -Filter 'portable.backup-*').Count -ne 0) {
        throw 'A live-executable refusal left an unnecessary backup directory.'
    }
    $runningProcess.StandardInput.WriteLine('exit')
    $runningProcess.StandardInput.Close()
    if (-not $runningProcess.WaitForExit(10000)) {
        throw 'The old fixture executable did not exit after receiving its completion input.'
    }
    $runningProcess.Dispose()
    $runningProcess = $null

    [IO.File]::WriteAllText($pinyinPath, "VERSION_0.01`na b z 6 3`nㄅ ㄆ ㄗ ˊ ˇ`na 甲 乙 丙 丁 戊 己 庚`n", [Text.Encoding]::UTF8)
    $pinyinOnlyResult = Invoke-FixturePackager
    if ($pinyinOnlyResult.ExitCode -ne 0) {
        throw ("A replacement with explicitly requested pinyi.txt failed." + [Environment]::NewLine + $pinyinOnlyResult.Output)
    }
    if ([IO.File]::Exists((Join-Path $portablePath 'liuflow.json')) -or
        [IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne [IO.File]::ReadAllText($pinyinPath)) {
        throw 'The pinyin-only replacement generated settings or omitted the explicitly requested pinyi.txt.'
    }
    $pinyinFallbackResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($pinyinFallbackResult.ExitCode -ne 0) {
        throw ("A replacement without explicit paths failed to preserve the old dictionary and pinyi.txt." + [Environment]::NewLine + $pinyinFallbackResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"fixture":"new"}' -or
        [IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne [IO.File]::ReadAllText($pinyinPath)) {
        throw 'A replacement without explicit paths did not preserve the old dictionary and pinyi.txt.'
    }

    $settingsPath = Join-Path $portablePath 'liuflow.json'
    $settingsBytes = [byte[]]@(0xEF, 0xBB, 0xBF, 0xFF, 0x00, 0xC3)
    [IO.File]::WriteAllBytes($settingsPath, $settingsBytes)
    $beforeSettingsLockAttempt = Get-PackageSnapshot -Path $portablePath
    $settingsLock = [IO.File]::Open($settingsPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
    try { $settingsLockResult = Invoke-FixturePackager }
    finally { $settingsLock.Dispose() }
    if ($settingsLockResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeSettingsLockAttempt) {
        throw ("A settings-file read lock changed or replaced the old package." + [Environment]::NewLine + $settingsLockResult.Output)
    }
    if (@(Get-ChildItem -LiteralPath (Join-Path $fixtureRoot 'target/release') -Directory -Filter 'portable.backup-*').Count -ne 0) {
        throw 'A locked settings-file refusal left an unnecessary backup directory.'
    }

    $cleanResult = Invoke-FixturePackager
    if ($cleanResult.ExitCode -ne 0) {
        throw ("Clean replacement failed with exit code $($cleanResult.ExitCode)." + [Environment]::NewLine + $cleanResult.Output)
    }
    foreach ($requiredPath in @(
        (Join-Path $portablePath 'liuflow.exe'),
        (Join-Path $portablePath 'liu.json'),
        (Join-Path $portablePath 'pinyi.txt'),
        (Join-Path $portablePath 'liuflow.json'),
        (Join-Path $portablePath 'licenses/THIRD_PARTY_NOTICES.md'),
        (Join-Path $portablePath 'licenses/Apache-2.0.txt')
    )) {
        if (-not [IO.File]::Exists($requiredPath)) { throw "Clean replacement omitted required package file: $requiredPath" }
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"fixture":"new"}') {
        throw 'Clean replacement did not publish the requested dictionary.'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $portablePath 'liuflow.json'))) -cne [Convert]::ToBase64String($settingsBytes)) {
        throw 'Clean replacement did not preserve the existing liuflow.json bytes exactly.'
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne [IO.File]::ReadAllText($pinyinPath)) {
        throw 'Clean replacement did not publish the explicitly requested pinyi.txt.'
    }
    $settingsPinyinFallbackResult = Invoke-FixturePackager -OmitPinyin
    if ($settingsPinyinFallbackResult.ExitCode -ne 0) {
        throw ("A settings package failed to preserve old pinyi.txt when -PinyinPath was omitted." + [Environment]::NewLine + $settingsPinyinFallbackResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne [IO.File]::ReadAllText($pinyinPath) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $portablePath 'liuflow.json'))) -cne [Convert]::ToBase64String($settingsBytes)) {
        throw 'Omitting -PinyinPath did not preserve the old pinyi.txt and liuflow.json.'
    }
    if (@(Get-ChildItem -LiteralPath (Join-Path $fixtureRoot 'target/release') -Directory -Filter 'portable.backup-*').Count -ne 0) {
        throw 'Clean replacement left an unnecessary backup directory.'
    }

    [IO.File]::WriteAllText($dictionaryPath, '{"fixture":"newer"}', [Text.Encoding]::UTF8)
    [IO.File]::WriteAllBytes($settingsPath, [byte[]]@())
    $emptySettingsResult = Invoke-FixturePackager
    if ($emptySettingsResult.ExitCode -ne 0) {
        throw ("Replacement with an empty existing settings file failed." + [Environment]::NewLine + $emptySettingsResult.Output)
    }
    if (-not [IO.File]::Exists((Join-Path $portablePath 'liuflow.json')) -or
        ([IO.File]::ReadAllBytes((Join-Path $portablePath 'liuflow.json')).Length -ne 0)) {
        throw 'Replacement did not preserve the existing empty liuflow.json file.'
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"fixture":"newer"}') {
        throw 'Replacement with an empty settings file did not publish the requested dictionary.'
    }
    # An older default artifact must never replace the binary from this build.
    $alternateTarget = Join-Path $fixtureRoot 'other cargo target'
    $alternateSetup = '$env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot ''../other cargo target'''
    Add-Content -LiteralPath (Join-Path $fixtureRoot 'scripts/use-rust.ps1') -Value $alternateSetup -Encoding ASCII
    $staleBinary = Join-Path $fixtureRoot 'target/release/liuflow.exe'
    [IO.File]::WriteAllText($staleBinary, 'stale default artifact')
    $alternateResult = Invoke-FixturePackager
    if ($alternateResult.ExitCode -ne 0) {
        throw ("Packaging from a different Cargo target directory failed." + [Environment]::NewLine + $alternateResult.Output)
    }
    $cargoBinary = Join-Path $alternateTarget 'release/liuflow.exe'
    $packedBinary = Join-Path $portablePath 'liuflow.exe'
    $expectedBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($cargoBinary))
    $actualBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($packedBinary))
    if ($expectedBytes -cne $actualBytes) {
        throw 'The published executable differs from the current Cargo artifact.'
    }

    [IO.File]::WriteAllText((Join-Path $portablePath 'custom.json'), '{"preserve":true}', [Text.Encoding]::UTF8)
    $beforeCustomRefusal = Get-PackageSnapshot -Path $portablePath
    $customResult = Invoke-FixturePackager
    if ($customResult.ExitCode -eq 0) {
        throw ("Packaging unexpectedly replaced a package containing a custom file." + [Environment]::NewLine + $customResult.Output)
    }
    if ((Get-PackageSnapshot -Path $portablePath) -cne $beforeCustomRefusal) {
        throw ("A custom-file refusal changed the existing package." + [Environment]::NewLine + $customResult.Output)
    }
    Remove-Item -LiteralPath (Join-Path $portablePath 'custom.json') -Force -ErrorAction Stop
    Remove-Item -LiteralPath $settingsPath -Force -ErrorAction Stop
    New-Item -ItemType Directory -Path $settingsPath -ErrorAction Stop | Out-Null
    $beforeSettingsDirectoryRefusal = Get-PackageSnapshot -Path $portablePath
    $settingsDirectoryResult = Invoke-FixturePackager
    if ($settingsDirectoryResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeSettingsDirectoryRefusal) {
        throw ("A directory at the liuflow.json path changed or replaced the old package." + [Environment]::NewLine + $settingsDirectoryResult.Output)
    }
    if (@(Get-ChildItem -LiteralPath (Join-Path $fixtureRoot 'target/release') -Directory -Filter 'portable.backup-*').Count -ne 0) {
        throw 'A settings-directory refusal left an unnecessary backup directory.'
    }

    $portableFullPath = [IO.Path]::GetFullPath($portablePath)
    if ([IO.Path]::GetDirectoryName($portableFullPath) -ne [IO.Path]::GetFullPath($releasePath)) {
        throw "Refusing to reset an unsafe package fixture path: $portableFullPath"
    }
    Remove-Item -LiteralPath $portableFullPath -Recurse -Force -ErrorAction Stop
    $noDictionaryResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($noDictionaryResult.ExitCode -ne 0) {
        throw ("First packaging without explicit dictionaries failed." + [Environment]::NewLine + $noDictionaryResult.Output)
    }
    foreach ($requiredPath in @(
        (Join-Path $portablePath 'liuflow.exe'),
        (Join-Path $portablePath 'licenses/THIRD_PARTY_NOTICES.md'),
        (Join-Path $portablePath 'licenses/Apache-2.0.txt')
    )) {
        if (-not [IO.File]::Exists($requiredPath)) { throw "No-dictionary package omitted required file: $requiredPath" }
    }
    if ([IO.File]::Exists((Join-Path $portablePath 'liu.json')) -or [IO.File]::Exists((Join-Path $portablePath 'pinyi.txt'))) {
        throw 'First packaging without explicit dictionaries generated a dictionary or pinyi.txt.'
    }

    $noDictionaryRepackResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($noDictionaryRepackResult.ExitCode -ne 0) {
        throw ("Repackaging a package without dictionaries failed." + [Environment]::NewLine + $noDictionaryRepackResult.Output)
    }
    if ([IO.File]::Exists((Join-Path $portablePath 'liu.json')) -or [IO.File]::Exists((Join-Path $portablePath 'pinyi.txt')) -or
        -not [IO.File]::Exists((Join-Path $portablePath 'licenses/THIRD_PARTY_NOTICES.md')) -or
        -not [IO.File]::Exists((Join-Path $portablePath 'licenses/Apache-2.0.txt'))) {
        throw 'No-dictionary repack did not keep both dictionaries absent and include current licenses.'
    }

    Remove-Item -LiteralPath (Join-Path $portablePath 'licenses') -Recurse -Force -ErrorAction Stop
    $beforeIncompletePackageAttempt = Get-PackageSnapshot -Path $portablePath
    $incompletePackageResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($incompletePackageResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeIncompletePackageAttempt) {
        throw ("A destination containing only liuflow.exe was replaced or changed." + [Environment]::NewLine + $incompletePackageResult.Output)
    }

    Remove-Item -LiteralPath $portablePath -Recurse -Force -ErrorAction Stop
    $seedPackageResult = Invoke-FixturePackager
    if ($seedPackageResult.ExitCode -ne 0) {
        throw ("Could not seed a legacy package for the missing-licenses check." + [Environment]::NewLine + $seedPackageResult.Output)
    }
    Remove-Item -LiteralPath (Join-Path $portablePath 'licenses') -Recurse -Force -ErrorAction Stop
    $legacyLicenseFallbackResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($legacyLicenseFallbackResult.ExitCode -ne 0) {
        throw ("A legacy package with liu.json and no licenses could not be repackaged." + [Environment]::NewLine + $legacyLicenseFallbackResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne [IO.File]::ReadAllText($dictionaryPath) -or
        [IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne [IO.File]::ReadAllText($pinyinPath) -or
        -not [IO.File]::Exists((Join-Path $portablePath 'licenses/THIRD_PARTY_NOTICES.md')) -or
        -not [IO.File]::Exists((Join-Path $portablePath 'licenses/Apache-2.0.txt'))) {
        throw 'Repackaging a legacy package without licenses did not preserve its dictionaries and restore current licenses.'
    }

    $fallbackDictionaryBytes = [Text.Encoding]::UTF8.GetBytes('{"fallback":"dictionary"}')
    $fallbackPinyinBytes = [Text.Encoding]::UTF8.GetBytes('fallback pinyi data')
    [IO.File]::WriteAllBytes((Join-Path $portablePath 'liu.json'), $fallbackDictionaryBytes)
    [IO.File]::WriteAllBytes((Join-Path $portablePath 'pinyi.txt'), $fallbackPinyinBytes)
    $preserveBothResult = Invoke-FixturePackager -OmitDictionary -OmitPinyin
    if ($preserveBothResult.ExitCode -ne 0) {
        throw ("Repackaging without explicit paths did not use existing dictionaries." + [Environment]::NewLine + $preserveBothResult.Output)
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $portablePath 'liu.json'))) -cne [Convert]::ToBase64String($fallbackDictionaryBytes) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $portablePath 'pinyi.txt'))) -cne [Convert]::ToBase64String($fallbackPinyinBytes)) {
        throw 'Repackaging without explicit paths changed old dictionary bytes.'
    }

    [IO.File]::WriteAllText($dictionaryPath, '{"override":"dictionary"}', [Text.Encoding]::UTF8)
    $dictionaryOverrideResult = Invoke-FixturePackager -OmitPinyin
    if ($dictionaryOverrideResult.ExitCode -ne 0) {
        throw ("An explicit dictionary override with pinyi fallback failed." + [Environment]::NewLine + $dictionaryOverrideResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"override":"dictionary"}' -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $portablePath 'pinyi.txt'))) -cne [Convert]::ToBase64String($fallbackPinyinBytes)) {
        throw 'An explicit dictionary override did not retain the omitted old pinyi.txt.'
    }

    [IO.File]::WriteAllText($pinyinPath, 'explicit pinyi override', [Text.Encoding]::UTF8)
    $pinyinOverrideResult = Invoke-FixturePackager -OmitDictionary
    if ($pinyinOverrideResult.ExitCode -ne 0) {
        throw ("An explicit pinyi override without a master dictionary path failed." + [Environment]::NewLine + $pinyinOverrideResult.Output)
    }
    if ([IO.File]::ReadAllText((Join-Path $portablePath 'liu.json')) -ne '{"override":"dictionary"}' -or
        [IO.File]::ReadAllText((Join-Path $portablePath 'pinyi.txt')) -ne 'explicit pinyi override') {
        throw 'An explicit pinyi-only override did not retain the old primary dictionary.'
    }

    $beforeInvalidDictionary = Get-PackageSnapshot -Path $portablePath
    $invalidDictionaryResult = Invoke-FixturePackager -DictionarySourcePath (Join-Path $testRoot 'missing-dictionary.json') -OmitPinyin
    if ($invalidDictionaryResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeInvalidDictionary) {
        throw ("A missing explicit dictionary path fell back to the old file or changed the package." + [Environment]::NewLine + $invalidDictionaryResult.Output)
    }
    $beforeInvalidPinyin = Get-PackageSnapshot -Path $portablePath
    $invalidPinyinResult = Invoke-FixturePackager -OmitDictionary -PinyinSourcePath (Join-Path $testRoot 'missing-pinyi.txt')
    if ($invalidPinyinResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeInvalidPinyin) {
        throw ("A missing explicit pinyi path fell back to the old file or changed the package." + [Environment]::NewLine + $invalidPinyinResult.Output)
    }
    $beforeEmptyDictionary = Get-PackageSnapshot -Path $portablePath
    $emptyDictionaryResult = Invoke-FixturePackager -EmptyDictionaryPath -OmitPinyin
    if ($emptyDictionaryResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeEmptyDictionary) {
        throw ("An explicit empty dictionary path fell back to the old file or changed the package." + [Environment]::NewLine + $emptyDictionaryResult.Output)
    }
    $beforeEmptyPinyin = Get-PackageSnapshot -Path $portablePath
    $emptyPinyinResult = Invoke-FixturePackager -OmitDictionary -EmptyPinyinPath
    if ($emptyPinyinResult.ExitCode -eq 0 -or (Get-PackageSnapshot -Path $portablePath) -cne $beforeEmptyPinyin) {
        throw ("An explicit empty pinyi path fell back to the old file or changed the package." + [Environment]::NewLine + $emptyPinyinResult.Output)
    }
    Write-Output 'PASS: package locks, live-executable checks and invalid destinations preserve existing content; omitted dictionaries carry forward from the old package; explicit per-file overrides, empty or missing explicit paths, settings bytes, optional pinyi data, no-dictionary packages and legacy license layouts are covered.'
}
finally {
    if ($null -ne $runningProcess) {
        if (-not $runningProcess.HasExited) {
            try {
                $runningProcess.StandardInput.WriteLine('exit')
                $runningProcess.StandardInput.Close()
            }
            catch {}
            if (-not $runningProcess.WaitForExit(5000)) {
                $runningProcess.Kill()
                [void]$runningProcess.WaitForExit(5000)
            }
        }
        $runningProcess.Dispose()
    }
    if (Test-Path -LiteralPath $testRoot) {
        $resolvedRoot = [IO.Path]::GetFullPath((Resolve-Path -LiteralPath $testRoot -ErrorAction Stop).ProviderPath)
        $rootItem = Get-Item -LiteralPath $resolvedRoot -Force -ErrorAction Stop
        if ($resolvedRoot -ne $testRoot -or (($rootItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or [IO.Path]::GetDirectoryName($resolvedRoot) -ne $tempParent) {
            throw "Refusing cleanup of an unsafe packaging test fixture: $resolvedRoot"
        }
        Remove-Item -LiteralPath $resolvedRoot -Recurse -Force -ErrorAction Stop
    }
}
