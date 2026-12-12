# platform-smoke.ps1 -- isolated smoke test of an *installed* Crtalo on Windows.
#
# Nothing here touches the real install: every run puts CRTALO_HOME in a fresh
# scratch folder under %TEMP%, the background service runs as a plain child
# process on an ephemeral loopback port with a scratch token, and no window
# is opened. The caller's own CRTALO_HOME is restored on exit. The scratch
# folder is deleted at the end unless -Keep is given. CLI commands go
# through the crtalo.com console shim when one sits beside crtalo.exe (the
# GUI exe does not wait in a terminal); when the shim starts the service,
# the whole process tree is stopped afterwards so the real server is not
# left listening.
#
#   powershell -ExecutionPolicy Bypass -File release\platform-smoke.ps1
#   powershell -ExecutionPolicy Bypass -File release\platform-smoke.ps1 -Binary C:\path\to\crtalo.exe -Keep
#   $env:CRTALO_EXPECT_VERSION = '0.9.0'; .\release\platform-smoke.ps1
#
# Checks: --version shape, --mcp-tools-digest, doctor --json (no failures in
# a scratch home), service status in scratch, scratch install with
# --skip-integration, opening a drawing from a path with spaces and Unicode
# (SVG export), PNG export, and the headless MCP tool lists with the script
# tool explicitly off (CRTALO_SCRIPT=0, whatever the ambient environment
# says) and on (CRTALO_SCRIPT=1, CRTALO_SCRIPT_ENGINE=rust): the script
# tool appears, every common tool keeps the identical input schema, and a
# small real script evaluation runs against the Rust engine while the
# off service refuses the same call as an unknown tool.
#
# Exit code 1 when any check failed. SKIP is reported, not hidden, when the
# fixture drawing is unavailable.
param(
    [string]$Binary = "",
    [string]$Fixture = "",
    [string]$ExpectVersion = "",
    [switch]$Keep
)

$ErrorActionPreference = 'Continue'
if (-not $ExpectVersion -and $env:CRTALO_EXPECT_VERSION) { $ExpectVersion = $env:CRTALO_EXPECT_VERSION }

$script:Passed = 0
$script:Failed = 0
$script:Skipped = 0
function Ok  { param($Name, $Detail = "") $script:Passed++;  if ($Detail) { Write-Host "PASS $Name -- $Detail" } else { Write-Host "PASS $Name" } }
function Bad { param($Name, $Detail = "") $script:Failed++;  if ($Detail) { Write-Host "FAIL $Name -- $Detail" } else { Write-Host "FAIL $Name" } }
function Skp { param($Name, $Detail = "") $script:Skipped++; if ($Detail) { Write-Host "SKIP $Name -- $Detail" } else { Write-Host "SKIP $Name" } }

function Quote-Arg {
    param($Arg)
    $text = [string]$Arg
    if ($text -match '[\s"]') { return '"' + ($text -replace '"', '\"') + '"' }
    return $text
}

function Stop-ProcessTree {
    param($Proc)
    if (-not $Proc) { return }
    # taskkill /T takes the whole tree: when the .com shim started the
    # service, the shim is the parent and the real crtalo.exe server is
    # the child that must not be left listening.
    & taskkill.exe /PID $Proc.Id /T /F *> $null
    try { [void]$Proc.WaitForExit(5000) } catch { }
    if (-not $Proc.HasExited) { Stop-Process -Id $Proc.Id -Force -ErrorAction SilentlyContinue }
}

if (-not $Binary) {
    $cmd = Get-Command crtalo.com -ErrorAction SilentlyContinue
    if (-not $cmd) { $cmd = Get-Command crtalo.exe -ErrorAction SilentlyContinue }
    if ($cmd) {
        $Binary = $cmd.Source
    } else {
        $candidateCom = Join-Path $env:LOCALAPPDATA 'Programs\Crtalo\crtalo.com'
        $candidate = Join-Path $env:LOCALAPPDATA 'Programs\Crtalo\crtalo.exe'
        if (Test-Path $candidateCom) { $Binary = $candidateCom }
        elseif (Test-Path $candidate) { $Binary = $candidate }
    }
}
if (-not $Binary -or -not (Test-Path $Binary)) {
    Write-Host "no executable crtalo found; pass -Binary PATH"
    exit 2
}

