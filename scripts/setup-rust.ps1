$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$env:CARGO_HOME = Join-Path $projectRoot '.tools\cargo'
$env:RUSTUP_HOME = Join-Path $projectRoot '.tools\rustup'
$cargo = Join-Path $env:CARGO_HOME 'bin\cargo.exe'
$rustc = Join-Path $env:CARGO_HOME 'bin\rustc.exe'

if (-not ([IO.File]::Exists($cargo) -and [IO.File]::Exists($rustc))) {
    $downloadRoot = Join-Path $projectRoot '.tools\downloads'
    [IO.Directory]::CreateDirectory($downloadRoot) | Out-Null
    $baseUrl = 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe'
    $installer = Join-Path $downloadRoot 'rustup-init.exe'
    $checksumFile = Join-Path $downloadRoot 'rustup-init.exe.sha256'
    Invoke-WebRequest -Uri $baseUrl -OutFile $installer
    Invoke-WebRequest -Uri ($baseUrl + '.sha256') -OutFile $checksumFile
    $expected = (([IO.File]::ReadAllText($checksumFile)).Trim() -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash.ToLowerInvariant()
    if ($actual -ne $expected) { throw 'Rustup installer SHA-256 mismatch.' }
    & $installer -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain stable
    if ($LASTEXITCODE -ne 0) { throw "rustup-init failed with exit code $LASTEXITCODE" }
}

& $rustc --version
& $cargo --version
