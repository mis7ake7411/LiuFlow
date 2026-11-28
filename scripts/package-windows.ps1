[CmdletBinding()]
param(
    [string]$DictionaryPath,
    [string]$PinyinPath
)

$ErrorActionPreference = 'Stop'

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

function Assert-PortableContents {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][bool]$RequireComplete,
        [Parameter(Mandatory = $true)][bool]$IncludePinyin
    )

    Assert-SafeDirectChildPath -Path $Path -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    $entries = @(Get-ChildItem -LiteralPath $Path -Force)
    $expectedNames = @('liuflow.exe', 'liu.json')
    if ($IncludePinyin) {
        $expectedNames += 'pinyi.txt'
    }

    if ($RequireComplete -and
        ($entries.Count -lt 2 -or $entries.Count -gt $expectedNames.Count -or
            -not ($entries.Name -ccontains 'liuflow.exe') -or
            -not ($entries.Name -ccontains 'liu.json'))) {
        $entryNames = ($entries | ForEach-Object { $_.Name }) -join ', '
        throw "Existing portable package must contain liuflow.exe, liu.json and only the explicitly requested optional files; found: $entryNames. Supply -PinyinPath explicitly when replacing a package that contains pinyi.txt."
    }

    foreach ($entry in $entries) {
        if ($entry.PSIsContainer -or
            (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) -or
            -not ($expectedNames -ccontains $entry.Name)) {
            throw "Existing portable package has an unexpected entry and was preserved: $($entry.FullName)"
        }

        Assert-SafeDirectChildPath -Path $entry.FullName -Parent $Path -Description 'Portable package file' -ExpectedKind File
    }
}

$projectRoot = Get-NormalizedFullPath (Split-Path -Parent $PSScriptRoot)
$targetDirectory = Join-Path $projectRoot 'target'
$releaseDirectory = Join-Path $targetDirectory 'release'
$portableDirectory = Join-Path $releaseDirectory 'portable'
$stagingDirectory = $null
$replacementStarted = $false
$locationPushed = $false
$pinyinFullPath = $null

try {
    if ([string]::IsNullOrWhiteSpace($DictionaryPath)) {
        throw 'Dictionary path is required. Usage: .\scripts\package-windows.ps1 -DictionaryPath <path>'
    }

    if (-not (Test-Path -LiteralPath $DictionaryPath -PathType Leaf)) {
        throw "Dictionary file does not exist or is not a file: $DictionaryPath"
    }

    $dictionaryFullPath = (Resolve-Path -LiteralPath $DictionaryPath -ErrorAction Stop).ProviderPath
    if (-not [string]::IsNullOrWhiteSpace($PinyinPath)) {
        if (-not (Test-Path -LiteralPath $PinyinPath -PathType Leaf)) {
            throw "Pinyin file does not exist or is not a file: $PinyinPath"
        }
        $pinyinFullPath = (Resolve-Path -LiteralPath $PinyinPath -ErrorAction Stop).ProviderPath
    }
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

        & $cargoPath build --locked --release
        $buildExitCode = $LASTEXITCODE
        if ($buildExitCode -ne 0) {
            throw "Rust release build failed with exit code $buildExitCode."
        }
    }
    finally {
        if ($locationPushed) {
            Pop-Location
            $locationPushed = $false
        }
    }

    Assert-SafeDirectChildPath -Path $targetDirectory -Parent $projectRoot -Description 'Target directory' -ExpectedKind Directory
    Assert-SafeDirectChildPath -Path $releaseDirectory -Parent $targetDirectory -Description 'Release directory' -ExpectedKind Directory

    $executablePath = Join-Path $releaseDirectory 'liuflow.exe'
    if (-not (Test-Path -LiteralPath $executablePath -PathType Leaf)) {
        throw "Release build succeeded but the executable is missing: $executablePath"
    }

    $stagingDirectory = Join-Path $releaseDirectory ('portable.staging-' + [guid]::NewGuid().ToString('N'))
    Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
    New-Item -ItemType Directory -Path $stagingDirectory -ErrorAction Stop | Out-Null
    Copy-Item -LiteralPath $executablePath -Destination (Join-Path $stagingDirectory 'liuflow.exe') -ErrorAction Stop
    Copy-Item -LiteralPath $dictionaryFullPath -Destination (Join-Path $stagingDirectory 'liu.json') -ErrorAction Stop
    if ($pinyinFullPath) {
        Copy-Item -LiteralPath $pinyinFullPath -Destination (Join-Path $stagingDirectory 'pinyi.txt') -ErrorAction Stop
    }

    if (-not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'liuflow.exe') -PathType Leaf) -or
        -not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'liu.json') -PathType Leaf)) {
        throw 'The staged package is missing liuflow.exe or liu.json.'
    }
    if ($pinyinFullPath -and -not (Test-Path -LiteralPath (Join-Path $stagingDirectory 'pinyi.txt') -PathType Leaf)) {
        throw 'The staged package is missing the explicitly requested pinyi.txt.'
    }

    Assert-SafeDirectChildPath -Path $portableDirectory -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    if (Test-Path -LiteralPath $portableDirectory) {
        Assert-PortableContents -Path $portableDirectory -RequireComplete $true -IncludePinyin ([bool]$pinyinFullPath)
    }

    $replacementStarted = $true
    if (Test-Path -LiteralPath $portableDirectory) {
        Assert-PortableContents -Path $portableDirectory -RequireComplete $true -IncludePinyin ([bool]$pinyinFullPath)
        Remove-Item -LiteralPath $portableDirectory -Recurse -Force -ErrorAction Stop
    }

    Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
    Assert-SafeDirectChildPath -Path $portableDirectory -Parent $releaseDirectory -Description 'Portable package directory' -ExpectedKind Directory
    Move-Item -LiteralPath $stagingDirectory -Destination $portableDirectory -ErrorAction Stop
    $stagingDirectory = $null

    Write-Output "Portable package created: $portableDirectory"
}
catch {
    if ($locationPushed) {
        Pop-Location
        $locationPushed = $false
    }

    if ($stagingDirectory -and (Test-Path -LiteralPath $stagingDirectory)) {
        try {
            Assert-SafeDirectChildPath -Path $stagingDirectory -Parent $releaseDirectory -Description 'Staging directory' -ExpectedKind Directory
            Remove-Item -LiteralPath $stagingDirectory -Recurse -Force -ErrorAction Stop
        }
        catch {
            [Console]::Error.WriteLine("Could not safely remove the staging directory: $($_.Exception.Message)")
        }
    }

    if ($replacementStarted -and (Test-Path -LiteralPath $portableDirectory)) {
        try {
            Assert-PortableContents -Path $portableDirectory -RequireComplete $false -IncludePinyin ([bool]$pinyinFullPath)
            Remove-Item -LiteralPath $portableDirectory -Recurse -Force -ErrorAction Stop
        }
        catch {
            [Console]::Error.WriteLine("Could not safely remove the incomplete portable package: $($_.Exception.Message)")
        }
    }

    [Console]::Error.WriteLine("Windows package creation failed: $($_.Exception.Message)")
    exit 1
}
