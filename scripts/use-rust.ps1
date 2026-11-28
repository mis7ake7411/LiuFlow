$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$env:CARGO_HOME = Join-Path $projectRoot '.tools\cargo'
$env:RUSTUP_HOME = Join-Path $projectRoot '.tools\rustup'
$cargo = Join-Path $env:CARGO_HOME 'bin\cargo.exe'
if (-not [IO.File]::Exists($cargo)) {
    throw 'LiuFlow Rust toolchain not found. Run .\scripts\setup-rust.ps1 first.'
}
$env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ';' + $env:PATH
Write-Output "LiuFlow Rust active in this PowerShell: $env:CARGO_HOME"
