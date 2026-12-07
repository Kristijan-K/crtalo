# Build OpenDraw (release) and install it for this user: the launcher, the Start-menu shortcut, the
# terminal command and the OpenCode skill. Run it from a checkout. Re-running after a git pull is safe:
# it replaces only the files OpenDraw owns. Extra arguments go to `opendraw install`.
#   powershell -ExecutionPolicy Bypass -File bin\install.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
cargo build --locked --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# The console shim waits for the GUI program, so PowerShell shows the installer's output in order.
& target\release\opendraw-cli.exe install --from-checkout $PWD.Path @args
exit $LASTEXITCODE
