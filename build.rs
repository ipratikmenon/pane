//! Embeds the manifest (current Windows controls, sharp text on every display) and the icon.
use std::path::Path;

/// One entry of a compiled resource file, numbered and typed by number.
fn entry(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for n in [0xffff, kind, 0xffff, id] {
        out.extend(n.to_le_bytes());
    }
    // Version of the data, flags (movable, discardable), language, version, characteristics.
    out.extend(0u32.to_le_bytes());
    out.extend(0x1010u16.to_le_bytes());
    out.extend([0; 10]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// An `.ico` file as a `.res` file, so that no resource compiler is needed.
fn icon(ico: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    entry(&mut out, 0, 0, &[]);
    // The empty entry that opens every such file has no flags.
    out[24..].fill(0);
    let mut group = ico[..6].to_vec();
    for (i, e) in ico[6..].chunks_exact(16).take(usize::from(ico[4])).enumerate() {
        let at = |n: usize| u32::from_le_bytes(e[n..n + 4].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        entry(&mut out, 3, id, &ico[at(12)..at(12) + at(8)]);
        group.extend(&e[..12]);
        group.extend(id.to_le_bytes());
    }
    entry(&mut out, 14, 1, &group);
    out
}

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/pane.ico");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");
    let res = Path::new(&std::env::var("OUT_DIR").unwrap()).join("pane.res");
    std::fs::write(&res, icon(&std::fs::read(Path::new(&dir).join("assets/pane.ico")).unwrap())).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}