# The console shim (crtalo.com) runs the GUI crtalo.exe with the same
# arguments and waits for it, which is what a terminal needs. Prefer it
# for every CLI command; the exe itself is only the fallback.
$CliBinary = $Binary
$ExeBinary = $Binary
if ([IO.Path]::GetFileName($Binary) -ieq 'crtalo.com') {
    $siblingExe = Join-Path (Split-Path $Binary) 'crtalo.exe'
    if (Test-Path $siblingExe) { $ExeBinary = $siblingExe }
} elseif ([IO.Path]::GetFileName($Binary) -ieq 'crtalo.exe') {
    $siblingCom = Join-Path (Split-Path $Binary) 'crtalo.com'
    if (Test-Path $siblingCom) { $CliBinary = $siblingCom }
}

$OldCrtaloHome = $env:CRTALO_HOME
$Scratch = Join-Path $env:TEMP ("crtalo-platform-smoke-" + [Guid]::NewGuid().ToString('N'))
$env:CRTALO_HOME = Join-Path $Scratch 'crtalo-home'
New-Item -ItemType Directory -Path (Join-Path $Scratch 'logs') -Force | Out-Null

Write-Host "== Crtalo platform smoke (isolated)"
Write-Host "   binary:      $Binary"
if ($CliBinary -ne $Binary) { Write-Host "   cli (shim):  $CliBinary" }
Write-Host "   CRTALO_HOME: $env:CRTALO_HOME"
Write-Host "   scratch:     $Scratch"

