//! Nhật ký ra tệp, và dấu vết của lần chạy bị lỗi nặng.

use crate::base::*;
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static CRASH: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    /// Lỗi trong lúc phục vụ một yêu cầu chỉ hỏng yêu cầu đó, không dừng chương trình.
    pub static SHIELDED: Cell<bool> = const { Cell::new(false) };
}

/// Chương trình không có cửa sổ dòng lệnh nên ghi nhật ký ra tệp. Nếu lần chạy trước
/// bị lỗi nặng, hàm trả về tệp chứa nguyên nhân.
pub fn start(dir: &Path) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let path = dir.join("hremote.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = fs::rename(&path, dir.join("hremote.log.old"));
    }
    journal_append(&path);
    let (now, last) = (dir.join("crash.txt"), dir.join("crash-last.txt"));
    let mut crash = None;
    if fs::metadata(&now).is_ok_and(|m| m.len() > 0) {
        let _ = fs::remove_file(&last);
        if fs::rename(&now, &last).is_ok() {
            log!("lần chạy trước bị lỗi, xem {}", last.display());
            crash = Some(last);
        }
    }
    let _ = fs::File::create(&now);
    let _ = CRASH.set(now);
    crash
}

pub fn note_crash(text: &str) {
    if let Some(p) = CRASH.get() {
        let _ = fs::write(p, text);
    }
}

/// Lỗi lập trình ở luồng nền dừng cả chương trình, để tiến trình canh mở lại một
/// bản lành thay vì chạy tiếp thiếu một phần.
pub fn catch_panics() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let text = format!(
            "HRemote {} lỗi ở luồng {}: {info}\n{}",
            crate::server::VERSION,
            thread.name().unwrap_or("?"),
            std::backtrace::Backtrace::force_capture()
        );
        log!("{text}");
        if !SHIELDED.with(|s| s.get()) && !cfg!(test) {
            note_crash(&text);
            std::process::exit(2);
        }
    }));
}
