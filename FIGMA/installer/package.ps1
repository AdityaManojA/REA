# Packages a built release: portable ZIP, SHA-256 sums and (when Inno Setup is installed) the installer.
# Used by build-release.cmd and by the GitHub release workflow. Run from anywhere:
#   powershell -NoProfile -ExecutionPolicy Bypass -File installer\package.ps1
# Expects target\release\rf.exe (cargo build -p rf-app --release). Output goes to dist\.
param(
    [string]$ExePath = "",
    [switch]$RequireInstaller
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
if (-not $ExePath) { $ExePath = Join-Path $root 'target\release\rf.exe' }
if (-not (Test-Path -LiteralPath $ExePath)) { throw "rf.exe not found at $ExePath. Build first: cargo build -p rf-app --release" }

$cargoToml = Get-Content -LiteralPath (Join-Path $root 'crates\rf-app\Cargo.toml') -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'Could not read the version from crates\rf-app\Cargo.toml' }
$version = $Matches[1]
Write-Host "rf version $version"

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$name = "rf-$version-windows-x64"
$stage = Join-Path $dist "stage\$name"
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

# Files that go into the ZIP (the installer script picks the same ones up itself).
Copy-Item -LiteralPath $ExePath -Destination (Join-Path $stage 'rf.exe')
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $stage
Get-ChildItem -LiteralPath $root -Filter 'THIRD-PARTY-LICENSES*' -File | Copy-Item -Destination $stage
$fonts = Join-Path $root 'assets\fonts'
if (Test-Path -LiteralPath $fonts) {
    $fontFiles = '.ttf', '.otf', '.woff', '.woff2'
    Get-ChildItem -LiteralPath $fonts -Recurse -File | Where-Object { $fontFiles -notcontains $_.Extension.ToLower() } | ForEach-Object {
        $rel = $_.FullName.Substring($fonts.Length).TrimStart('\')
        $target = Join-Path $stage "licenses\fonts\$rel"
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
        Copy-Item -LiteralPath $_.FullName -Destination $target
    }
}
$icons = Join-Path $stage 'licenses\icons'
New-Item -ItemType Directory -Force -Path $icons | Out-Null
Copy-Item -LiteralPath (Join-Path $root 'assets\icons\LUCIDE-LICENSE.txt') -Destination $icons
@"
rf $version (portable, Windows x64)

Run rf.exe. Nothing to install; delete the folder to remove it.
Opening a .rf file: drag it onto rf.exe, or run: rf.exe "path\to\file.rf"
(The installer from the same release also registers .rf files for double-click.)

If Windows shows "Windows protected your PC" (SmartScreen): this build is not code-signed.
Click "More info", then "Run anyway".

If the window stays blank or rf does not start, a log is written to %LOCALAPPDATA%\rf\rf.log.
You can also try a different graphics backend: rf.exe --backend dx12   (or vulkan, gl)

Licences: LICENSE (rf, MIT), THIRD-PARTY-LICENSES.html (Rust crates),
licenses\fonts\ (licence texts of the embedded fonts), licenses\icons\ (the Lucide icon set, ISC).
Source: https://github.com/AdityaManojA/REA
"@ | Set-Content -LiteralPath (Join-Path $stage 'README.txt') -Encoding UTF8

$zip = Join-Path $dist "$name.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Write-Host "Created $zip"
$outputs = @($zip)

# Installer, if Inno Setup's compiler is installed in one of its usual places.
$iscc = $null
$candidates = @(
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 7\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe'),
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 7\ISCC.exe')
)
foreach ($c in $candidates) { if ($c -and (Test-Path -LiteralPath $c)) { $iscc = $c; break } }
if (-not $iscc) { $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue; if ($cmd) { $iscc = $cmd.Source } }
if ($iscc) {
    Write-Host "Building the installer with $iscc"
    $exeFull = (Resolve-Path -LiteralPath $ExePath).Path
    & $iscc "/DAppVersion=$version" "/DExePath=$exeFull" (Join-Path $root 'installer\rf.iss')
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
    $outputs += (Join-Path $dist "rf-$version-setup-windows-x64.exe")
} elseif ($RequireInstaller) {
    throw 'Inno Setup (ISCC.exe) not found'
} else {
    Write-Host 'Inno Setup not found: skipped the installer. Get it free from https://jrsoftware.org/isdl.php (or: winget install JRSoftware.InnoSetup), then run this again.'
}

# SHA-256 sums in the format `sha256sum -c` understands.
$sums = Join-Path $dist "rf-$version-SHA256SUMS.txt"
$lines = foreach ($f in $outputs) {
    $h = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLower()
    "$h  $(Split-Path -Leaf $f)"
}
$lines | Set-Content -LiteralPath $sums -Encoding ASCII
Write-Host "Created $sums"
$lines | ForEach-Object { Write-Host $_ }
Remove-Item -LiteralPath (Join-Path $dist 'stage') -Recurse -Force
