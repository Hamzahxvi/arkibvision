<#
.SYNOPSIS
    One-click demo startup and health check for ArkibVision (2en Apps handover).
.DESCRIPTION
    Ensures a user-level Windows Scheduled Task ("ArkibVisionServer") is
    configured to run target\release\arkib-server.exe at logon with unlimited
    execution time and restart-on-failure. Checks http://127.0.0.1:8005/health
    and, if not returning HTTP 200, starts the scheduled task (fully detached
    from the calling shell's Job Object) and waits up to 15s for HTTP 200.
    Also checks LibreChat (:3080) and Ollama (:11434) and prints a clean
    green/red status summary.
#>

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$env:ARKIB_STRICT_FACE_MODEL = 'true'

$ScriptDir   = Split-Path -Parent $MyInvocation.MyCommand.Path
$ServerExe   = Join-Path $ScriptDir 'target\release\arkib-server.exe'
$TaskName    = 'ArkibVisionServer'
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

function Ensure-ArkibScheduledTask {
    param(
        [Parameter(Mandatory)][string]$Name,
        [Parameter(Mandatory)][string]$Executable,
        [Parameter(Mandatory)][string]$WorkingDirectory
    )
    $runnerScript = Join-Path $WorkingDirectory 'scripts\run-arkib.vbs'
    $currentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    $action = New-ScheduledTaskAction `
        -Execute 'wscript.exe' `
        -Argument ('//B //NoLogo "' + $runnerScript + '"') `
        -WorkingDirectory $WorkingDirectory
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $currentUser
    $principal = New-ScheduledTaskPrincipal -UserId $currentUser -LogonType Interactive -RunLevel Limited
    $settings = New-ScheduledTaskSettingsSet `
        -ExecutionTimeLimit ([TimeSpan]::Zero) `
        -AllowStartIfOnBatteries `
        -DontStopIfGoingOnBatteries `
        -RestartCount 3 `
        -RestartInterval (New-TimeSpan -Minutes 1) `
        -MultipleInstances IgnoreNew `
        -StartWhenAvailable
    $settings.IdleSettings.StopOnIdleEnd = $false

    Register-ScheduledTask `
        -TaskName $Name `
        -Action $action `
        -Trigger $trigger `
        -Principal $principal `
        -Settings $settings `
        -Description 'ArkibVision HTTP server (auto-starts at user logon and persists outside shells).' `
        -Force | Out-Null
}

Write-Host ''
Write-Host '=== ArkibVision Demo Startup & Health Check ===' -ForegroundColor Cyan

# 1. Ensure Scheduled Task is configured; start via Task Scheduler if :8005/health is not HTTP 200
$arkib = Test-HttpEndpoint -Url $ArkibUrl -TimeoutSec 2 -Require200
if (-not (Test-Path -Path $ServerExe)) {
    if ($arkib.Ok) {
        $arkibNote = "already healthy ($($arkib.Detail)), binary missing at $ServerExe"
    } else {
        $arkibNote = "binary not found at $ServerExe (run: cargo build --release)"
    }
} else {
    Ensure-ArkibScheduledTask -Name $TaskName -Executable $ServerExe -WorkingDirectory $ScriptDir

    if ($arkib.Ok) {
        $arkibNote = "already healthy ($($arkib.Detail))"
    } else {
        Write-Host "Starting $TaskName via Windows Task Scheduler..." -ForegroundColor Yellow
        try {
            Start-ScheduledTask -TaskName $TaskName -ErrorAction Stop
        } catch {
            & schtasks.exe /run /tn $TaskName | Out-Null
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
            $arkibNote = "started via Task Scheduler ($($arkib.Detail))"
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
