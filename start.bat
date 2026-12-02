@echo off
setlocal
cd /d "%~dp0"

set "SERVER_EXE=%~dp0target\release\arkib-server.exe"
if not exist "%SERVER_EXE%" (
    where cargo >nul 2>nul
    if errorlevel 1 (
        echo [ERROR] Rust server binary not found at "%SERVER_EXE%" and Cargo is not on PATH.
        echo Install Rust from https://rustup.rs and run: cargo build --release
        pause
        exit /b 1
    )
    echo Building ArkibVision Pure-Rust server ^(cargo build --release^)...
    cargo build --release
    if errorlevel 1 (
        echo [ERROR] Cargo build failed.
        pause
        exit /b 1
    )
)

for %%I in ("%~dp0..\LibreChat") do set "LIBRECHAT_DIR=%%~fI"

echo Starting ArkibVision Pure-Rust MCP Server ^& LibreChat workspace...

REM 1. Ensure Ollama is running with memory-efficient Flash Attention + q8_0 KV cache
set "OLLAMA_FLASH_ATTENTION=1"
set "OLLAMA_KV_CACHE_TYPE=q8_0"
set "OLLAMA_NUM_PARALLEL=1"
powershell -NoProfile -Command "try { $c = New-Object System.Net.Sockets.TcpClient('127.0.0.1', 11434); $c.Close(); exit 0 } catch { exit 1 }"
if errorlevel 1 (
    where ollama >nul 2>nul
    if not errorlevel 1 (
        echo Starting Ollama server ^(FlashAttention=1, KV=q8_0, Parallel=1^)...
        powershell -NoProfile -Command "Start-Process -FilePath 'ollama' -ArgumentList 'serve' -WindowStyle Minimized"
        timeout /t 3 /nobreak >nul
    ) else (
        echo [WARNING] Ollama CLI not found on PATH.
    )
) else (
    echo Ollama is already running on port 11434.
)

REM 2. Start ArkibVision Pure-Rust MCP & Admin Server (port 8005)
powershell -NoProfile -Command "try { $c = New-Object System.Net.Sockets.TcpClient('127.0.0.1', 8005); $c.Close(); exit 0 } catch { exit 1 }"
if errorlevel 1 (
    echo Starting ArkibVision Pure-Rust MCP Service ^(port 8005^)...
    powershell -NoProfile -Command "Start-Process -FilePath '%SERVER_EXE%' -WorkingDirectory '%~dp0.' -WindowStyle Minimized"
) else (
    echo ArkibVision MCP Service is already running on port 8005.
)

REM 3. Wait for ArkibVision MCP (port 8005) before starting LibreChat
echo Waiting for ArkibVision MCP ^(port 8005^)...
powershell -NoProfile -Command ^
  "for ($i = 0; $i -lt 30; $i++) {" ^
  "  try { $c = New-Object System.Net.Sockets.TcpClient('127.0.0.1', 8005); $c.Close(); break } catch { Start-Sleep -Milliseconds 300 }" ^
  "}"

REM 4. Ensure LibreChat (port 3080) is running
REM On Windows Docker Desktop, LibreChat's existing Linux volumes are owned by root (0:0);
REM setting UID=0 / GID=0 silences Compose warnings while preserving volume write permissions.
if not defined UID set "UID=0"
if not defined GID set "GID=0"
set "DOCKER_DESKTOP_EXE=%ProgramFiles%\Docker\Docker\Docker Desktop.exe"
powershell -NoProfile -Command "try { $c = New-Object System.Net.Sockets.TcpClient('127.0.0.1', 3080); $c.Close(); exit 0 } catch { exit 1 }"
if errorlevel 1 (
    if exist "%LIBRECHAT_DIR%\docker-compose.yml" (
        call :ensure_docker
        if errorlevel 1 (
            pause
            exit /b 1
        )
        echo Starting LibreChat ^(port 3080^)...
        pushd "%LIBRECHAT_DIR%"
        docker compose up -d
        if errorlevel 1 (
            popd
            echo [ERROR] Failed to start LibreChat via docker compose.
            pause
            exit /b 1
        )
        popd
    ) else (
        echo [WARNING] LibreChat not running on port 3080 and "%LIBRECHAT_DIR%\docker-compose.yml" not found.
    )
) else (
    echo LibreChat is already running on port 3080.
)

REM 5. Wait for LibreChat (port 3080) and open in browser
echo Waiting for LibreChat to become ready...
powershell -NoProfile -Command ^
  "$ready = $false;" ^
  "for ($i = 0; $i -lt 60; $i++) {" ^
  "  try { $r = Invoke-WebRequest -UseBasicParsing -Uri 'http://127.0.0.1:3080/' -TimeoutSec 2; if ($r.StatusCode -ge 200 -and $r.StatusCode -lt 500) { $ready = $true; break } } catch {}" ^
  "  Start-Sleep -Seconds 1" ^
  "}" ^
  "if ($ready) { Start-Process 'http://localhost:3080' } else { Write-Host '[ERROR] LibreChat did not respond on port 3080 within 60s.' }"

echo Done. Use stop.bat to close ArkibVision MCP.
exit /b 0

:ensure_docker
docker info >nul 2>nul
if not errorlevel 1 exit /b 0
if not exist "%DOCKER_DESKTOP_EXE%" (
    echo [ERROR] Docker Engine is not running and Docker Desktop was not found at "%DOCKER_DESKTOP_EXE%".
    echo Please start Docker Desktop manually and re-run start.bat.
    exit /b 1
)
echo Docker Engine is not running. Starting Docker Desktop...
powershell -NoProfile -Command "if (-not (Get-Process -Name 'Docker Desktop' -ErrorAction SilentlyContinue)) { Start-Process -FilePath 'explorer.exe' -ArgumentList ('\"' + $env:DOCKER_DESKTOP_EXE + '\"') }"
echo Waiting for Docker Engine to become ready ^(up to 90s^)...
powershell -NoProfile -Command ^
  "$ok = $false;" ^
  "for ($i = 0; $i -lt 45; $i++) {" ^
  "  docker info *>$null; if ($LASTEXITCODE -eq 0) { $ok = $true; break }" ^
  "  Start-Sleep -Seconds 2" ^
  "}" ^
  "if (-not $ok) { exit 1 }"
if errorlevel 1 (
    echo [ERROR] Docker Engine did not become ready within 90s.
    echo Please wait until Docker Desktop shows "Engine running", then re-run start.bat.
    exit /b 1
)
exit /b 0
