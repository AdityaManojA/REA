"""Replaces a running rf runner with a fresh one. Used once to load a new rf_runner.py."""
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
FIND_AND_STOP = (
    "Get-CimInstance Win32_Process | "
    "Where-Object { $_.CommandLine -like '*rf_runner.py*' -and $_.Name -like 'py*' } | "
    "ForEach-Object { Stop-Process -Id $_.ProcessId -Force }"
)
subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", FIND_AND_STOP], timeout=120)
time.sleep(1)
subprocess.Popen([sys.executable, str(ROOT / "rf_runner.py")], cwd=ROOT,
                 creationflags=subprocess.CREATE_NEW_CONSOLE)
print("started a new runner")
