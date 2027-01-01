//! Gắn biểu tượng, thông tin phiên bản và manifest vào tệp chạy Windows.

use std::path::Path;
use std::process::Command;
use std::{env, fs};

const ICONS: [(u32, &str); 7] = [
    (256, "winres/icon256.png"),
    (64, "icons/64.png"),
    (48, "icons/48.png"),
    (32, "icons/32.png"),
    (24, "icons/24.png"),
    (20, "icons/20.png"),
    (16, "icons/16.png"),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=windows.manifest");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let here = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = env::var("OUT_DIR").unwrap();
    let (root, out) = (Path::new(&here).parent().unwrap(), Path::new(&out));
    fs::write(out.join("app.ico"), icon(root)).unwrap();
    fs::copy(Path::new(&here).join("windows.manifest"), out.join("windows.manifest")).unwrap();
    fs::write(out.join("app.rc"), script()).unwrap();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let object = out.join("app.res.o");
    let done = Command::new(format!("{arch}-w64-mingw32-windres"))
        .args(["-i", "app.rc", "-O", "coff", "-o"])
        .arg(&object)
        .current_dir(out)
        .status();
    assert!(done.is_ok_and(|s| s.success()), "không chạy được windres, cần gói mingw-w64");
    println!("cargo:rustc-link-arg={}", object.display());
}

/// Gộp các tệp PNG thành một tệp .ico.
fn icon(root: &Path) -> Vec<u8> {
    let (mut head, mut body) = (vec![0, 0, 1, 0, ICONS.len() as u8, 0], vec![]);
    for (side, name) in ICONS {
        let path = root.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let png = fs::read(&path).unwrap();
        head.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]); // 256 ghi thành 0
        head.extend((png.len() as u32).to_le_bytes());
        head.extend(((6 + 16 * ICONS.len() + body.len()) as u32).to_le_bytes());
        body.extend(png);
    }
    head.extend(body);
    head
}

fn script() -> String {
    let v = env::var("CARGO_PKG_VERSION").unwrap();
    let list = v.replace('.', ",") + ",0";
    let values = [
        ("FileDescription", "HRemote - remote control of this PC"),
        ("ProductName", "HRemote"),
        ("FileVersion", &v),
        ("ProductVersion", &v),
        ("OriginalFilename", "HRemote.exe"),
    ]
    .map(|(k, v)| format!("VALUE \"{k}\", \"{v}\\0\"\n"))
    .concat();
    format!(
        "APP ICON \"app.ico\"\n1 24 \"windows.manifest\"\n1 VERSIONINFO\nFILEVERSION {list}\nPRODUCTVERSION {list}\nFILEOS 0x40004\nFILETYPE 1\nBEGIN\n\
         BLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"040904B0\"\nBEGIN\n{values}END\nEND\n\
         BLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x409, 1200\nEND\nEND\n"
    )
}
