@echo off
rem Starts the rf remote runner. Leave this window open while you are away.
cd /d "%~dp0"
where py >/dev/null 2>nul
if errorlevel 1 goto usepython
py -3 rf_runner.py
goto end
:usepython
python rf_runner.py
:end
echo.
echo The runner has stopped. If Python was not found, install it from python.org and run this again.
pause
