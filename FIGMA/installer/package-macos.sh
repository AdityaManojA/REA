#!/usr/bin/env bash
# Packages a built macOS release: rf.app (Info.plist, icon, licences) in a disk image, and
# SHA-256 sums. Used by the GitHub release workflow; needs macOS (lipo, sips, iconutil,
# codesign, hdiutil, all part of the system or Xcode's command line tools):
#   installer/package-macos.sh path/to/rf [path/to/rf-for-the-other-architecture]
# Two binaries (Apple silicon and Intel) become one universal app. Output goes to dist/.
#
# Signing is ad hoc (free; macOS then asks the user once to allow rf) unless these are set:
#   APPLE_CERT_P12 (a "Developer ID Application" certificate and key, .p12 as base64) and
#   APPLE_CERT_PASSWORD: the app and the disk image are signed with it (hardened runtime);
#   APPLE_ID, APPLE_TEAM_ID and APPLE_APP_PASSWORD (an app-specific password) as well: the
#   disk image is notarized by Apple and the ticket stapled to it.
set -euo pipefail

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: $0 path/to/rf [path/to/rf-for-the-other-architecture]" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$root/crates/rf-app/Cargo.toml" | head -n 1)
if [ -z "$version" ]; then
    echo "could not read the version from crates/rf-app/Cargo.toml" >&2
    exit 1
fi
dist=$root/dist
stage=$dist/stage
rm -rf "$stage"
app=$stage/dmg/rf.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

if [ $# -eq 2 ]; then
    lipo -create -output "$app/Contents/MacOS/rf" "$1" "$2"
    arch=universal
else
    cp "$1" "$app/Contents/MacOS/rf"
    arch=$(lipo -archs "$1" | tr ' ' '-')
fi
chmod 755 "$app/Contents/MacOS/rf"
lipo -info "$app/Contents/MacOS/rf"
name="rf-$version-macos-$arch"
echo "rf version $version ($arch)"

# Info.plist: bundle versions are numbers only, so a pre-release suffix is left out there.
sed "s/@VERSION@/${version%%[-+]*}/g" "$root/installer/macos/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# The icon, every size scaled from the 1024 px one.
iconset=$stage/rf.iconset
mkdir -p "$iconset"
for s in 16 32 128 256 512; do
    sips -z "$s" "$s" "$root/assets/icon/rf-1024.png" --out "$iconset/icon_${s}x${s}.png" > /dev/null
    sips -z $((s * 2)) $((s * 2)) "$root/assets/icon/rf-1024.png" --out "$iconset/icon_${s}x${s}@2x.png" > /dev/null
done
iconutil -c icns -o "$app/Contents/Resources/rf.icns" "$iconset"

# Licence texts: rf's, the Rust crates', the embedded fonts' (everything under assets/fonts
# but the font files) and the icon set's.
res=$app/Contents/Resources
cp "$root/LICENSE" "$root"/THIRD-PARTY-LICENSES* "$res/"
(cd "$root/assets/fonts" && find . -type f ! -iname '*.ttf' ! -iname '*.otf' ! -iname '*.woff' ! -iname '*.woff2') |
    while IFS= read -r f; do
        mkdir -p "$res/licenses/fonts/$(dirname "$f")"
        cp "$root/assets/fonts/$f" "$res/licenses/fonts/$f"
    done
mkdir -p "$res/licenses/icons"
cp "$root/assets/icons/LUCIDE-LICENSE.txt" "$res/licenses/icons/"

# Signing (extended attributes, e.g. from a downloaded checkout, would make codesign refuse).
# A temporary keychain holds the certificate and is deleted on exit.
xattr -cr "$app"
identity=-
keychain=
cleanup() {
    rm -f "$stage/cert.p12"
    if [ -n "$keychain" ]; then
        security delete-keychain "$keychain" || true
    fi
}
trap cleanup EXIT
if [ -n "${APPLE_CERT_P12:-}" ]; then
    keychain=rf-signing.keychain-db
    keychain_password=$(uuidgen)
    security delete-keychain "$keychain" 2> /dev/null || true
    security create-keychain -p "$keychain_password" "$keychain"
    security set-keychain-settings -lut 21600 "$keychain"
    security unlock-keychain -p "$keychain_password" "$keychain"
    printf '%s' "$APPLE_CERT_P12" | base64 --decode > "$stage/cert.p12"
    security import "$stage/cert.p12" -k "$keychain" -P "${APPLE_CERT_PASSWORD:-}" -T /usr/bin/codesign
    rm -f "$stage/cert.p12"
    security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$keychain_password" "$keychain" > /dev/null
    # shellcheck disable=SC2046 # the existing keychains, one word each
    security list-keychains -d user -s "$keychain" $(security list-keychains -d user | tr -d '"')
    identity=$(security find-identity -v -p codesigning "$keychain" | sed -n 's/.*"\(Developer ID Application: .*\)"$/\1/p' | head -n 1)
    if [ -z "$identity" ]; then
        echo "APPLE_CERT_P12 holds no Developer ID Application certificate" >&2
        exit 1
    fi
    echo "Signing with $identity"
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
else
    echo "APPLE_CERT_P12 not set: signing ad hoc (not notarized)"
    codesign --force --sign - "$app"
fi
codesign --verify --strict --verbose=2 "$app"

# Disk image: rf.app, a link to Applications to drag it onto, and a README.
ln -s /Applications "$stage/dmg/Applications"
cat > "$stage/dmg/README.txt" <<EOF
rf $version for macOS ($arch)

Install: drag rf onto Applications. Open .rf files with File > Open in rf, or drop them on its
window.

If macOS says it cannot check rf for malicious software (a build signed without an Apple
Developer ID), open System Settings > Privacy & Security and click "Open Anyway" next to the
message about rf. Or run once in Terminal: xattr -dr com.apple.quarantine /Applications/rf.app

If rf does not start, a log is written to ~/Library/Caches/rf/rf.log.
Licences: rf.app/Contents/Resources (LICENSE: rf, MIT; THIRD-PARTY-LICENSES.html: Rust crates;
licenses/fonts: the embedded fonts; licenses/icons: the Lucide icon set, ISC).
Source: https://github.com/AdityaManojA/REA
EOF
dmg=$dist/$name.dmg
rm -f "$dmg"
# hdiutil sometimes reports "Resource busy" on hosted runners; a retry gets past it.
for attempt in 1 2 3; do
    if hdiutil create -volname "rf $version" -srcfolder "$stage/dmg" -ov -format UDZO "$dmg"; then
        break
    fi
    if [ "$attempt" = 3 ]; then
        exit 1
    fi
    sleep 10
done
echo "Created $dmg"

if [ "$identity" != - ]; then
    codesign --force --timestamp --sign "$identity" "$dmg"
    if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
        result=$(xcrun notarytool submit "$dmg" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
            --password "$APPLE_APP_PASSWORD" --wait --output-format json) || true
        echo "$result"
        if ! grep -Eq '"status" *: *"Accepted"' <<< "$result"; then
            echo "Notarization was not accepted (see: xcrun notarytool log <id>)" >&2
            exit 1
        fi
        xcrun stapler staple "$dmg"
    else
        echo "APPLE_ID, APPLE_TEAM_ID or APPLE_APP_PASSWORD not set: signed but not notarized"
    fi
fi

# SHA-256 sums in the format `shasum -a 256 -c` (and `sha256sum -c`) understands.
sums=$dist/rf-$version-SHA256SUMS.txt
(cd "$dist" && shasum -a 256 "$name.dmg") > "$sums"
echo "Created $sums"
cat "$sums"
rm -rf "$stage"
