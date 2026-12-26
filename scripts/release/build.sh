#!/usr/bin/env bash
# Builds Raptor.app and a disk image in target/release-app.
#
#   scripts/release/build.sh
#
# Without further settings the app is signed only for this Mac ("ad hoc"). It
# runs here, but other Macs block it until the user allows it. To avoid that, set:
#
#   SIGN_AS          a "Developer ID Application: ..." identity in the keychain
#   NOTARY_PROFILE   a profile saved with `xcrun notarytool store-credentials`
#   NOTARY_KEYCHAIN  the keychain with that profile, if it is not the usual one
#   RELEASES_URL     the page that Help > Check for New Versions opens
#
# Never write any of these into the repository.
#
# The image is named after the tag or the branch, so that builds can be told apart:
# `v0.1.0` gives raptor-v0.1.0.dmg, and the branch `version-2.0` raptor-v2.0.dmg.
set -euo pipefail
cd "$(dirname "$0")/../.."

version=$(cargo metadata --format-version 1 --no-deps --locked |
    python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "raptor-ui"))')
minimum=$(sed -n 's/^MACOSX_DEPLOYMENT_TARGET = "\(.*\)"/\1/p' .cargo/config.toml)
tag=$(git describe --tags --exact-match 2>/dev/null || true)
if [ -n "${SIGN_AS:-}" ]; then
    # What others get must be what the tag says.
    [ "$tag" = "v$version" ] || { echo "Check out the tag v$version first." >&2; exit 1; }
    [ -z "$(git status --porcelain)" ] || { echo "There are changes without a commit." >&2; exit 1; }
    [ -n "${NOTARY_PROFILE:-}" ] || { echo "NOTARY_PROFILE is not set." >&2; exit 1; }
    [ -n "${RELEASES_URL:-}" ] || { echo "RELEASES_URL is not set." >&2; exit 1; }
fi

# GitHub names the tag or branch itself.
from=${GITHUB_REF_NAME:-${tag:-$(git branch --show-current)}}
case $from in
version-*) from=v${from#version-} ;;
"") from=$(git rev-parse --short HEAD) ;;
esac
# A branch such as `fix/this` would name a folder.
name=raptor-$(printf %s "$from" | tr -c 'A-Za-z0-9._-' '-')

out=$PWD/target/release-app
app=$out/Raptor.app
rm -rf "${out:?}"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out/Raptor.iconset"

# Paths of this Mac, with its user's name, would otherwise be in the program.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$PWD=/raptor"
RAPTOR_RELEASES_URL=${RELEASES_URL:-} cargo build --release --locked -p raptor-ui
cp target/release/raptor-ui "$app/Contents/MacOS/Raptor"
strip -x "$app/Contents/MacOS/Raptor"

sed "s/@VERSION@/$version/; s/@MINIMUM@/$minimum/" scripts/release/Info.plist >"$app/Contents/Info.plist"
sed -n "/@/{p;q;}" "$app/Contents/Info.plist" | grep . && { echo "Info.plist is not complete." >&2; exit 1; }
plutil -lint -s "$app/Contents/Info.plist"
python3 scripts/release/notices.py >"$app/Contents/Resources/Third-Party Licenses.txt"

sips -s format png scripts/release/icon.svg --out "$out/icon.png" >/dev/null
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        icon=icon_${size}x${size}$([ "$scale" = 2 ] && echo @2x || true).png
        sips -z $((size * scale)) $((size * scale)) "$out/icon.png" \
            --out "$out/Raptor.iconset/$icon" >/dev/null
    done
done
iconutil -c icns "$out/Raptor.iconset" -o "$app/Contents/Resources/Raptor.icns"

if [ -n "${SIGN_AS:-}" ]; then
    codesign --force --options runtime --timestamp --sign "$SIGN_AS" "$app"
else
    codesign --force --options runtime --sign - "$app"
fi
codesign --verify --strict "$app"

image=$out/$name.dmg
mkdir "$out/image"
cp -R "$app" "$out/image/"
ln -s /Applications "$out/image/Applications"
hdiutil create -quiet -volname Raptor -srcfolder "$out/image" -format UDZO "$image"
if [ -n "${SIGN_AS:-}" ]; then
    codesign --timestamp --sign "$SIGN_AS" "$image"
    xcrun notarytool submit "$image" --keychain-profile "$NOTARY_PROFILE" \
        ${NOTARY_KEYCHAIN:+--keychain "$NOTARY_KEYCHAIN"} --wait
    xcrun stapler staple "$image"
    spctl --assess --type open --context context:primary-signature "$image"
fi
rm -rf "$out/image" "$out/Raptor.iconset" "$out/icon.png"
echo "$app"
echo "$image"
