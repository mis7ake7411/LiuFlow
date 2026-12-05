[CmdletBinding()]
param(
    [string]$DictionaryPath,
    [string]$PinyinPath
)

$ErrorActionPreference = 'Stop'
$dictionaryPathProvided = $PSBoundParameters.ContainsKey('DictionaryPath')
$pinyinPathProvided = $PSBoundParameters.ContainsKey('PinyinPath')

function Get-NormalizedFullPath {
    param([Parameter(Mandatory = $true)][string]$Path)

    $fullPath = [IO.Path]::GetFullPath($Path)
    $rootPath = [IO.Path]::GetPathRoot($fullPath)
    $trimCharacters = [char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
    if ($fullPath.Length -gt $rootPath.Length) {
        $fullPath = $fullPath.TrimEnd($trimCharacters)
    }

    return $fullPath
}

function Assert-SafeDirectChildPath {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Parent,
        [Parameter(Mandatory = $true)][string]$Description,
        [ValidateSet('Any', 'Directory', 'File')][string]$ExpectedKind = 'Any'
    )

    $fullParent = Get-NormalizedFullPath $Parent
    $fullPath = Get-NormalizedFullPath $Path
    $actualParent = [IO.Path]::GetDirectoryName($fullPath)
    if (-not [string]::Equals($actualParent, $fullParent, [StringComparison]::OrdinalIgnoreCase)) {
        throw "$Description is not a direct child of the intended directory: $fullPath"
    }

    if (Test-Path -LiteralPath $Parent) {
        $parentItem = Get-Item -LiteralPath $Parent -Force
        $resolvedParent = Get-NormalizedFullPath (Resolve-Path -LiteralPath $Parent -ErrorAction Stop).ProviderPath
        if (-not $parentItem.PSIsContainer -or
            (($parentItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or
            -not [string]::Equals($resolvedParent, $fullParent, [StringComparison]::OrdinalIgnoreCase)) {
            throw "The parent directory for $Description is redirected or is not a directory: $Parent"
        }
    }

    if (Test-Path -LiteralPath $Path) {
        $pathItem = Get-Item -LiteralPath $Path -Force
        $resolvedPath = Get-NormalizedFullPath (Resolve-Path -LiteralPath $Path -ErrorAction Stop).ProviderPath
        if (-not [string]::Equals($resolvedPath, $fullPath, [StringComparison]::OrdinalIgnoreCase) -or
            (($pathItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
            throw "$Description resolves outside its expected path or is a reparse point: $Path"
        }

        if ($ExpectedKind -eq 'Directory' -and -not $pathItem.PSIsContainer) {
            throw "$Description is not a directory: $Path"
        }
        if ($ExpectedKind -eq 'File' -and $pathItem.PSIsContainer) {
            throw "$Description is not a file: $Path"
        }
    }
}

function Get-ReleaseExecutable {
    param([string]$CargoPath, [string]$ProjectRoot)

    # Cargo reports artifact paths as UTF-8, including on Windows PowerShell 5.1.
    $startInfo = [Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $CargoPath
    $startInfo.Arguments = 'build --locked --release --bin liuflow --message-format=json-render-diagnostics'
    $startInfo.WorkingDirectory = $ProjectRoot
    $startInfo.UseShellExecute = $false
    $startInfo.RedirectStandardOutput = $true
    $startInfo.StandardOutputEncoding = [Text.Encoding]::UTF8
    $startInfo.CreateNoWindow = $true

    $manifestPath = Join-Path $ProjectRoot 'Cargo.toml'
    $executable = $null
    $build = [Diagnostics.Process]::Start($startInfo)
    try {
        while ($null -ne ($line = $build.StandardOutput.ReadLine())) {
            if (-not $line.StartsWith('{')) { continue }
            $record = ConvertFrom-Json -InputObject $line -ErrorAction Stop
            if ($record.reason -ceq 'compiler-artifact' -and
                $record.manifest_path -eq $manifestPath -and
                $record.target.kind -contains 'bin' -and $record.target.name -ceq 'liuflow' -and
                [IO.Path]::GetFileName($record.executable) -ieq 'liuflow.exe') {
                if ($null -ne $executable -and $executable -ne $record.executable) {
                    throw 'Cargo reported multiple LiuFlow executables. Package one Windows target at a time.'
                }
                $executable = $record.executable
            }
        }
        $build.WaitForExit()
        if ($build.ExitCode -ne 0) {
            throw "Rust release build failed with exit code $($build.ExitCode)."
        }
    }
    finally {
        $build.Dispose()
    }

    if (-not $executable -or -not [IO.File]::Exists($executable)) {
        throw 'Cargo did not report a Windows liuflow.exe for this package.'
    }
    return $executable
}

function Get-ValidatedLicenseSources {
    param([Parameter(Mandatory = $true)][string]$SourceRoot)

    $fullSourceRoot = Get-NormalizedFullPath $SourceRoot
    $licenseDirectory = Join-Path $fullSourceRoot 'licenses'
    if (-not (Test-Path -LiteralPath $licenseDirectory -PathType Container)) {
        throw "Required license source directory is missing or is not a directory: $licenseDirectory"
    }
    Assert-SafeDirectChildPath -Path $licenseDirectory -Parent $fullSourceRoot -Description 'License source directory' -ExpectedKind Directory

    $noticesPath = Join-Path $licenseDirectory 'THIRD_PARTY_NOTICES.md'
    $apacheLicensePath = Join-Path $licenseDirectory 'Apache-2.0.txt'
    foreach ($sourcePath in @($noticesPath, $apacheLicensePath)) {
        if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
            throw "Required license source file is missing or is not a file: $sourcePath"
        }
        Assert-SafeDirectChildPath -Path $sourcePath -Parent $licenseDirectory -Description 'License source file' -ExpectedKind File
    }

    return [pscustomobject]@{
        NoticesPath = (Resolve-Path -LiteralPath $noticesPath -ErrorAction Stop).ProviderPath
        ApacheLicensePath = (Resolve-Path -LiteralPath $apacheLicensePath -ErrorAction Stop).ProviderPath
    }
}

function Assert-LicenseDirectoryContents {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Parent,
        [Parameter(Mandatory = $true)][bool]$RequireComplete
    )

    Assert-SafeDirectChildPath -Path $Path -Parent $Parent -Description 'Portable licenses directory' -ExpectedKind Directory
    $entries = @(Get-ChildItem -LiteralPath $Path -Force)
    $expectedNames = @('THIRD_PARTY_NOTICES.md', 'Apache-2.0.txt')
    if ($RequireComplete -and
        ($entries.Count -ne $expectedNames.Count -or
            -not ($entries.Name -ccontains 'THIRD_PARTY_NOTICES.md') -or
            -not ($entries.Name -ccontains 'Apache-2.0.txt'))) {
        $entryNames = ($entries | ForEach-Object { $_.Name }) -join ', '
        throw "Portable licenses directory must contain THIRD_PARTY_NOTICES.md and Apache-2.0.txt only; found: $entryNames"
    }

    foreach ($entry in $entries) {
        if ($entry.PSIsContainer -or
            (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or
            -not ($expectedNames -ccontains $entry.Name)) {
            throw "Portable licenses directory has an unexpected entry and was preserved: $($entry.FullName)"
        }
        Assert-SafeDirectChildPath -Path $entry.FullName -Parent $Path -Description 'Portable license file' -ExpectedKind File
    }
}

function Assert-PortableContents {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][bool]$RequireComplete
    )

    Assert-SafeDirectChildPath -Path $Path -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    $entries = @(Get-ChildItem -LiteralPath $Path -Force)
    $expectedNames = @('liuflow.exe', 'liu.json', 'pinyi.txt', 'liuflow.json', 'licenses')

    if ($RequireComplete -and
        (-not ($entries.Name -ccontains 'liuflow.exe') -or
            (-not ($entries.Name -ccontains 'liu.json') -and -not ($entries.Name -ccontains 'licenses')))) {
        $entryNames = ($entries | ForEach-Object { $_.Name }) -join ', '
        throw "Existing portable package must contain liuflow.exe and either liu.json or a complete licenses directory; found: $entryNames"
    }

    foreach ($entry in $entries) {
        if (-not ($expectedNames -ccontains $entry.Name)) {
            throw "Existing portable package has an unexpected entry and was preserved: $($entry.FullName)"
        }

        if ($entry.Name -ceq 'licenses') {
            if (-not $entry.PSIsContainer) {
                throw "Existing portable licenses entry is not a directory and was preserved: $($entry.FullName)"
            }
            Assert-LicenseDirectoryContents -Path $entry.FullName -Parent $Path -RequireComplete $RequireComplete
            continue
        }

        if ($entry.PSIsContainer -or
            (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)) {
            throw "Existing portable package has an unexpected entry and was preserved: $($entry.FullName)"
        }
        Assert-SafeDirectChildPath -Path $entry.FullName -Parent $Path -Description 'Portable package file' -ExpectedKind File
    }
}

function Copy-ExistingPackageFileToStaging {
    param(
        [Parameter(Mandatory = $true)][string]$BackupDirectory,
        [Parameter(Mandatory = $true)][string]$StagingDirectory,
        [Parameter(Mandatory = $true)][string]$FileName,
        [Parameter(Mandatory = $true)][string]$Description
    )

    $sourcePath = Join-Path $BackupDirectory $FileName
    if (-not (Test-Path -LiteralPath $sourcePath)) {
        return
    }

    Assert-SafeDirectChildPath -Path $sourcePath -Parent $BackupDirectory -Description $Description -ExpectedKind File
    Assert-SafeDirectChildPath -Path $StagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
    $destinationPath = Join-Path $StagingDirectory $FileName
    Assert-SafeDirectChildPath -Path $destinationPath -Parent $StagingDirectory -Description "Staged $Description" -ExpectedKind File
    [IO.File]::Copy($sourcePath, $destinationPath)
}

$projectRoot = Get-NormalizedFullPath (Split-Path -Parent $PSScriptRoot)
$targetDirectory = Join-Path $projectRoot 'target'
$releaseDirectory = Join-Path $targetDirectory 'release'
$portableDirectory = Join-Path $releaseDirectory 'portable'
$stagingDirectory = $null
$backupDirectory = $null
$oldPackageParked = $false
$packagePublished = $false
$packageMutex = $null
$packageMutexAcquired = $false
$packageExecutableGate = $null
$locationPushed = $false
$dictionaryFullPath = $null
$pinyinFullPath = $null

try {
    if ($dictionaryPathProvided) {
        if ([string]::IsNullOrWhiteSpace($DictionaryPath)) {
            throw 'Dictionary path cannot be empty. Omit -DictionaryPath to preserve the existing portable dictionary.'
        }
        if (-not (Test-Path -LiteralPath $DictionaryPath -PathType Leaf)) {
            throw "Dictionary file does not exist or is not a file: $DictionaryPath"
        }
        $dictionaryFullPath = (Resolve-Path -LiteralPath $DictionaryPath -ErrorAction Stop).ProviderPath
    }

    if ($pinyinPathProvided) {
        if ([string]::IsNullOrWhiteSpace($PinyinPath)) {
            throw 'Pinyin path cannot be empty. Omit -PinyinPath to preserve the existing portable pinyi.txt.'
        }
        if (-not (Test-Path -LiteralPath $PinyinPath -PathType Leaf)) {
            throw "Pinyin file does not exist or is not a file: $PinyinPath"
        }
        $pinyinFullPath = (Resolve-Path -LiteralPath $PinyinPath -ErrorAction Stop).ProviderPath
    }
    $licenseSources = Get-ValidatedLicenseSources -SourceRoot $projectRoot
    $rustSetupScript = Join-Path $projectRoot 'scripts\use-rust.ps1'
    if (-not (Test-Path -LiteralPath $rustSetupScript -PathType Leaf)) {
        throw "Project-local Rust setup script was not found: $rustSetupScript"
    }

    Assert-SafeDirectChildPath -Path $targetDirectory -Parent $projectRoot -Description 'Target directory' -ExpectedKind Directory
    Assert-SafeDirectChildPath -Path $releaseDirectory -Parent $targetDirectory -Description 'Release directory' -ExpectedKind Directory

    Push-Location -LiteralPath $projectRoot
    $locationPushed = $true
    try {
        . $rustSetupScript

        $cargoPath = Join-Path $env:CARGO_HOME 'bin\cargo.exe'
        if (-not (Test-Path -LiteralPath $cargoPath -PathType Leaf)) {
            throw "Project-local Cargo was not found: $cargoPath. Run .\scripts\setup-rust.ps1 first."
        }

        $executablePath = Get-ReleaseExecutable -CargoPath $cargoPath -ProjectRoot $projectRoot
    }
    finally {
        if ($locationPushed) {
            Pop-Location
            $locationPushed = $false
        }
    }

    Assert-SafeDirectChildPath -Path $targetDirectory -Parent $projectRoot -Description 'Target directory' -ExpectedKind Directory
    Assert-SafeDirectChildPath -Path $releaseDirectory -Parent $targetDirectory -Description 'Release directory' -ExpectedKind Directory

    $stagingDirectory = Join-Path $releaseDirectory ('portable.staging-' + [guid]::NewGuid().ToString('N'))
    Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
    New-Item -ItemType Directory -Path $stagingDirectory -ErrorAction Stop | Out-Null
    Copy-Item -LiteralPath $executablePath -Destination (Join-Path $stagingDirectory 'liuflow.exe') -ErrorAction Stop
    if ($dictionaryFullPath) {
        Copy-Item -LiteralPath $dictionaryFullPath -Destination (Join-Path $stagingDirectory 'liu.json') -ErrorAction Stop
    }
    if ($pinyinFullPath) {
        Copy-Item -LiteralPath $pinyinFullPath -Destination (Join-Path $stagingDirectory 'pinyi.txt') -ErrorAction Stop
    }
    $stagingLicensesPath = Join-Path $stagingDirectory 'licenses'
    Assert-SafeDirectChildPath -Path $stagingLicensesPath -Parent $stagingDirectory -Description 'Staged licenses directory' -ExpectedKind Directory
    New-Item -ItemType Directory -Path $stagingLicensesPath -ErrorAction Stop | Out-Null
    Copy-Item -LiteralPath $licenseSources.NoticesPath -Destination (Join-Path $stagingLicensesPath 'THIRD_PARTY_NOTICES.md') -ErrorAction Stop
    Copy-Item -LiteralPath $licenseSources.ApacheLicensePath -Destination (Join-Path $stagingLicensesPath 'Apache-2.0.txt') -ErrorAction Stop

    if (-not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'liuflow.exe') -PathType Leaf)) {
        throw 'The staged package is missing liuflow.exe.'
    }
    if ($dictionaryFullPath -and -not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'liu.json') -PathType Leaf)) {
        throw 'The staged package is missing the explicitly requested liu.json.'
    }
    if ($pinyinFullPath -and -not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'pinyi.txt') -PathType Leaf)) {
        throw 'The staged package is missing the explicitly requested pinyi.txt.'
    }
    Assert-PortableContents -Path $stagingDirectory -RequireComplete $true

    $mutexHashProvider = [Security.Cryptography.SHA256]::Create()
    try {
        $mutexPath = (Get-NormalizedFullPath $releaseDirectory).ToUpperInvariant()
        $mutexHash = [BitConverter]::ToString($mutexHashProvider.ComputeHash([Text.Encoding]::UTF8.GetBytes($mutexPath))).Replace('-', '')
    }
    finally {
        $mutexHashProvider.Dispose()
    }
    $packageMutex = [Threading.Mutex]::new($false, "Local\LiuFlowPackage-$mutexHash")
    try {
        $packageMutexAcquired = $packageMutex.WaitOne(0)
    }
    catch [Threading.AbandonedMutexException] {
        $packageMutexAcquired = $true
    }
    if (-not $packageMutexAcquired) {
        throw 'Another Windows package operation is already in progress for this release directory.'
    }

    Assert-SafeDirectChildPath -Path $portableDirectory -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    if (Test-Path -LiteralPath $portableDirectory) {
        Assert-PortableContents -Path $portableDirectory -RequireComplete $true

        $backupDirectory = Join-Path $releaseDirectory ('portable.backup-' + [guid]::NewGuid().ToString('N'))
        Assert-SafeDirectChildPath -Path $backupDirectory -Parent $releaseDirectory -Description 'Portable backup directory' -ExpectedKind Directory
        if (Test-Path -LiteralPath $backupDirectory) {
            throw "The unique portable backup path already exists: $backupDirectory"
        }

        [IO.Directory]::Move($portableDirectory, $backupDirectory)
        $oldPackageParked = $true
        Assert-PortableContents -Path $backupDirectory -RequireComplete $true

        $packageExecutablePath = Join-Path $backupDirectory 'liuflow.exe'
        try {
            $packageExecutableGate = [IO.File]::Open(
                $packageExecutablePath,
                [IO.FileMode]::Open,
                [IO.FileAccess]::Write,
                ([IO.FileShare]::Read -bor [IO.FileShare]::Delete))
        }
        catch {
            throw "Cannot safely replace the existing portable package because liuflow.exe is running or is not writable. Close LiuFlow or make the package writable, then retry. The original package will be restored if the destination remains available. Details: $($_.Exception.Message)"
        }

        Copy-ExistingPackageFileToStaging -BackupDirectory $backupDirectory -StagingDirectory $stagingDirectory -FileName 'liuflow.json' -Description 'portable settings file'
        if (-not $dictionaryPathProvided) {
            Copy-ExistingPackageFileToStaging -BackupDirectory $backupDirectory -StagingDirectory $stagingDirectory -FileName 'liu.json' -Description 'portable dictionary'
        }
        if (-not $pinyinPathProvided) {
            Copy-ExistingPackageFileToStaging -BackupDirectory $backupDirectory -StagingDirectory $stagingDirectory -FileName 'pinyi.txt' -Description 'portable pinyi data'
        }
    }

    Assert-PortableContents -Path $stagingDirectory -RequireComplete $true

    if (Test-Path -LiteralPath $portableDirectory) {
        throw "The portable destination appeared during replacement and was left untouched: $portableDirectory"
    }

    Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
    Assert-SafeDirectChildPath -Path $portableDirectory -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    [IO.Directory]::Move($stagingDirectory, $portableDirectory)
    $stagingDirectory = $null
    $packagePublished = $true

    if ($oldPackageParked) {
        try {
            Assert-SafeDirectChildPath -Path $backupDirectory -Parent $releaseDirectory -Description 'Portable backup directory' -ExpectedKind Directory
            Assert-PortableContents -Path $backupDirectory -RequireComplete $true
            Remove-Item -LiteralPath (Join-Path $backupDirectory 'liuflow.exe') -Force -ErrorAction Stop
            if ($null -ne $packageExecutableGate) {
                $packageExecutableGate.Dispose()
                $packageExecutableGate = $null
            }
            Remove-Item -LiteralPath $backupDirectory -Recurse -Force -ErrorAction Stop
            $backupDirectory = $null
            $oldPackageParked = $false
        }
        catch {
            [Console]::Error.WriteLine("The new package was published, but the previous package backup could not be removed and was retained at '$backupDirectory': $($_.Exception.Message)")
        }
    }

    Write-Output "Portable package created: $portableDirectory"
}
catch {
    $failureMessage = $_.Exception.Message
    if ($locationPushed) {
        Pop-Location
        $locationPushed = $false
    }

    if ($oldPackageParked -and -not $packagePublished) {
        if ($null -ne $packageExecutableGate) {
            $packageExecutableGate.Dispose()
            $packageExecutableGate = $null
        }

        if (-not (Test-Path -LiteralPath $backupDirectory)) {
            [Console]::Error.WriteLine("The previous package could not be restored because its backup path is missing: $backupDirectory")
        }
        elseif (Test-Path -LiteralPath $portableDirectory) {
            [Console]::Error.WriteLine("The previous package was preserved at '$backupDirectory' because the portable destination now exists; the destination was left untouched.")
        }
        else {
            try {
                Assert-SafeDirectChildPath -Path $backupDirectory -Parent $releaseDirectory -Description 'Portable backup directory' -ExpectedKind Directory
                Assert-SafeDirectChildPath -Path $portableDirectory -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
                if (Test-Path -LiteralPath $portableDirectory) {
                    throw "The portable destination appeared during rollback: $portableDirectory"
                }

                [IO.Directory]::Move($backupDirectory, $portableDirectory)
                $backupDirectory = $null
                $oldPackageParked = $false
            }
            catch {
                [Console]::Error.WriteLine("Could not restore the previous package; its backup was preserved at '$backupDirectory': $($_.Exception.Message)")
            }
        }
    }

    if ($stagingDirectory -and (Test-Path -LiteralPath $stagingDirectory)) {
        try {
            Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
            Assert-PortableContents -Path $stagingDirectory -RequireComplete $false
            Remove-Item -LiteralPath $stagingDirectory -Recurse -Force -ErrorAction Stop
        }
        catch {
            [Console]::Error.WriteLine("Could not safely remove the staging directory: $($_.Exception.Message)")
        }
    }

    [Console]::Error.WriteLine("Windows package creation failed: $failureMessage")
    exit 1
}
finally {
    if ($null -ne $packageExecutableGate) { $packageExecutableGate.Dispose() }
    if ($packageMutexAcquired) { $packageMutex.ReleaseMutex() }
    if ($null -ne $packageMutex) { $packageMutex.Dispose() }
}
