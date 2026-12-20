# Build Crtalo (release) and install it for this user: the launcher, the Start-menu shortcut, the
# terminal command, the OpenCode skill and the browser viewer. Run it from a checkout. Re-running after a git pull is safe:
# it replaces only the files Crtalo owns. Extra arguments go to `crtalo install`.
#   powershell -ExecutionPolicy Bypass -File bin\install.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
# Build the native release first so Cargo fetches the pinned Rune checkout that
# scripts/web-build.sh searches under ~/.cargo/git/checkouts/rune-*. Then build
# the browser viewer fresh by default (using Git for Windows' bash when present;
# scripts/web-build.sh installs the wasm32 target and matching wasm-bindgen-cli).
# Set CRTALO_SKIP_WEB_VIEWER=1 to skip the rebuild; any viewer already in
# target\web that is still fresh is then installed as-is by `crtalo install`.
# `crtalo install` copies the viewer beside the installed program, where the
# service finds it (see src/install/mod.rs).
cargo build --locked --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if (-not $env:CRTALO_SKIP_WEB_VIEWER) {
    $bashExe = $null
    $gitBash = Join-Path $env:ProgramFiles 'Git\bin\bash.exe'
    if (Test-Path $gitBash) {
        $bashExe = $gitBash
    } elseif (Get-Command bash -ErrorAction SilentlyContinue) {
        $bashExe = 'bash'
    }
    if (-not $bashExe) {
        throw "bash (Git for Windows) is required to build the browser viewer. Install Git for Windows, or set CRTALO_SKIP_WEB_VIEWER=1 to skip the viewer rebuild."
    }
    & $bashExe scripts/web-build.sh
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
# The console shim waits for the GUI program, so PowerShell shows the installer's output in order.
& target\release\crtalo-cli.exe install --from-checkout $PWD.Path @args
exit $LASTEXITCODE
