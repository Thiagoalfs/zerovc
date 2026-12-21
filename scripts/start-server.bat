@echo off
setlocal EnableExtensions EnableDelayedExpansion

set "ROOT_DIR=%~dp0.."
set "ENV_FILE=%ROOT_DIR%\deploy\.env.local"
set "COMPOSE_FILE=%ROOT_DIR%\deploy\docker-compose.local.yml"

where docker >nul 2>&1
if errorlevel 1 (
    echo [ERRO] Docker nao encontrado. Instale e inicie o Docker Desktop.
    pause
    exit /b 1
)

docker compose version >nul 2>&1
if errorlevel 1 (
    echo [ERRO] 'docker compose' nao disponivel. Atualize o Docker Desktop.
    pause
    exit /b 1
)

for /f "usebackq delims=" %%I in (`powershell -NoProfile -Command "$ips = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -ne '127.0.0.1' -and $_.IPAddress -notlike '169.254.*' } | Select-Object -ExpandProperty IPAddress; $r = $ips | Where-Object { $_ -like '26.*' } | Select-Object -First 1; if ($r) { $r; exit }; $t = $ips | Where-Object { $_ -like '100.*' } | Select-Object -First 1; if ($t) { $t; exit }; $l = $ips | Where-Object { $_ -match '^(192\.168\.|10\.|172\.(1[6-9]|2[0-9]|3[0-1])\.)' } | Select-Object -First 1; if ($l) { $l; exit }; '127.0.0.1'"`) do (
    set "DETECTED_IP=%%I"
)

if "%DETECTED_IP%"=="" set "DETECTED_IP=127.0.0.1"

echo IP detectado (Radmin/Tailscale/LAN): %DETECTED_IP%
set "HOST_IP="
set /p "HOST_IP=Pressione ENTER para usar %DETECTED_IP% ou digite outro IP: "
if "%HOST_IP%"=="" set "HOST_IP=%DETECTED_IP%"

if not exist "%ENV_FILE%" (
    echo Criando deploy\.env.local com segredos aleatorios...
    powershell -NoProfile -Command ^
        "function New-Hex($n) { $b = New-Object byte[] $n; [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($b); ($b | ForEach-Object { $_.ToString('x2') }) -join '' }; " ^
        "$pg = New-Hex 32; $jwt = New-Hex 32; $lkKey = 'zerovc_' + (New-Hex 6); $lkSec = New-Hex 32; " ^
        "$lines = @(" ^
        "  'HOST_IP=%HOST_IP%'," ^
        "  'PORT=8080'," ^
        "  'POSTGRES_DB=zerovc'," ^
        "  'POSTGRES_USER=zerovc_user'," ^
        "  \"POSTGRES_PASSWORD=$pg\"," ^
        "  \"JWT_SECRET=$jwt\"," ^
        "  \"LIVEKIT_API_KEY=$lkKey\"," ^
        "  \"LIVEKIT_API_SECRET=$lkSec\"," ^
        "  'LIVEKIT_PUBLIC_PORT=7880'," ^
        "  'REQUIRE_EMAIL_VERIFICATION=false'," ^
        "  'RESEND_API_KEY='," ^
        "  'RESEND_FROM_EMAIL=ZeroVC <noreply@localhost>'" ^
        "); " ^
        "[System.IO.File]::WriteAllLines('%ENV_FILE%', $lines, (New-Object System.Text.UTF8Encoding($false)))"
) else (
    powershell -NoProfile -Command ^
        "$p = '%ENV_FILE%'; $c = [System.IO.File]::ReadAllLines($p); " ^
        "if ($c -match '^HOST_IP=') { $c = $c -replace '^HOST_IP=.*', 'HOST_IP=%HOST_IP%' } else { $c += 'HOST_IP=%HOST_IP%' }; " ^
        "[System.IO.File]::WriteAllLines($p, $c, (New-Object System.Text.UTF8Encoding($false)))"
)

set "PORT=8080"
for /f "tokens=1,* delims==" %%A in ('findstr /B "PORT=" "%ENV_FILE%"') do set "PORT=%%B"

echo.
echo Iniciando ZeroVC (HOST_IP=%HOST_IP%, PORT=%PORT%)...
docker compose --env-file "%ENV_FILE%" -f "%COMPOSE_FILE%" up -d --build
if errorlevel 1 (
    echo [ERRO] Falha ao subir os containers. Verifique o Docker Desktop.
    pause
    exit /b 1
)

echo.
echo Aguardando http://127.0.0.1:%PORT%/health responder...
set "HEALTH_OK=0"
for /L %%N in (1,1,60) do (
    if "!HEALTH_OK!"=="0" (
        powershell -NoProfile -Command "try { $r = Invoke-WebRequest -UseBasicParsing -Uri 'http://127.0.0.1:%PORT%/health' -TimeoutSec 2; if ($r.StatusCode -eq 200) { exit 0 } else { exit 1 } } catch { exit 1 }" >nul 2>&1
        if not errorlevel 1 (
            set "HEALTH_OK=1"
        ) else (
            timeout /t 2 /nobreak >nul
        )
    )
)

set "SERVER_URL=http://%HOST_IP%:%PORT%"
echo %SERVER_URL%| clip

echo.
echo ============================================================
if "%HEALTH_OK%"=="1" (
    echo   ZeroVC pronto! Endereco copiado para a area de transferencia:
) else (
    echo   Aviso: /health ainda nao respondeu 200. Endereco esperado:
)
echo   ^>^>^> %SERVER_URL% ^<^<^<
echo ============================================================
echo.
pause
