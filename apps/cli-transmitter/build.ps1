# Build the release binary and check it. Needs only a Rust toolchain.
$ErrorActionPreference = 'Stop'
Set-Location -Path $PSScriptRoot
cargo build --release -p pbcli
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& .\target\release\pbcli.exe selftest
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host ''
Write-Host "Built: $PSScriptRoot\target\release\pbcli.exe"
Write-Host 'Try:   .\target\release\pbcli.exe send <file>   (in Windows Terminal, font shrunk with Ctrl and minus)'
