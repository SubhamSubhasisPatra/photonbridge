<#
.SYNOPSIS
  Build the PhotonBridge transmitter on Windows.

.DESCRIPTION
  Requires rustup (https://rustup.rs) with the stable MSVC toolchain and the
  Visual Studio Build Tools ("Desktop development with C++" workload), which
  provide the linker and the C compiler used for the bundled zstd sources.

.EXAMPLE
  .\build.ps1                 # release build
  .\build.ps1 -SelfTest       # build, then run --selftest and --gpu-selftest
  .\build.ps1 -Test           # unit tests
#>
param(
    [switch]$SelfTest,
    [switch]$Test
)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo was not found. Install Rust from https://rustup.rs and the Visual Studio Build Tools (Desktop development with C++)."
}

if ($Test) {
    cargo test --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exe = Join-Path $PSScriptRoot 'target\release\photonbridge-transmitter.exe'
Write-Host "Built $exe"

if ($SelfTest) {
    # The release executable is a GUI-subsystem program. Piping its output
    # makes PowerShell wait for it and show what it prints.
    & $exe --selftest $exe | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "--selftest failed with exit code $LASTEXITCODE" }
    & $exe --gpu-selftest | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "--gpu-selftest failed with exit code $LASTEXITCODE" }
    Write-Host "Self-tests passed."
}
