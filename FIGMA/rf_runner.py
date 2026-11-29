"""rf remote runner.

Run this once on the Windows machine (python rf_runner.py) and leave it running.
It watches the .runner folder next to this file for a request.json and carries out
one of a fixed list of actions on this project: build, run, stop, test, release,
screenshot, status, restart. Anything not in ACTIONS is refused, and file arguments
must stay inside this folder. Note that "restart" reloads this script from disk, and
"release" runs build-release.cmd, so whoever can write those files in this folder
can change what the runner does. Close the runner window to switch it off.

Request (written by whoever drives it):   .runner/request.json
    {"id": "any-string", "action": "build_run", "file": "optional.rf", "backend": "auto"}
Results:  .runner/status.json, .runner/alive.txt (heartbeat), .runner/log-<action>.txt,
          .runner/run-log.txt (the app's own output), .runner/screenshot.png

Only the standard library is needed. The screenshot action also needs Pillow
(pip install pillow). It asks the rf window to draw itself into an image, so it
records only that window's own pixels, even when other windows are in front.
"""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
RUN = ROOT / ".runner"
REQUEST = RUN / "request.json"
STATUS = RUN / "status.json"
ALIVE = RUN / "alive.txt"
EXE = ROOT / "target" / "release" / ("rf.exe" if os.name == "nt" else "rf")
BACKENDS = {"auto", "dx12", "vulkan", "gl"}
RUNNER_VERSION = 3
POLL_SECONDS = 1.0
JOB_TIMEOUT_SECONDS = 60 * 60

CARGO_BUILD = ["cargo", "build", "-p", "rf-app", "--release"]
CARGO_TEST = ["cargo", "test", "--workspace"]


def env():
    e = dict(os.environ)
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    e["PATH"] = cargo_bin + os.pathsep + e.get("PATH", "")
    e.pop("RUSTFLAGS", None)
    return e


def write_json(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=2), encoding="utf-8")
    os.replace(tmp, path)


