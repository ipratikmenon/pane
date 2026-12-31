#!/usr/bin/env bash
# Builds and tests Pane on Linux (Ubuntu). $OUT gets pictures of the window, and $OUT/dist the program.
set -euo pipefail
cd "$(dirname "$0")/../.."
export DEBIAN_FRONTEND=noninteractive CARGO_TERM_COLOR=never
grep PRETTY /etc/os-release

sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends build-essential pkg-config libgtk-4-dev libwebkitgtk-6.0-dev \
  xvfb xauth openbox picom xdotool imagemagick x11-utils python3 dbus desktop-file-utils dpkg-dev at-spi2-core adwaita-icon-theme \
  fontconfig fonts-dejavu-core fonts-liberation fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji >/dev/null
pkg-config --modversion gtk4 webkitgtk-6.0

cargo test --manifest-path press/Cargo.toml
cargo test --manifest-path desktop/Cargo.toml

# ---- The package ----
work=$(mktemp -d)
chmod 755 "$work"
# Built among older libraries than those here: a program starts with newer ones, not with older ones.
mkdir -p "$work/shlibs/debian"
printf 'Source: pane\n\nPackage: pane\nArchitecture: amd64\n' > "$work/shlibs/debian/control"
docker run --rm -v "$PWD:$PWD" -v "$HOME:$HOME" -v "$work:$work" -w "$PWD" -e HOME="$HOME" -e PATH="$HOME/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin" -e WORK="$work" ubuntu:24.04 bash -euo pipefail -c '
  export DEBIAN_FRONTEND=noninteractive CARGO_TERM_COLOR=never
  apt-get update -qq
  apt-get install -y -qq --no-install-recommends build-essential pkg-config ca-certificates libgtk-4-dev libwebkitgtk-6.0-dev dpkg-dev xvfb xauth fonts-dejavu-core >/dev/null 2>&1
  pkg-config --modversion gtk4 webkitgtk-6.0
  cargo build --release --manifest-path desktop/Cargo.toml --target-dir desktop/target/old
  # Reads out of the program which libraries it needs, and from which version on.
  here=$PWD
  (cd "$WORK/shlibs" && dpkg-shlibdeps -O -e"$here/desktop/target/old/release/pane" | sed -n "s/^shlibs:Depends=//p" > needs)
  s=0; timeout 6 xvfb-run -a desktop/target/old/release/pane --private || s=$?
  test $s = 124 && echo "ok  it starts on Ubuntu 24.04"
'
sudo chown -R "$(id -u):$(id -g)" desktop/target "$HOME/.cargo" "$work"
bin=desktop/target/old/release/pane
version=$(sed -n 's/^version = "\(.*\)"/\1/p' desktop/Cargo.toml | head -1)
desktop-file-validate desktop/linux/pane.desktop
convert assets/logo.png -background none -resize 256x256 -gravity center -extent 256x256 -strip "$work/pane.png"

tarball="$work/pane-linux-x86_64"
mkdir -p "$tarball"
cp "$bin" desktop/linux/pane.desktop desktop/linux/apparmor LICENSE desktop/linux/README.txt "$work/pane.png" "$tarball/"
tar -C "$work" --owner=0 --group=0 --sort=name -czf "$OUT/dist/pane-linux-x86_64.tar.gz" pane-linux-x86_64

deb="$work/deb"
install -Dm755 "$bin" "$deb/usr/bin/pane"
install -Dm644 desktop/linux/pane.desktop "$deb/usr/share/applications/pane.desktop"
install -Dm644 "$work/pane.png" "$deb/usr/share/icons/hicolor/256x256/apps/pane.png"
install -Dm644 LICENSE "$deb/usr/share/doc/pane/copyright"
install -Dm644 desktop/linux/apparmor "$deb/etc/apparmor.d/pane"
needs=$(cat "$work/shlibs/needs")
test -n "$needs"
mkdir -p "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<EOF
Package: pane
Version: $version
Section: web
Priority: optional
Architecture: amd64
Maintainer: Pane <pane@users.noreply.github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $needs
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-libav, xdg-desktop-portal
Provides: www-browser
Description: small, private web browser
 Pages to read are shown by its own reading engine in very little memory,
 all others by WebKitGTK. Blocks ads and trackers, and keeps nothing from
 private windows.
EOF
echo /etc/apparmor.d/pane > "$deb/DEBIAN/conffiles"
cat > "$deb/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ] && command -v apparmor_parser >/dev/null && [ -d /sys/kernel/security/apparmor ]; then
  # An older AppArmor does not know this kind of profile, and does not need it.
  apparmor_parser -r -T -W /etc/apparmor.d/pane 2>/dev/null || true
fi
EOF
chmod 755 "$deb/DEBIAN/postinst"
package="$OUT/dist/pane_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$deb" "$package"
dpkg-deb --info "$package"
sudo apt-get install -y -qq "$package" >/dev/null
(cd "$OUT/dist" && ls -l && sha256sum *)

# ---- The real program, as it was installed ----
# Rules for all sites leave out plain numbers.
echo '127.0.0.1 news.example' | sudo tee -a /etc/hosts
# Ubuntu's own guard stays on, as on the computer of a user.
sysctl kernel.apparmor_restrict_unprivileged_userns || true
xvfb-run -a -s "-screen 0 1280x880x24 -nolisten tcp" dbus-run-session -- python3 desktop/linux/test.py /usr/bin/pane
