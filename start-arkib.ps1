<#
.SYNOPSIS
    One-click demo startup and health check for ArkibVision (2en Apps handover).
.DESCRIPTION
    Checks http://127.0.0.1:8005/health. If not returning HTTP 200, launches
    target\release\arkib-server.exe in the background and waits up to 15s for
    /health to return 200. Also checks LibreChat (:3080) and Ollama (:11434)
    and prints a clean green/red status summary.
#>

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$ScriptDir   = Split-Path -Parent $MyInvocation.MyCommand.Path
$ServerExe   = Join-Path $ScriptDir 'target\release\arkib-server.exe'
$ArkibUrl    = 'http://127.0.0.1:8005/health'
$LibreUrl    = 'http://localhost:3080'
$OllamaUrl   = 'http://127.0.0.1:11434/api/tags'

function Test-HttpEndpoint {
    param(
        [Parameter(Mandatory)][string]$Url,
        [int]$TimeoutSec = 3,
        [switch]$Require200
    )
    try {
        $resp = Invoke-WebRequest -UseBasicParsing -Uri $Url -TimeoutSec $TimeoutSec -ErrorAction Stop
        if ($Require200) {
            return [PSCustomObject]@{ Ok = ($resp.StatusCode -eq 200); Detail = "HTTP $($resp.StatusCode)" }
        }
        return [PSCustomObject]@{ Ok = ($resp.StatusCode -ge 200 -and $resp.StatusCode -lt 500); Detail = "HTTP $($resp.StatusCode)" }
    } catch {
        $statusCode = $null
        if ($_.Exception.Response -and $_.Exception.Response.StatusCode) {
            $statusCode = [int]$_.Exception.Response.StatusCode
        }
        if ($statusCode -and (-not $Require200) -and $statusCode -ge 200 -and $statusCode -lt 500) {
            return [PSCustomObject]@{ Ok = $true; Detail = "HTTP $statusCode" }
        }
        return [PSCustomObject]@{ Ok = $false; Detail = 'unreachable' }
    }
}

Write-Host ''
Write-Host '=== ArkibVision Demo Startup & Health Check ===' -ForegroundColor Cyan

# 1. Check ArkibVision server (:8005/health); launch only if not already HTTP 200
$arkib = Test-HttpEndpoint -Url $ArkibUrl -TimeoutSec 2 -Require200
if ($arkib.Ok) {
    $arkibNote = "already healthy ($($arkib.Detail))"
} else {
    if (-not (Test-Path -Path $ServerExe)) {
        $arkibNote = "binary not found at $ServerExe (run: cargo build --release)"
    } else {
        Write-Host "Starting arkib-server.exe in the background..." -ForegroundColor Yellow
        $startedDetached = $false
        try {
            $cmdLine = '"{0}"' -f $ServerExe
            $res = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
                CommandLine      = $cmdLine
                CurrentDirectory = $ScriptDir
            } -ErrorAction Stop
            if ($res -and $res.ReturnValue -eq 0) {
                $startedDetached = $true
            }
        } catch {
            $startedDetached = $false
        }
        if (-not $startedDetached) {
            Start-Process -FilePath $ServerExe -WorkingDirectory $ScriptDir -WindowStyle Hidden | Out-Null
        }

        $deadline = (Get-Date).AddSeconds(15)
        $started  = $false
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 500
            $arkib = Test-HttpEndpoint -Url $ArkibUrl -TimeoutSec 2 -Require200
            if ($arkib.Ok) {
                $started = $true
                break
            }
        }
        if ($started) {
            $arkibNote = "started ($($arkib.Detail))"
        } else {
            $arkibNote = "timed out after 15s waiting for HTTP 200"
        }
    }
}

# 2. Check LibreChat (:3080)
$libre = Test-HttpEndpoint -Url $LibreUrl -TimeoutSec 3
$libreNote = if ($libre.Ok) { "reachable ($($libre.Detail))" } else { 'unreachable' }

# 3. Check Ollama (:11434)
$ollama = Test-HttpEndpoint -Url $OllamaUrl -TimeoutSec 3 -Require200
$ollamaNote = if ($ollama.Ok) { "reachable ($($ollama.Detail))" } else { 'unreachable' }

# 4. Print clean green/red status summary
Write-Host ''
$services = @(
    @{ Name = 'ArkibVision (:8005)'; Ok = $arkib.Ok;  Note = $arkibNote;  Url = 'http://127.0.0.1:8005/health' },
    @{ Name = 'LibreChat   (:3080)'; Ok = $libre.Ok;  Note = $libreNote;  Url = 'http://localhost:3080' },
    @{ Name = 'Ollama      (:11434)'; Ok = $ollama.Ok; Note = $ollamaNote; Url = 'http://127.0.0.1:11434' }
)

foreach ($svc in $services) {
    $badge = if ($svc.Ok) { '[ OK ]' } else { '[DOWN]' }
    $color = if ($svc.Ok) { 'Green' } else { 'Red' }
    Write-Host ("  {0} {1} - {2}" -f $badge, $svc.Name, $svc.Note) -ForegroundColor $color
}
Write-Host ''

if (-not $arkib.Ok) {
    exit 1
}
exit 0
