$ErrorActionPreference = 'Continue'
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot  = Split-Path -Parent $ScriptDir
$ServerExe = Join-Path $RepoRoot 'target\release\arkib-server.exe'
$LogDir    = Join-Path $RepoRoot 'logs'
$LogFile   = Join-Path $LogDir 'arkib-server.log'

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
Set-Location -Path $RepoRoot

$startStamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
Add-Content -Path $LogFile -Value "[$startStamp] Starting arkib-server.exe (PID wrapper: $PID)"

$p = Start-Process -FilePath $ServerExe `
    -WorkingDirectory $RepoRoot `
    -NoNewWindow `
    -Wait `
    -PassThru `
    -RedirectStandardOutput (Join-Path $LogDir 'arkib-server.out.log') `
    -RedirectStandardError  (Join-Path $LogDir 'arkib-server.err.log')

$exitStamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
Add-Content -Path $LogFile -Value "[$exitStamp] arkib-server.exe (PID $($p.Id)) exited with code $($p.ExitCode)"
exit $p.ExitCode
