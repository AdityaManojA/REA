@echo off
rem Builds rf for the browser into web\dist (see "Run in the browser" in README.md):
rem the WebAssembly binary, its JavaScript glue (wasm-bindgen) and the page.
setlocal EnableExtensions
cd /d "%~dp0.."
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "OUT=target"
if defined CARGO_TARGET_DIR set "OUT=%CARGO_TARGET_DIR%"
cargo build -p rf-app --release --locked --target wasm32-unknown-unknown || exit /b 1
wasm-bindgen --target web --no-typescript --out-dir web\dist --out-name rf "%OUT%\wasm32-unknown-unknown\release\rf.wasm" || exit /b 1
copy /y web\index.html web\dist\ >nul
echo Built web\dist. Serve it, e.g.: python -m http.server 8080 -d web\dist
