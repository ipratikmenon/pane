#!/usr/bin/env bash
# Builds and tests Pane on a Mac. $OUT gets pictures of the window, and $OUT/dist the program.
set -uo pipefail
cd "$(dirname "$0")/../.."
export OUT=${OUT:-/tmp/pane-out} CARGO_TERM_COLOR=never MACOSX_DEPLOYMENT_TARGET=14.0
mkdir -p "$OUT/dist"
bad=0
say() { echo; echo "== $*"; }

say tests
cargo test --manifest-path press/Cargo.toml || bad=1
cargo test --manifest-path desktop/Cargo.toml || bad=1

say icon
T=$(mktemp -d)
mkdir "$T/Pane.iconset"
swift desktop/mac/icon.swift assets/logo.png "$T/Pane.iconset" && iconutil -c icns -o "$T/Pane.icns" "$T/Pane.iconset" || bad=1
cp "$T/Pane.iconset/icon_256x256.png" "$OUT/icon.png"

# Puts a program into an app: bundle PROGRAM FOLDER
V=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml | head -1)
bundle() {
  local a="$2/Pane.app/Contents"
  rm -rf "$2/Pane.app"
  mkdir -p "$a/MacOS" "$a/Resources"
  cp "$1" "$a/MacOS/Pane"
  cp "$T/Pane.icns" "$a/Resources/"
  cp LICENSE* "$a/Resources/" 2>/dev/null
  sed "s/VERSION/$V/" desktop/mac/Info.plist > "$a/Info.plist"
  plutil -lint "$a/Info.plist" || bad=1
  # No certificate of Apple's: the signature only says that nothing was changed since.
  codesign --force -s - --timestamp=none "$2/Pane.app" && codesign --verify --strict "$2/Pane.app" || bad=1
}

say the program, with a door for tests
export CARGO_PROFILE_DEV_OPT_LEVEL=1
cargo build --manifest-path desktop/Cargo.toml || exit 1
bundle desktop/target/debug/pane "$T/test"

say the program
rustup target add aarch64-apple-darwin x86_64-apple-darwin
for t in aarch64 x86_64; do
  cargo build --release --manifest-path desktop/Cargo.toml --target $t-apple-darwin || exit 1
done
R=desktop/target
lipo -create -output "$T/pane" $R/aarch64-apple-darwin/release/pane $R/x86_64-apple-darwin/release/pane && lipo -info "$T/pane"
# The door must not be in it.
if grep -q PANE_DOOR "$T/pane"; then echo "BAD the release has the test door"; bad=1; else echo "ok  no test door in the release"; fi
grep -q PANE_DOOR $R/debug/pane || { echo "BAD the test door is not found where it is"; bad=1; }
bundle "$T/pane" "$OUT/dist"
ditto -c -k --keepParent "$OUT/dist/Pane.app" "$OUT/dist/pane-mac.zip"
mkdir "$T/dmg" && cp -R "$OUT/dist/Pane.app" "$T/dmg/" && ln -s /Applications "$T/dmg/Applications"
hdiutil create -quiet -volname Pane -srcfolder "$T/dmg" -ov -format UDZO "$OUT/dist/pane-mac.dmg" || bad=1
ls -l "$OUT/dist"

say the window
python3 desktop/mac/test.py "$T/test/Pane.app" "$OUT/dist/Pane.app" || bad=1
rm -rf "$OUT/dist/Pane.app"
exit $bad
