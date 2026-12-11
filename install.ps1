# Install Crtalo for the current user from a GitHub release.
#
#   irm https://crtalo.app/install.ps1 | iex
#   $env:CRTALO_VERSION = '0.6.0'; irm https://crtalo.app/install.ps1 | iex
#   .\install.ps1 -Version 0.6.0
#
# https://crtalo.app/install.ps1 redirects to this release's install.ps1. The version is -Version,
# then CRTALO_VERSION, then the latest release.
#
# Downloads Crtalo-Setup-<version>-x86_64.exe and SHA256SUMS.txt, verifies the SHA-256 checksum,
# then runs the per-user Inno Setup installer silently: no admin rights, and Crtalo is added to the
# user PATH. It must run on 64-bit (AMD64) Windows.
param([string]$Version = "")

$ErrorActionPreference = 'Stop'

try { [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 } catch { }

$repo = 'Kristijan-K/crtalo'
$docsUrl = 'https://github.com/Kristijan-K/crtalo/blob/main/docs/install.md'
$installDir = Join-Path $env:LOCALAPPDATA 'Programs\Crtalo'

$arch = $null
try {
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
}
catch {
    $arch = $env:PROCESSOR_ARCHITEW6432
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
}
if ($arch -ne 'X64' -and $arch -ne 'AMD64') {
    if (-not $arch) { $arch = 'an unknown architecture' }
    throw "Crtalo's Windows installer supports x64 (AMD64) only, but this Windows reports $arch. There is no Windows on ARM build yet; build Crtalo from source instead: $docsUrl"
}

if (-not $Version) { $Version = $env:CRTALO_VERSION }
if ($Version) {
    $Version = "$Version" -replace '^[vV]', ''
}
else {
    $headers = @{ 'Accept' = 'application/vnd.github+json'; 'User-Agent' = 'crtalo-install' }
    if ($env:GITHUB_TOKEN) { $headers['Authorization'] = "Bearer $($env:GITHUB_TOKEN)" }
    try {
        $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" `
            -Headers $headers -UseBasicParsing
        $Version = "$($release.tag_name)" -replace '^[vV]', ''
    }
    catch {
        $apiError = $_.Exception.Message
        # The API is rate limited or blocked. The latest-release page redirects to its tag instead.
        try {
            $latest = Invoke-WebRequest -Uri "https://github.com/$repo/releases/latest" -Method Head `
                -UseBasicParsing -MaximumRedirection 10
            if ($latest.BaseResponse.ResponseUri) {
                $finalUri = $latest.BaseResponse.ResponseUri.AbsoluteUri
            }
            else {
                $finalUri = $latest.BaseResponse.RequestMessage.RequestUri.AbsoluteUri
            }
            if ($finalUri -match '/releases/tag/[vV]?([^/]+)$') { $Version = $matches[1] }
        }
        catch { }
        if (-not $Version) {
            throw "Could not find the latest Crtalo release. Name a version with -Version or set CRTALO_VERSION. $apiError"
        }
    }
}

if ($Version -notmatch '^\d+(\.\d+)*$') {
    throw "Invalid version '$Version'. Use a numeric version such as 0.2.1 or v0.2.1."
}

$tag = "v$Version"
$asset = "Crtalo-Setup-$Version-x86_64.exe"
$baseUrl = "https://github.com/$repo/releases/download/$tag"
$tempDir = Join-Path $env:TEMP ("crtalo-install-" + [Guid]::NewGuid().ToString('N'))
$setupPath = Join-Path $tempDir $asset
$sumsPath = Join-Path $tempDir 'SHA256SUMS.txt'

New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
try {
    Write-Host "Downloading $asset ..."
    try {
        Invoke-WebRequest -Uri "$baseUrl/$asset" -OutFile $setupPath -UseBasicParsing
        Invoke-WebRequest -Uri "$baseUrl/SHA256SUMS.txt" -OutFile $sumsPath -UseBasicParsing
    }
    catch {
        throw "Could not download the Crtalo $Version installer from $baseUrl. The release may not exist, or the network is unavailable. $($_.Exception.Message)"
    }

    $expected = $null
    foreach ($line in Get-Content -Path $sumsPath) {
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
            if ($matches[2] -eq $asset) {
                $expected = $matches[1].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $expected) {
        throw "SHA256SUMS.txt has no entry for $asset. Refusing to install a download that cannot be verified."
    }
    $actual = (Get-FileHash -Path $setupPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "Checksum mismatch for ${asset}: expected $expected, got $actual. The download is damaged or has been tampered with; nothing was installed."
    }
    Write-Host 'Verified the SHA-256 checksum.'

    Write-Host 'Running the Crtalo installer...'
    $installerArgs = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /TASKS="addtopath"'
    $process = Start-Process -FilePath $setupPath -ArgumentList $installerArgs -Wait -PassThru
    $exitCode = if ($process) { $process.ExitCode } else { -1 }
    if ($exitCode -ne 0) {
        throw "The Crtalo installer failed with exit code $exitCode."
    }
}
finally {
    if ($tempDir -and (Test-Path -Path $tempDir)) {
        Remove-Item -Path $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ''
Write-Host "Installed Crtalo $Version."
Write-Host "  Install folder: $installDir"
if (-not (Test-Path -Path (Join-Path $installDir 'crtalo.exe'))) {
    Write-Warning "crtalo.exe was not found in $installDir. Run the installer again, or check Windows Defender."
}
Write-Host ''
Write-Host 'Open a new terminal so the updated PATH is picked up, then:'
Write-Host '  crtalo doctor'
Write-Host '  crtalo service install --create-token    # for OpenCode agents'
Write-Host ''
Write-Host "Docs: $docsUrl"
