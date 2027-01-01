//! Lỗi nặng ngoài tầm của Rust, và thư viện chỉ được nạp từ thư mục hệ thống.

use crate::journal::note_crash;
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32;

use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// Lệnh đóng gói (sign) ghi chỗ của bảng này vào đầu tệp chạy, vì trình liên kết của mingw
/// chưa làm việc đó. Nhờ bảng, Windows chỉ nạp các DLL đi kèm từ
/// System32, trước khi main chạy: tệp chạy thường nằm trong thư mục Tải xuống, và một DLL
/// lạ đặt cạnh nó không được phép chạy theo, nhất là lúc cài phần Mở khóa bằng quyền quản
/// trị.
#[link_section = ".ldcfg"]
#[used]
static LOAD_CONFIG: IMAGE_LOAD_CONFIG_DIRECTORY64 = {
    let mut c: IMAGE_LOAD_CONFIG_DIRECTORY64 = unsafe { std::mem::zeroed() };
    c.Size = size_of::<IMAGE_LOAD_CONFIG_DIRECTORY64>() as u32;
    c.DependentLoadFlags = LOAD_LIBRARY_SEARCH_SYSTEM32 as u16;
    c
};

unsafe extern "system" fn fatal(e: *const EXCEPTION_POINTERS) -> i32 {
    let r = &*(*e).ExceptionRecord;
    let base = super::os::module() as usize;
    let at = r.ExceptionAddress as usize;
    note_crash(&format!("lỗi {:#x} ở {at:#x} (HRemote.exe + {:#x})", r.ExceptionCode, at.wrapping_sub(base)));
    TerminateProcess(GetCurrentProcess(), 2);
    0
}

/// Truy cập bộ nhớ sai cũng để lại nguyên nhân rồi dừng, để tiến trình canh mở lại; không
/// hiện hộp thoại của Windows vì máy đích thường không có người ngồi.
pub fn catch_faults() {
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        SetUnhandledExceptionFilter(Some(fatal));
    }
}