class Runner:
    def __init__(self):
        self.job = None        # (Popen, request, log file handle, started, follow-up)
        self.app = None        # Popen of the running app
        self.app_log = None
        self.last = {"state": "idle"}

    # ---- status -----------------------------------------------------------
    def report(self, req, state, **extra):
        self.last = {
            "id": req.get("id"),
            "action": req.get("action"),
            "state": state,
            "runner_version": RUNNER_VERSION,
            "time": time.strftime("%Y-%m-%d %H:%M:%S"),
            "app_running": self.app_running(),
            "exe_exists": EXE.exists(),
            **extra,
        }
        write_json(STATUS, self.last)

    def app_running(self):
        return self.app is not None and self.app.poll() is None

    # ---- jobs (build / test / release) ------------------------------------
    def start_job(self, req, command, then=None):
        if self.job is not None:
            return self.report(req, "refused", reason="another job is still running")
        log = open(RUN / f"log-{req['action']}.txt", "w", encoding="utf-8", errors="replace")
        try:
            proc = subprocess.Popen(command, cwd=ROOT, env=env(), stdout=log,
                                    stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        except OSError as e:
            log.close()
            return self.report(req, "failed", reason=f"could not start {command[0]}: {e}")
        self.job = (proc, req, log, time.time(), then)
        self.report(req, "running", log=log.name)

    def poll_job(self):
        if self.job is None:
            return
        proc, req, log, started, then = self.job
        code = proc.poll()
        if code is None:
            if time.time() - started > JOB_TIMEOUT_SECONDS:
                proc.kill()
                code = proc.wait()
            else:
                return
        log.close()
        self.job = None
        seconds = round(time.time() - started)
        if code == 0 and then is not None:
            then(req, seconds)
        else:
            self.report(req, "done" if code == 0 else "failed", exit_code=code, seconds=seconds)

    # ---- the app ----------------------------------------------------------
    def stop_app(self):
        if not self.app_running():
            # An rf started by an earlier runner is not tracked here: stop it by name.
            if os.name == "nt":
                done = subprocess.run(["taskkill", "/IM", EXE.name, "/F"], capture_output=True)
                return done.returncode == 0
            return False
        self.app.terminate()
        try:
            self.app.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.app.kill()
            self.app.wait()
        return True

    def start_app(self, req, build_seconds=None):
        if not EXE.exists():
            return self.report(req, "failed", reason="rf has not been built yet; send build first")
        args = [str(EXE)]
        backend = req.get("backend", "auto")
        if backend not in BACKENDS:
            return self.report(req, "refused", reason=f"backend must be one of {sorted(BACKENDS)}")
        if backend != "auto":
            args += ["--backend", backend]
        name = req.get("file")
        if name:
            doc = (ROOT / name).resolve()
            inside = ROOT == doc.parent or ROOT in doc.parents
            if not inside or doc.suffix.lower() != ".rf" or not doc.is_file():
                return self.report(req, "refused", reason="file must be an existing .rf file inside this folder")
            args.append(str(doc))
        self.stop_app()
        if self.app_log:
            self.app_log.close()
        self.app_log = open(RUN / "run-log.txt", "w", encoding="utf-8", errors="replace")
        try:
            self.app = subprocess.Popen(args, cwd=ROOT, stdout=self.app_log,
                                        stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        except OSError as e:
            return self.report(req, "failed", reason=f"could not start rf: {e}")
        time.sleep(3)  # long enough to catch a crash at startup
        code = self.app.poll()
        extra = {} if build_seconds is None else {"build_seconds": build_seconds}
        if code is None:
            self.report(req, "done", pid=self.app.pid, **extra)
        else:
            self.report(req, "failed", reason="rf exited straight away", exit_code=code, **extra)

    def screenshot(self, req):
        if os.name != "nt":
            return self.report(req, "failed", reason="screenshots are only supported on Windows")
        if not self.app_running():
            return self.report(req, "failed", reason="rf is not running (it must be started by this runner)")
        try:
            from PIL import Image
        except ImportError:
            return self.report(req, "failed", reason="Pillow is not installed: pip install pillow")
        import ctypes
        from ctypes import wintypes
        user32 = ctypes.windll.user32
        try:
            user32.SetProcessDPIAware()
        except OSError:
            pass
        found = []
        pid = self.app.pid

        @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        def each(hwnd, _):
            owner = wintypes.DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
            if owner.value == pid and user32.IsWindowVisible(hwnd):
                found.append(hwnd)
            return True

        user32.EnumWindows(each, 0)
        if not found:
            return self.report(req, "failed", reason="could not find the rf window")
        hwnd = found[0]
        if user32.IsIconic(hwnd):
            user32.ShowWindow(hwnd, 9)  # restore if minimised
            time.sleep(0.6)
        # Ask the window to draw itself into a bitmap. This captures only rf's own
        # pixels, even when another window is in front of it; nothing else on screen
        # is read. If Windows cannot do it, fail instead of grabbing the screen.
        gdi32 = ctypes.windll.gdi32
        user32.GetWindowDC.restype = wintypes.HDC
        user32.GetWindowDC.argtypes = [wintypes.HWND]
        gdi32.CreateCompatibleDC.restype = wintypes.HDC
        gdi32.CreateCompatibleDC.argtypes = [wintypes.HDC]
        gdi32.CreateCompatibleBitmap.restype = wintypes.HBITMAP
        gdi32.CreateCompatibleBitmap.argtypes = [wintypes.HDC, ctypes.c_int, ctypes.c_int]
        gdi32.SelectObject.restype = wintypes.HGDIOBJ
        gdi32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
        gdi32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
        gdi32.DeleteDC.argtypes = [wintypes.HDC]
        user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
        user32.PrintWindow.argtypes = [wintypes.HWND, wintypes.HDC, wintypes.UINT]
        rect = wintypes.RECT()
        user32.GetWindowRect(hwnd, ctypes.byref(rect))
        width, height = rect.right - rect.left, rect.bottom - rect.top
        if width < 50 or height < 50 or width > 16384 or height > 16384:
            return self.report(req, "failed", reason="the rf window has an unusable size")

        class BITMAPINFOHEADER(ctypes.Structure):
            _fields_ = [("biSize", wintypes.DWORD), ("biWidth", wintypes.LONG),
                        ("biHeight", wintypes.LONG), ("biPlanes", wintypes.WORD),
                        ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
                        ("biSizeImage", wintypes.DWORD), ("biXPelsPerMeter", wintypes.LONG),
                        ("biYPelsPerMeter", wintypes.LONG), ("biClrUsed", wintypes.DWORD),
                        ("biClrImportant", wintypes.DWORD)]

        window_dc = user32.GetWindowDC(hwnd)
        mem_dc = gdi32.CreateCompatibleDC(window_dc)
        bitmap = gdi32.CreateCompatibleBitmap(window_dc, width, height)
        old = gdi32.SelectObject(mem_dc, bitmap)
        PW_RENDERFULLCONTENT = 2
        ok = user32.PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT)
        header = BITMAPINFOHEADER()
        header.biSize = ctypes.sizeof(BITMAPINFOHEADER)
        header.biWidth, header.biHeight = width, -height  # top-down rows
        header.biPlanes, header.biBitCount, header.biCompression = 1, 32, 0
        pixels = ctypes.create_string_buffer(width * height * 4)
        gdi32.GetDIBits.argtypes = [wintypes.HDC, wintypes.HBITMAP, wintypes.UINT, wintypes.UINT,
                                    ctypes.c_void_p, ctypes.c_void_p, wintypes.UINT]
        rows = gdi32.GetDIBits(mem_dc, bitmap, 0, height, pixels, ctypes.byref(header), 0)
        gdi32.SelectObject(mem_dc, old)
        gdi32.DeleteObject(bitmap)
        gdi32.DeleteDC(mem_dc)
        user32.ReleaseDC(hwnd, window_dc)
        if not ok or rows != height:
            return self.report(req, "failed", reason="Windows could not capture the rf window")
        image = Image.frombuffer("RGBA", (width, height), pixels.raw, "raw", "BGRA", 0, 1).convert("RGB")
        if image.getbbox() is None:
            return self.report(req, "failed", reason="the capture came back blank")
        out = RUN / "screenshot.png"
        image.save(out)
        self.report(req, "done", image=str(out), size=[width, height])

    # ---- dispatch ---------------------------------------------------------
    def handle(self, req):
        action = req.get("action")
        if action == "status":
            self.report(req, "done", job_running=self.job is not None)
        elif action == "build":
            self.start_job(req, CARGO_BUILD)
        elif action == "build_run":
            self.stop_app()  # the exe cannot be replaced while it runs
            self.start_job(req, CARGO_BUILD, then=self.start_app)
        elif action == "run":
            self.start_app(req)
        elif action == "stop":
            self.report(req, "done", stopped=self.stop_app())
        elif action == "test":
            # Optional: "package" (a crate in crates/), "filter" (a test name pattern),
            # "verbose" (one thread, show test output).
            command = ["cargo", "test"]
            package = req.get("package")
            if package is not None:
                if not isinstance(package, str) or not (ROOT / "crates" / package / "Cargo.toml").is_file() \
                        or not package.replace("-", "").isalnum():
                    return self.report(req, "refused", reason="package must be a crate folder name under crates/")
                command += ["-p", package]
            else:
                command.append("--workspace")
            command.append("--")
            pattern = req.get("filter")
            if pattern is not None:
                if not isinstance(pattern, str) or not pattern.replace("_", "").replace(":", "").isalnum():
                    return self.report(req, "refused", reason="filter may contain only letters, digits, _ and :")
                command.append(pattern)
            if req.get("verbose"):
                command += ["--test-threads=1", "--nocapture"]
            self.start_job(req, command)
        elif action == "release":
            script = ROOT / "build-release.cmd"
            if os.name != "nt" or not script.exists():
                return self.report(req, "failed", reason="build-release.cmd is only available on Windows")
            self.start_job(req, ["cmd", "/c", str(script)])
        elif action == "screenshot":
            self.screenshot(req)
        elif action == "restart":
            # Start a fresh copy of this script (picking up any update to it) and exit.
            if self.job is not None:
                return self.report(req, "refused", reason="a job is still running")
            self.stop_app()
            self.report(req, "done", note="restarting the runner")
            try:
                os.replace(REQUEST, RUN / "last-request.json")
            except OSError:
                pass
            flags = subprocess.CREATE_NEW_CONSOLE if os.name == "nt" else 0
            subprocess.Popen([sys.executable, str(Path(__file__).resolve())], cwd=ROOT, creationflags=flags)
            sys.exit(0)
        else:
            self.report(req, "refused", reason=f"unknown action; allowed: {sorted(ACTIONS)}")

    def loop(self):
        RUN.mkdir(exist_ok=True)
        print(f"rf runner watching {RUN}  (Ctrl+C to stop)")
        self.report({"action": "startup"}, "idle")
        while True:
            ALIVE.write_text(time.strftime("%Y-%m-%d %H:%M:%S"), encoding="utf-8")
            self.poll_job()
            if REQUEST.exists():
                try:
                    req = json.loads(REQUEST.read_text(encoding="utf-8-sig"))
                    if not isinstance(req, dict):
                        raise ValueError("request must be a JSON object")
                except (OSError, ValueError) as e:
                    req = {"action": "invalid"}
                    self.report(req, "refused", reason=f"unreadable request: {e}")
                else:
                    print(time.strftime("%H:%M:%S"), "request:", req.get("action"))
                    self.handle(req)
                try:
                    os.replace(REQUEST, RUN / "last-request.json")
                except OSError:
                    pass
            time.sleep(POLL_SECONDS)


ACTIONS = {"status", "build", "build_run", "run", "stop", "test", "release", "screenshot", "restart"}

if __name__ == "__main__":
    runner = Runner()
    try:
        runner.loop()
    except KeyboardInterrupt:
        runner.stop_app()
        sys.exit(0)
