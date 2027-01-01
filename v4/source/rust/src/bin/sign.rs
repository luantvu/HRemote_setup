//! Đóng gói và ký một bản HRemote để bản đang chạy tự cập nhật.
//!
//!     sign -new khoa.key            tạo khóa, in khóa công khai
//!     sign khoa.key HRemote.exe 3.0 HRemote-3.0.zip

use base64::prelude::*;
use ed25519_dalek::{Signer, SigningKey};
use hremote::base::*;
use std::fs;
use std::io::Write;

fn main() {
    if let Err(e) = work(&std::env::args().skip(1).collect::<Vec<_>>()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn work(a: &[String]) -> Res<()> {
    if let [flag, path] = a {
        if flag == "-new" {
            let seed: [u8; 32] = random(32).try_into().map_err(|_| err("không tạo được khóa"))?;
            let mut o = fs::OpenOptions::new();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            o.write(true).create_new(true).open(path)?.write_all(BASE64_STANDARD.encode(seed).as_bytes())?;
            println!("{}", BASE64_STANDARD.encode(SigningKey::from_bytes(&seed).verifying_key().as_bytes()));
            return Ok(());
        }
    }
    let [key, exe, ver, to] = a else {
        return Err(err("cách dùng: sign khoa.key HRemote.exe phiên-bản HRemote.zip"));
    };
    let bad = || err("tệp khóa không đúng");
    let seed = BASE64_STANDARD.decode(fs::read_to_string(key)?.trim()).map_err(|_| bad())?;
    let key = SigningKey::from_bytes(&seed.try_into().map_err(|_| bad())?);
    let mut exe = fs::read(exe)?;
    only_system_dlls(&mut exe).ok_or_else(|| err("tệp chạy không có bảng .ldcfg, xem sys/win/fault.rs"))?;
    let sig = key.sign(hremote::update::signed_text(ver, &exe).as_bytes());
    let sig = serde_json::json!({ "version": ver, "sig": BASE64_STANDARD.encode(sig.to_bytes()) }).to_string();
    let mut z = zip::ZipWriter::new(fs::File::create(to)?);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, b) in [("HRemote.exe", exe.as_slice()), ("HRemote.sig", sig.as_bytes())] {
        z.start_file(name, opt).map_err(|e| err(e.to_string()))?;
        z.write_all(b)?;
    }
    z.finish().map_err(|e| err(e.to_string()))?;
    Ok(())
}

/// Ghi chỗ của bảng LOAD_CONFIG (mục .ldcfg) vào đầu tệp chạy Windows, để DLL đi kèm chỉ
/// được nạp từ System32.
fn only_system_dlls(b: &mut [u8]) -> Option<()> {
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let pe = u32_at(b, 0x3C)? as usize;
    let (count, extra) = (u16_at(b, pe + 6)? as usize, u16_at(b, pe + 20)? as usize);
    let head = pe + 24;
    if b.get(pe..pe + 4)? != b"PE\0\0" || u16_at(b, head)? != 0x20B {
        return None;
    }
    let row = (0..count).map(|i| head + extra + i * 40).find(|&at| b.get(at..at + 8) == Some(b".ldcfg\0\0"))?;
    let (rva, file) = (u32_at(b, row + 12)?, u32_at(b, row + 20)? as usize);
    let size = u32_at(b, file)?; // ô đầu của bảng là cỡ của nó
    if u16_at(b, file + 78)? != 0x800 {
        return None; // DependentLoadFlags phải là LOAD_LIBRARY_SEARCH_SYSTEM32
    }
    let entry = head + 112 + 10 * 8; // IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG
    b.get_mut(entry..entry + 4)?.copy_from_slice(&rva.to_le_bytes());
    b.get_mut(entry + 4..entry + 8)?.copy_from_slice(&size.to_le_bytes());
    b.get_mut(head + 64..head + 68)?.fill(0); // tổng kiểm cũ không còn đúng; Windows không xét nó
    Some(())
}
