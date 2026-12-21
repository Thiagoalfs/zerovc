@echo off
setlocal EnableExtensions

set "ROOT_DIR=%~dp0.."
set "ENV_FILE=%ROOT_DIR%\deploy\.env.local"
set "COMPOSE_FILE=%ROOT_DIR%\deploy\docker-compose.local.yml"

where docker >nul 2>&1
if errorlevel 1 (
    echo [ERRO] Docker nao encontrado.
    pause
    exit /b 1
)

if exist "%ENV_FILE%" (
    docker compose --env-file "%ENV_FILE%" -f "%COMPOSE_FILE%" down
) else (
    docker compose -f "%COMPOSE_FILE%" down
)

echo.
echo Servidor ZeroVC parado. Seus dados (banco e arquivos) foram preservados.
pause
