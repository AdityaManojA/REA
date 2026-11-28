@echo off
rem Builds rf with the standard Windows toolchain (Microsoft C++ Build Tools), then runs it.
rem Build output goes to build-log.txt, the app output to run-log.txt.
cd /d "%~dp0"
set "LOG=%~dp0build-log.txt"
set "RLOG=%~dp0run-log.txt"
set "VCDIR=%ProgramFiles(x86)%\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC"
set "RUSTFLAGS="
echo START %DATE% %TIME% > "%LOG%"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if exist "%VCDIR%" goto havevc
echo Installing Microsoft C++ Build Tools (free, several GB). Approve the Windows prompt.
echo This can take 10-30 minutes. Do not close this window.
echo Installing VS Build Tools %TIME% >> "%LOG%"
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-source-agreements --accept-package-agreements --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended" >> "%LOG%" 2>&1
echo VS-INSTALL-EXIT %ERRORLEVEL% %TIME% >> "%LOG%"
:havevc
if exist "%VCDIR%" echo VC tools present >> "%LOG%"
if not exist "%VCDIR%" echo VC tools NOT found at expected path >> "%LOG%"
rustup default stable-x86_64-pc-windows-msvc >> "%LOG%" 2>&1
echo BUILD %TIME% >> "%LOG%"
echo Building rf. This takes several minutes. Then the app starts.
cargo build -p rf-app --release >> "%LOG%" 2>&1
set RC=%ERRORLEVEL%
echo BUILD-EXIT %RC% %TIME% >> "%LOG%"
echo DONE >> "%LOG%"
if not "%RC%"=="0" goto :eof
echo START %DATE% %TIME% > "%RLOG%"
echo Starting rf. Close its window when you have looked at it.
"%~dp0target\release\rf.exe" >> "%RLOG%" 2>&1
echo EXIT %ERRORLEVEL% %TIME% >> "%RLOG%"
echo DONE >> "%RLOG%"
