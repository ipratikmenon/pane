#!/usr/bin/env bash
# Tests the reading engine on Linux and Mac against real sites. Pictures go to $OUT.
set -uo pipefail
cd "$(dirname "$0")/.."
OUT=${OUT:-/tmp/press-out}
mkdir -p "$OUT"
bad=0
cargo test --manifest-path press/Cargo.toml --color never || bad=1
cargo build --release --manifest-path press/Cargo.toml --bins --examples --color never || exit 1
P=press/target/release/press
ls -l "$P"
if [ "$(uname)" = Darwin ]; then peak() { /usr/bin/time -l "$@" 2>&1; }; else peak() { /usr/bin/time -v "$@" 2>&1; }; fi
shot() {
  local name=$1; shift
  echo "== $name"
  peak "$P" --shot "$OUT/$name.png" --stats "$@" | grep -E "^(SHOWN|HAND|FAILED|times|last|held|tape:|memory)|panicked|peak memory footprint|maximum resident|Maximum resident|Elapsed|real" || true
  [ -s "$OUT/$name.png" ] || { echo "NO PICTURE: $name"; bad=1; }
}
shot newspaper https://en.wikipedia.org/wiki/Newspaper
echo "== again"; for i in $(seq 25); do "$P" --shot /tmp/n.png --stats https://en.wikipedia.org/wiki/Newspaper 2>&1 | grep -oE 'FAILED.*|selectors.*'; done | sort | uniq -c
echo "== sheets"; for i in $(seq 12); do press/target/release/examples/sheets https://en.wikipedia.org/wiki/Newspaper; done | sort | uniq -c
shot newspaper2x --scale 2 --size 1600x1200 https://en.wikipedia.org/wiki/Newspaper
shot book https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html
shot book-dark --dark --tall 1800 https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html
shot bbc --force --tall 1800 https://www.bbc.com/news
cat > /tmp/type.html <<'END'
<!doctype html><meta charset=utf-8><title>Type</title><body style="font:16px/1.5 sans-serif;margin:16px">
<p>sans-serif: The quick brown fox jumps over the lazy dog. <b>Bold</b> <i>italic</i> <b><i>both</i></b> 0123456789</p>
<p style="font-family:serif">serif: The quick brown fox jumps over the lazy dog. <b>Bold</b> <i>italic</i> <b><i>both</i></b> 0123456789</p>
<p style="font-family:monospace">monospace: The quick brown fox jumps over. <b>Bold</b> <i>italic</i> <b><i>both</i></b> 0123456789</p>
<p style="font-family:system-ui">system-ui: The quick brown fox jumps over the lazy dog. <b>Bold</b> <span style="font-weight:600">600</span> <span style="font-weight:300">300</span> <i>italic</i> 0123456789</p>
<p style="font-family:Arial">Arial. <span style="font-family:Georgia">Georgia.</span> <span style="font-family:'Times New Roman'">Times New Roman.</span> <span style="font-family:'Courier New'">Courier New.</span> <span style="font-family:Verdana">Verdana.</span></p>
<p style="font-family:'Ubuntu Sans',Avenir Next">Ubuntu Sans or Avenir Next: The quick brown fox. <b>Bold</b> <span style="font-weight:300">300</span> <i>italic</i></p>
<p>Ελληνικά, Русский, Tiếng Việt, čšžđ, ½ × ÷ ≠ ≤ ∞ → ← ↑ ↓ ▾ ▲ • – — “quotes” ‘one’ … € £ ¥ ₹ © ® ™</p>
<p>漢字とひらがな、カタカナ。 中文简体，繁體。 한국어 텍스트. <b>漢字 太字 한국어</b> <i>漢字 斜体</i></p>
<p>Emoji: 😀 🎉 👍 🚀 ❤️ ✔ ✅ ☺ ☎ ★ ☆ ♥ ⚠ <span style="font-size:32px">😀🚀</span></p>
<p style="font-size:11px">Eleven pixels: The quick brown fox jumps over the lazy dog. illicit million</p>
<p style="font-size:13px">Thirteen pixels: The quick brown fox jumps over the lazy dog. illicit million</p>
<h1>Heading <u>underlined</u> <s>struck</s></h1>
<p style="background:#222;color:#eee;padding:8px">Light on dark: The quick brown fox jumps over the lazy dog.</p>
<button>Button</button> <input value="Field">
END
shot type --force --tall 760 --size 900x760 /tmp/type.html
shot type2x --force --scale 2 --tall 1520 --size 1800x1520 /tmp/type.html
if [ "$(uname)" = Linux ]; then
  # A system whose emoji are drawings, not pictures.
  mkdir -p /tmp/colr && curl -fsSL -o /tmp/colr/emoji.ttf https://github.com/google/fonts/raw/main/ofl/notocoloremoji/NotoColorEmoji-Regular.ttf || echo "no font to test"
  echo '<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig><include>/etc/fonts/conf.d</include><dir>/tmp/colr</dir><dir>/usr/share/fonts/truetype/dejavu</dir><cachedir>/tmp/colr/cache</cachedir></fontconfig>' > /tmp/colr/fonts.conf
  FONTCONFIG_FILE=/tmp/colr/fonts.conf shot colr --force --scale 2 --tall 1520 --size 1800x1520 /tmp/type.html
fi
echo "== certificates"
for u in https://expired.badssl.com/ https://self-signed.badssl.com/ https://wrong.host.badssl.com/ https://untrusted-root.badssl.com/; do
  "$P" --shot /tmp/no.png "$u"; [ $? = 1 ] || { echo "ACCEPTED: $u"; bad=1; }
done
"$P" --shot /tmp/no.png http://github.com/about --force
"$P" --shot /tmp/no.png https://no-such-site.invalid/
# The lists of the ad filter, by the code the browsers use.
T=$(mktemp -d); mkdir "$T/src"
cat > "$T/Cargo.toml" <<END
[package]
name = "lists"
version = "0.1.0"
edition = "2021"
[workspace]
[dependencies]
pane-press = { path = "$PWD/press" }
serde_json = "1"
adblock = { version = "0.14", default-features = false, features = ["embedded-domain-resolver", "full-regex-handling", "single-thread"] }
END
cat > "$T/src/main.rs" <<END
#![allow(dead_code)]
#[path = "$PWD/src/shields.rs"]
mod shields;
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    shields::update(&dir).unwrap();
    let s = shields::Shields::new();
    assert!(s.load(&dir) && !shields::is_stale(&dir));
    assert!(s.blocks("https://cdn.taboola.com/libtrc/x/loader.js", "https://news.example/", "script"));
    println!("LISTS good");
}
END
echo "== lists"
cargo test --quiet --manifest-path "$T/Cargo.toml" --target-dir press/target --color never 2>&1 | tail -4 || bad=1
cargo run --quiet --manifest-path "$T/Cargo.toml" --target-dir press/target --color never -- "$T/filters" || bad=1
echo "== fuzz"
press/target/release/examples/fuzz 7 40 || bad=1
exit $bad
