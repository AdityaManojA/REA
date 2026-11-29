@echo off
rem Builds the rf release with the MSVC toolchain and packages it: portable ZIP, SHA-256 sums and,
rem if Inno Setup is installed, the installer. Output: dist\  Log: dist\build-release-log.txt
rem Double-click to run. Does not change your default Rust toolchain.
setlocal EnableExtensions
cd /d "%~dp0"
set "ROOT=%~dp0"
set "DIST=%ROOT%dist"
set "LOG=%DIST%\build-release-log.txt"
if not exist "%DIST%" mkdir "%DIST%"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
rem An exported RUSTFLAGS or CARGO_TARGET_DIR would override .cargo\config.toml or move the exe.
set "RUSTFLAGS="
set "CARGO_TARGET_DIR="
echo START %DATE% %TIME% > "%LOG%"

echo [1/3] Checking the MSVC Rust toolchain...
echo [1/3] rustup toolchain install >> "%LOG%"
rustup toolchain install stable-x86_64-pc-windows-msvc --profile minimal >> "%LOG%" 2>&1
if errorlevel 1 goto failed

echo [2/3] Building rf in release mode. This takes several minutes the first time.
echo [2/3] cargo build %TIME% >> "%LOG%"
cargo +stable-x86_64-pc-windows-msvc build -p rf-app --release --locked >> "%LOG%" 2>&1
if errorlevel 1 goto failed

echo [3/3] Packaging...
echo [3/3] package.ps1 %TIME% >> "%LOG%"
powershell -NoProfile -ExecutionPolicy Bypass -File "%ROOT%installer\package.ps1" >> "%LOG%" 2>&1
if errorlevel 1 goto failed

echo DONE %DATE% %TIME% >> "%LOG%"
echo.
echo Finished. Files in "%DIST%":
dir /b "%DIST%"
echo.
findstr /c:"Inno Setup not found" "%LOG%"
echo Full log: "%LOG%"
pause
exit /b 0

:failed
echo FAILED with exit code %ERRORLEVEL% %DATE% %TIME% >> "%LOG%"
echo.
echo The build FAILED. Last lines of the log:
powershell -NoProfile -Command "Get-Content -LiteralPath '%LOG%' -Tail 25"
echo.
echo Full log: "%LOG%"
pause
exit /b 1