try {
    $versionOut = (& $CliBinary --version 2>&1 | Out-String).Trim()
    if ($versionOut -match '^crtalo \d+\.\d+\.\d+ \([^)]+, [a-z0-9_]+-[a-z0-9_]+\)') {
        Ok "version" $versionOut
        if ($ExpectVersion) {
            if ($versionOut.StartsWith("crtalo $ExpectVersion ")) { Ok "expected version" $ExpectVersion }
            else { Bad "expected version" ("got '" + $versionOut + "', wanted " + $ExpectVersion) }
        }
    } else {
        Bad "version" "unexpected output: $versionOut"
    }

    $digest = (& $CliBinary --mcp-tools-digest 2>&1 | Out-String).Trim()
    if ($digest -match '^[0-9a-f]{64}$') { Ok "mcp tools digest" $digest }
    else { Bad "mcp tools digest" "got: $digest" }

    $doctorRaw = (& $CliBinary doctor --json 2>&1 | Out-String)
    try {
        $doctor = $doctorRaw | ConvertFrom-Json
        $failedChecks = @($doctor.checks | Where-Object { $_.status -eq 'fail' } | ForEach-Object { $_.id })
        $warnCount = @($doctor.checks | Where-Object { $_.status -eq 'warn' }).Count
        if ($failedChecks.Count -eq 0) {
            Ok "doctor --json" ("fail=- warn=" + $warnCount + " total=" + $doctor.checks.Count + " (warnings expected before a real install)")
        } else {
            Bad "doctor --json" ("failed: " + ($failedChecks -join ','))
        }
    } catch {
        Bad "doctor --json" ("output did not parse as JSON: " + $_.Exception.Message)
    }

    $serviceStatus = (& $CliBinary service status 2>&1 | Out-String)
    if ($serviceStatus -match 'not installed' -and $serviceStatus -match 'scratch home') {
        Ok "service status (scratch)" "not installed, scratch home reported"
    } elseif ($serviceStatus -match 'not installed') {
        Ok "service status (scratch)" "not installed (no scratch note printed)"
    } else {
        Bad "service status (scratch)" ("unexpected: " + $serviceStatus.Trim())
    }

    $installLog = Join-Path $Scratch 'logs\install.log'
    & $CliBinary install --skip-integration *> $installLog
    $scratchLauncher = Join-Path $env:CRTALO_HOME 'bin\crtalo.exe'
    $scratchCli = Join-Path $env:CRTALO_HOME 'bin\crtalo.com'
    $scratchRun = $scratchLauncher
    if (Test-Path $scratchCli) { $scratchRun = $scratchCli }
    if ($LASTEXITCODE -eq 0 -and (Test-Path $scratchLauncher)) {
        $scratchVersion = (& $scratchRun --version 2>&1 | Out-String).Trim()
        if ($scratchVersion -like 'crtalo *') { Ok "scratch install --skip-integration" ("launcher runs: " + $scratchVersion) }
        else { Bad "scratch install --skip-integration" ("installed launcher printed: " + $scratchVersion) }
    } else {
        Bad "scratch install --skip-integration" ("see " + $installLog)
    }

    if (-not $Fixture) {
        foreach ($candidate in @(
            (Join-Path $PSScriptRoot '..\demo\region\checkout-messy.rune-canvas.json'),
            (Join-Path $PSScriptRoot '..\tests\fixtures\showcase.json'))) {
            if (Test-Path $candidate) { $Fixture = $candidate; break }
        }
    }
    if ($Fixture -and (Test-Path $Fixture)) {
        $u = [string][char]0x00FC
        $snowman = [string][char]0x2603
        $emDash = [string][char]0x2014
        $unicodeDir = Join-Path $Scratch ("draw ings " + $u + "n" + $u + "code " + $snowman)
        New-Item -ItemType Directory -Path $unicodeDir -Force | Out-Null
        $doc = Join-Path $unicodeDir ("smoke drawing " + $emDash + " " + $u + "n" + $u + "code.json")
        Copy-Item $Fixture $doc
        $svgOut = Join-Path $unicodeDir ("out test " + $u + "n" + $u + "code.svg")
        & $CliBinary --headless-document $doc --export $svgOut *> (Join-Path $Scratch 'logs\svg.log')
        if ($LASTEXITCODE -eq 0 -and (Test-Path $svgOut) -and (Get-Item $svgOut).Length -gt 0 -and (Select-String -Path $svgOut -Pattern '<svg' -Quiet)) {
            Ok "open drawing from spaces/Unicode path (SVG export)" $svgOut
        } else {
            Bad "open drawing from spaces/Unicode path (SVG export)" "export failed; see logs\svg.log in the scratch folder (run with -Keep)"
        }
        $pngOut = Join-Path $unicodeDir ("out test " + $u + "n" + $u + "code.png")
        & $CliBinary --headless-document $doc --export $pngOut *> (Join-Path $Scratch 'logs\png.log')
        if ($LASTEXITCODE -eq 0 -and (Test-Path $pngOut) -and (Get-Item $pngOut).Length -gt 24) {
            $stream = [IO.File]::OpenRead($pngOut)
            try {
                $header = New-Object byte[] 24
                [void]$stream.Read($header, 0, 24)
            } finally { $stream.Dispose() }
            $isPng = $header[0] -eq 137 -and $header[1] -eq 80 -and $header[2] -eq 78 -and $header[3] -eq 71 -and $header[12] -eq 73
            if ($isPng) {
                $width = [System.Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($header, 16))
                $height = [System.Net.IPAddress]::NetworkToHostOrder([BitConverter]::ToInt32($header, 20))
                Ok "PNG export" ("PNG " + $width + "x" + $height)
            } else {
                Bad "PNG export" "output is not a PNG"
            }
        } else {
            Bad "PNG export" "export failed; see logs\png.log in the scratch folder (run with -Keep)"
        }
    } else {
        Skp "open drawing / SVG export" "no fixture drawing found; pass -Fixture FILE"
        Skp "PNG export" "no fixture drawing found; pass -Fixture FILE"
    }

    $serviceDir = Join-Path $Scratch 'service'
    New-Item -ItemType Directory -Path $serviceDir -Force | Out-Null
    $serviceProj = Join-Path $Scratch 'service-proj'
    New-Item -ItemType Directory -Path $serviceProj -Force | Out-Null
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $tokenBytes = New-Object byte[] 32
    $rng.GetBytes($tokenBytes)
    $token = -join ($tokenBytes | ForEach-Object { $_.ToString('x2') })
    $tokenPath = Join-Path $serviceDir 'token'
    [IO.File]::WriteAllText($tokenPath, $token)

    function Invoke-ToolCall {
        param($Port, $Token, $Name, $Arguments)
        $callBody = @{ jsonrpc = '2.0'; id = 1; method = 'tools/call'; params = @{ name = $Name; arguments = $Arguments } } | ConvertTo-Json -Depth 20 -Compress
        $callHeaders = @{ Authorization = "Bearer $Token" }
        return Invoke-RestMethod -Uri "http://127.0.0.1:$Port/mcp" -Method Post -Headers $callHeaders -Body $callBody -ContentType 'application/json' -TimeoutSec 10
    }

    function Invoke-ServiceRun {
        param([switch]$WithScript)
        $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
        $listener.Start()
        $port = $listener.LocalEndpoint.Port
        $listener.Stop()
        $stdoutLog = Join-Path $Scratch ("logs\service-" + [Guid]::NewGuid().ToString('N') + ".log")
        $oldScript = $env:CRTALO_SCRIPT
        $oldEngine = $env:CRTALO_SCRIPT_ENGINE
        if ($WithScript) {
            $env:CRTALO_SCRIPT = '1'
            $env:CRTALO_SCRIPT_ENGINE = 'rust'
        } else {
            # Explicit 0: an ambient CRTALO_SCRIPT=1 must not turn the
            # off service on.
            $env:CRTALO_SCRIPT = '0'
            Remove-Item Env:CRTALO_SCRIPT_ENGINE -ErrorAction SilentlyContinue
        }
        $proc = $null
        try {
            $rawArgs = @('--serve', '--token-file', $tokenPath, '--port', "$port", '--data-dir', (Join-Path $Scratch 'service-data'))
            $argLine = ($rawArgs | ForEach-Object { Quote-Arg $_ }) -join ' '
            $proc = Start-Process -FilePath $CliBinary -WindowStyle Hidden -PassThru -ArgumentList $argLine -RedirectStandardOutput $stdoutLog -RedirectStandardError ($stdoutLog + '.err')
            $body = @{ jsonrpc = '2.0'; id = 2; method = 'tools/list'; params = @{} } | ConvertTo-Json -Compress
            $headers = @{ Authorization = "Bearer $token" }
            $result = $null
            for ($i = 0; $i -lt 50 -and -not $result; $i++) {
                try {
                    $result = Invoke-RestMethod -Uri "http://127.0.0.1:$port/mcp" -Method Post -Headers $headers -Body $body -ContentType 'application/json' -TimeoutSec 10
                } catch {
                    Start-Sleep -Milliseconds 200
                }
            }
            $evalText = $null
            $evalIsError = $false
            if ($result) {
                try {
                    $opened = Invoke-ToolCall $port $token 'canvas_open' @{ title = 'Smoke'; brief = 'platform smoke'; folder = $serviceProj }
                    $info = $opened.result.content[0].text | ConvertFrom-Json
                    $code = 'canvas.shapes({ shapes: [{ id: ''smoke-box'', kind: ''rect'', at: [10, 10], box: [120, 80], label: ''Smoke'' }] }); return [canvas.element(''smoke-box'').kind, canvas.ids().length]'
                    $scriptResult = Invoke-ToolCall $port $token 'script' @{ id = $info.id; revision = $info.revision; code = $code; on_error = 'rollback' }
                    $evalText = [string]$scriptResult.result.content[0].text
                    $evalIsError = ($scriptResult.result.isError -eq $true)
                } catch {
                    $evalText = "helper-error: " + $_.Exception.Message
                }
            }
            return [pscustomobject]@{ Tools = $result; EvalText = $evalText; EvalIsError = $evalIsError }
        } finally {
            Stop-ProcessTree $proc
            if ($null -ne $oldScript) { $env:CRTALO_SCRIPT = $oldScript } else { Remove-Item Env:CRTALO_SCRIPT -ErrorAction SilentlyContinue }
            if ($null -ne $oldEngine) { $env:CRTALO_SCRIPT_ENGINE = $oldEngine } else { Remove-Item Env:CRTALO_SCRIPT_ENGINE -ErrorAction SilentlyContinue }
        }
    }

    $offRun = Invoke-ServiceRun
    $onRun = Invoke-ServiceRun -WithScript
    $off = $offRun.Tools
    $on = $onRun.Tools
    if ($off -and $on) {
        $offMap = @{}
        foreach ($tool in $off.result.tools) { $offMap[$tool.name] = $tool }
        $onMap = @{}
        foreach ($tool in $on.result.tools) { $onMap[$tool.name] = $tool }
        $problems = @()
        if ($offMap.ContainsKey('script')) { $problems += 'script tool present with CRTALO_SCRIPT=0' }
        if (-not $onMap.ContainsKey('script')) { $problems += 'script tool missing with CRTALO_SCRIPT=1' }
        foreach ($name in $onMap.Keys) {
            if ($name -ne 'script' -and -not $offMap.ContainsKey($name)) { $problems += "unexpected extra tool with script on: $name" }
        }
        foreach ($name in $offMap.Keys) {
            if (-not $onMap.ContainsKey($name)) { $problems += "tool lost with script on: $name" }
            else {
                $offSchema = $offMap[$name].inputSchema | ConvertTo-Json -Depth 100 -Compress
                $onSchema = $onMap[$name].inputSchema | ConvertTo-Json -Depth 100 -Compress
                if ($offSchema -ne $onSchema) { $problems += "input schema changed: $name" }
            }
        }
        if ($problems.Count -eq 0) {
            Ok "service tools/list + script fallback parity" ("off=" + $offMap.Count + " on=" + $onMap.Count + " schemas-identical")
        } else {
            Bad "service tools/list + script fallback parity" ($problems -join '; ')
        }
        $evalProblems = @()
        if (-not $offRun.EvalIsError -or $offRun.EvalText -ne 'Unknown tool') {
            $evalProblems += ("off script call answered '" + $offRun.EvalText + "', expected 'Unknown tool'")
        }
        try {
            $onEval = $onRun.EvalText | ConvertFrom-Json
            if ($onEval.ok -ne $true) { $evalProblems += "script run not ok" }
            if ($onEval.engine -ne 'rust') { $evalProblems += ("script engine is '" + $onEval.engine + "', expected 'rust'") }
            if (@($onEval.value).Count -ne 2 -or $onEval.value[0] -ne 'rect' -or $onEval.value[1] -ne 1) {
                $evalProblems += "script value is not ['rect', 1]"
            }
        } catch {
            $evalProblems += ("on script result is not JSON: " + $onRun.EvalText)
        }
        if ($evalProblems.Count -eq 0) {
            Ok "script evaluation (Rust engine) + off fallback" "rust-engine evaluation returned ['rect', 1]; off service refused the call"
        } else {
            Bad "script evaluation (Rust engine) + off fallback" ($evalProblems -join '; ')
        }
    } else {
        Bad "service tools/list + script fallback parity" "isolated service did not answer tools/list"
        Bad "script evaluation (Rust engine) + off fallback" "isolated service did not answer tools/list"
    }
}
finally {
    if ($null -ne $OldCrtaloHome) { $env:CRTALO_HOME = $OldCrtaloHome }
    else { Remove-Item Env:CRTALO_HOME -ErrorAction SilentlyContinue }
    if ($Keep) {
        Write-Host "scratch kept at: $Scratch"
    } else {
        Remove-Item $Scratch -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ("== " + $script:Passed + " passed, " + $script:Failed + " failed, " + $script:Skipped + " skipped")
if ($script:Failed -gt 0) { exit 1 }
