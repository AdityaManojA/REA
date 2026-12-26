#!/usr/bin/env bash
# Packages a built Linux release: a tarball, an AppImage and a .deb, and SHA-256 sums.
# Used by the GitHub release workflow; runs on any Linux:
#   installer/package-linux.sh [--require-all] [path/to/rf]
# The binary defaults to target/release/rf (cargo build -p rf-app --release). The AppImage
# needs appimagetool (on PATH, or APPIMAGETOOL=/path/to/it; free from
# https://github.com/AppImage/appimagetool/releases) and the .deb needs cargo-deb
# (cargo install cargo-deb); each is skipped when its tool is missing, unless --require-all.
# Output goes to dist/.
set -euo pipefail

require_all=0
if [ "${1:-}" = "--require-all" ]; then
    require_all=1
    shift
fi
root=$(cd "$(dirname "$0")/.." && pwd)
built=${CARGO_TARGET_DIR:-$root/target}/release/rf
bin=${1:-$built}
if [ ! -x "$bin" ]; then
    echo "rf not found at $bin. Build first: cargo build -p rf-app --release" >&2
    exit 1
fi
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/crates/rf-app/Cargo.toml" | head -n 1)
if [ -z "$version" ]; then
    echo "could not read the version from crates/rf-app/Cargo.toml" >&2
    exit 1
fi
arch=$(uname -m)
name="rf-$version-linux-$arch"
echo "rf version $version ($arch)"

dist=$root/dist
stage=$dist/stage
rm -rf "$stage"
mkdir -p "$stage"
outputs=()

missing() {
    if [ "$require_all" = 1 ]; then
        echo "$1 not found" >&2
        exit 1
    fi
    echo "$1 not found: skipped the $2. $3"
}

# Licence texts into $1: rf's, the Rust crates', the embedded fonts' (everything under
# assets/fonts but the font files) and the icon set's.
licences() {
    mkdir -p "$1/licenses/icons"
    cp "$root/LICENSE" "$root"/THIRD-PARTY-LICENSES* "$1/"
    (cd "$root/assets/fonts" && find . -type f ! -iname '*.ttf' ! -iname '*.otf' ! -iname '*.woff' ! -iname '*.woff2') |
        while IFS= read -r f; do
            mkdir -p "$1/licenses/fonts/$(dirname "$f")"
            cp "$root/assets/fonts/$f" "$1/licenses/fonts/$f"
        done
    cp "$root/assets/icons/LUCIDE-LICENSE.txt" "$1/licenses/icons/"
}

# Tarball: rf, its menu entry, icon and file type, licences and a README.
dir=$stage/$name
mkdir -p "$dir"
install -m 755 "$bin" "$dir/rf"
cp "$root/installer/linux/rf.desktop" "$root/installer/linux/rf.xml" "$dir/"
cp "$root/assets/icon/rf-256.png" "$dir/rf.png"
licences "$dir"
cat > "$dir/README.txt" <<EOF
rf $version (portable, Linux $arch)

Run ./rf from this folder. Nothing to install; delete the folder to remove it.
Opening a .rf file: ./rf path/to/file.rf

To add rf to your applications menu and open .rf files with it (for your user only):
  install -D rf ~/.local/bin/rf
  install -D -m 644 rf.desktop ~/.local/share/applications/rf.desktop
  install -D -m 644 rf.png ~/.local/share/icons/hicolor/256x256/apps/rf.png
  install -D -m 644 rf.xml ~/.local/share/mime/packages/rf.xml
  update-mime-database ~/.local/share/mime
(~/.local/bin must be on your PATH.)

rf needs Vulkan or OpenGL graphics and fontconfig. Its dialogs use the desktop's file chooser
and zenity: install zenity if a dialog does not appear.
If rf does not start, a log is written to ~/.cache/rf/rf.log. You can also try another
graphics backend: ./rf --backend gl   (or vulkan)

Licences: LICENSE (rf, MIT), THIRD-PARTY-LICENSES.html (Rust crates),
licenses/fonts/ (licence texts of the embedded fonts), licenses/icons/ (the Lucide icon set, ISC).
Source: https://github.com/AdityaManojA/REA
EOF
tar -C "$stage" --owner=0 --group=0 --numeric-owner -czf "$dist/$name.tar.gz" "$name"
echo "Created $dist/$name.tar.gz"
outputs+=("$name.tar.gz")

# AppImage: rf needs no bundled libraries (graphics and windowing are loaded at run time;
# fontconfig and libc come from the system, as AppImages expect).
tool=${APPIMAGETOOL:-$(command -v appimagetool || true)}
if [ -n "$tool" ]; then
    app=$stage/rf.AppDir
    mkdir -p "$app/usr/bin"
    install -m 755 "$bin" "$app/usr/bin/rf"
    ln -s usr/bin/rf "$app/AppRun"
    cp "$root/installer/linux/rf.desktop" "$app/"
    cp "$root/assets/icon/rf-256.png" "$app/rf.png"
    ln -s rf.png "$app/.DirIcon"
    licences "$app/usr/share/doc/rf"
    # Extract-and-run: works without FUSE (containers, CI) when the tool is itself an AppImage.
    APPIMAGE_EXTRACT_AND_RUN=1 ARCH=$arch VERSION=$version "$tool" "$app" "$dist/$name.AppImage"
    echo "Created $dist/$name.AppImage"
    outputs+=("$name.AppImage")
else
    missing appimagetool AppImage "Get it from https://github.com/AppImage/appimagetool/releases"
fi

# .deb from the metadata in crates/rf-app/Cargo.toml (it packages target/release/rf).
if ! (cd "$root" && cargo deb --version > /dev/null 2>&1); then
    missing cargo-deb .deb "Install it with: cargo install cargo-deb"
elif ! [ "$bin" -ef "$built" ]; then
    echo "Skipped the .deb: cargo-deb packages $built, not $bin"
    [ "$require_all" = 0 ] || exit 1
else
    (cd "$root" && cargo deb -p rf-app --no-build --output "$dist/$name.deb")
    echo "Created $dist/$name.deb"
    outputs+=("$name.deb")
fi

# SHA-256 sums in the format `sha256sum -c` understands.
sums=$dist/rf-$version-SHA256SUMS.txt
(cd "$dist" && sha256sum "${outputs[@]}") > "$sums"
echo "Created $sums"
cat "$sums"
rm -rf "$stage"
