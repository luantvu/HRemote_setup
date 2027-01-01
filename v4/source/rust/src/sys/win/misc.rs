//! Việc lặt vặt với Windows: trông chừng tiến trình, giữ máy thức, thư mục, tự chạy.

use super::desk::{mouse, send_key};
use super::os::*;
use crate::account::Options;
use crate::base::*;
use crate::guard::Ward;
use crate::ready::may_stay_awake;
use crate::scan::FolderItem;
use parking_lot::Mutex;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::mpsc::channel;
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn open_ward(pid: u32) -> Res<Ward> {
    let h = Owned::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let h = std::sync::Arc::new(h);
    let (to, done) = channel();
    let watched = h.clone();
    go("trông tiến trình", move || {
        let mut code = 1;
        unsafe {
            WaitForSingleObject(watched.h(), INFINITE);
            GetExitCodeProcess(watched.h(), &mut code);
        }
        let _ = to.send(code);
    });
    let kill = Box::new(move || unsafe {
        if TerminateProcess(h.h(), 1) == 0 {
            log!("dừng bản đang treo: {}", last());
        }
        WaitForSingleObject(h.h(), 10_000);
    });
    Ok(Ward { done, kill })
}

/// Có cửa sổ nào trong danh sách không trả lời trong khoảng wait không.
pub fn any_stuck(list: &[Wnd], wait: Duration) -> bool {
    list.iter().any(|&w| {
        let mut out = 0;
        // Cửa sổ vừa đóng cũng làm lệnh này hỏng, nhưng với mã lỗi khác.
        w != 0 && unsafe { SendMessageTimeoutW(hw(w), WM_NULL, 0, 0, SMTO_ABORTIFHUNG, wait.as_millis() as u32, &mut out) } == 0 && code() == ERROR_TIMEOUT
    })
}

/// Nhả phím và nút chuột mà lần chạy trước đang giữ khi nó dừng.
pub fn release_stuck() {
    let held = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    // Shift, Ctrl, Alt, Windows; trái và phải
    for vk in [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C] {
        if held(vk) {
            let extended = if matches!(vk, 0xA3 | 0xA5 | 0x5B | 0x5C) { KEYEVENTF_EXTENDEDKEY } else { 0 };
            log!("nhả phím {vk:#x} còn bị giữ: {}", how(&send_key(vk as u16, 0, KEYEVENTF_KEYUP | extended)));
        }
    }
    for (vk, up) in [(0x01, MOUSEEVENTF_LEFTUP), (0x02, MOUSEEVENTF_RIGHTUP), (0x04, MOUSEEVENTF_MIDDLEUP)] {
        if held(vk) {
            let _ = mouse(0, 0, 0, up);
        }
    }
}

/// Giữ máy không tự ngủ. Windows gắn yêu cầu này với luồng đã gọi, nên luồng phải sống
/// suốt.
pub fn stay_awake(get: &dyn Fn() -> Options) {
    let mut on = false;
    loop {
        let mut p: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        let known = unsafe { GetSystemPowerStatus(&mut p) } != 0;
        let want = may_stay_awake(get(), known && p.ACLineStatus != 0);
        if want != on {
            let flags = ES_CONTINUOUS | if want { ES_SYSTEM_REQUIRED } else { 0 };
            if unsafe { SetThreadExecutionState(flags) } == 0 {
                log!("giữ máy thức: {}", last());
            } else {
                on = want;
                log!("giữ máy thức: {on}");
            }
        }
        std::thread::sleep(secs(10));
    }
}

/// Windows mặc định đếm giờ theo nấc 15,6 ms, nên chờ 15 ms có thể thành 31. Bản Go luôn
/// chạy với nấc 1 ms; thiếu nó thì con trỏ và hình tới chậm hơn.
pub fn fine_timer() {
    unsafe { windows_sys::Win32::Media::timeBeginPeriod(1) };
}

pub fn tailscale_path() -> String {
    let p = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join("Tailscale").join("tailscale.exe");
    if p.exists() {
        return p.to_string_lossy().into_owned();
    }
    "tailscale.exe".into()
}

const TAILSCALE_APP: &str = "tailscale-ipn.exe";

pub fn launch_tailscale() -> Res<()> {
    Command::new(Path::new(&tailscale_path()).with_file_name(TAILSCALE_APP)).spawn()?;
    Ok(())
}

pub fn tailscale_gone() -> bool {
    processes().is_some_and(|l| !l.iter().any(|(name, _)| name.eq_ignore_ascii_case(TAILSCALE_APP)))
}

/// Một thư mục của người dùng, đúng cả khi họ đã dời nó sang ổ khác hay OneDrive.
pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut p);
        let text = if hr == 0 { from_wide(p) } else { String::new() };
        CoTaskMemFree(p as *const _);
        (!text.is_empty()).then(|| text.into())
    }
}

pub fn download_dir() -> PathBuf {
    known(&FOLDERID_Downloads).unwrap_or_else(|| home().join("Downloads"))
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").unwrap_or_default().into()
}

pub fn scan_home(home: &Path) -> PathBuf {
    known(&FOLDERID_Documents).unwrap_or_else(|| home.join("Documents"))
}

pub fn scan_roots() -> Vec<FolderItem> {
    let mut out = vec![];
    let mut add = |name: &str, p: Option<PathBuf>| {
        if let Some(p) = p.filter(|p| p.is_dir()) {
            out.push(FolderItem { name: name.into(), path: p.to_string_lossy().into_owned() });
        }
    };
    add("Tài liệu", known(&FOLDERID_Documents));
    add("Màn hình nền", known(&FOLDERID_Desktop));
    add("Tải xuống", known(&FOLDERID_Downloads));
    add("Ảnh", known(&FOLDERID_Pictures));
    // Thư mục đám mây trên máy cũng hiện trong ứng dụng Tệp của iPhone, không cần bấm gì thêm.
    if !home().as_os_str().is_empty() {
        add("iCloud Drive", Some(home().join("iCloudDrive")));
        add("OneDrive", std::env::var_os("OneDrive").filter(|p| !p.is_empty()).map(PathBuf::from));
    }
    let mask = unsafe { GetLogicalDrives() };
    for i in (0..26u8).filter(|i| mask & 1 << i != 0) {
        let drive = format!("{}:", (b'A' + i) as char);
        let root = format!("{drive}\\");
        let at = wide(&root);
        let kind = unsafe { GetDriveTypeW(at.as_ptr()) };
        let name = match kind {
            DRIVE_CDROM => continue,
            DRIVE_REMOTE => format!("Ổ mạng {drive}"), // hỏi tên ổ mạng đang ngắt có thể treo vài chục giây
            _ => {
                let mut label = [0u16; 261];
                let ok = unsafe { GetVolumeInformationW(at.as_ptr(), label.as_mut_ptr(), label.len() as u32, null_mut(), null_mut(), null_mut(), null_mut(), 0) };
                let label = narrow(&label);
                if ok != 0 && !label.is_empty() { format!("{label} ({drive})") } else { format!("Ổ {drive}") }
            }
        };
        out.push(FolderItem { name, path: root });
    }
    out
}

pub fn hidden_folder(e: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    if e.file_name().to_string_lossy().starts_with('$') {
        return true;
    }
    e.metadata().map_or(true, |m| m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0)
}

pub fn free_space(dir: &Path) -> Option<i64> {
    let mut free = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wide_path(dir).as_ptr(), &mut free, null_mut(), null_mut()) };
    (ok != 0).then_some(free as i64)
}

pub fn show_error(text: &str) {
    message_box(text, MB_ICONERROR);
}

pub fn show_info(text: &str) {
    message_box(text, MB_ICONINFORMATION);
}

fn message_box(text: &str, icon: u32) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("HRemote").as_ptr(), icon | MB_SETFOREGROUND) };
}

pub fn hide_console(c: &mut Command) {
    c.creation_flags(CREATE_NO_WINDOW);
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn reg(args: &[&str], raw: &str) -> Res<()> {
    let mut c = Command::new("reg");
    c.args(args).raw_arg(raw);
    hide_console(&mut c);
    match c.output()?.status {
        s if s.success() => Ok(()),
        s => Err(err(s.to_string())),
    }
}

pub fn autostart() -> bool {
    reg(&["query", RUN_KEY, "/v", "HRemote"], "").is_ok()
}

pub fn set_autostart(on: bool) -> Res<()> {
    if !on {
        return reg(&["delete", RUN_KEY, "/v", "HRemote", "/f"], "");
    }
    let exe = std::env::current_exe()?;
    // reg nhận nội dung có dấu nháy ở dạng \" bên trong cặp nháy ngoài.
    reg(&["add", RUN_KEY, "/v", "HRemote", "/t", "REG_SZ", "/f"], &format!("/d \"\\\"{}\\\" -hidden\"", exe.display()))
}

pub fn open_link(url: &str) {
    if let Err(e) = Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn() {
        log!("mở trình duyệt: {e}");
    }
}

/// Các luồng đang sống và tên của chúng, cho báo cáo khi treo.
pub fn thread_report() -> String {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    let mut out = String::new();
    unsafe {
        let Ok(list) = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)) else { return out };
        let mut t: THREADENTRY32 = std::mem::zeroed();
        t.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(list.h(), &mut t);
        while more != 0 {
            if t.th32OwnerProcessID == std::process::id() {
                out += &format!("luồng {}: {}\r\n", t.th32ThreadID, thread_line(t.th32ThreadID));
            }
            more = Thread32Next(list.h(), &mut t);
        }
    }
    out
}

unsafe fn thread_line(id: u32) -> String {
    let Ok(h) = Owned::new(OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id)) else { return "không mở được".into() };
    let mut p = null_mut();
    GetThreadDescription(h.h(), &mut p);
    let name = from_wide(p);
    LocalFree(p as *mut _);
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut born, mut gone, mut kernel, mut user) = (zero, zero, zero, zero);
    GetThreadTimes(h.h(), &mut born, &mut gone, &mut kernel, &mut user);
    let ms = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) / 10_000;
    format!("{}, đã chạy {} ms", if name.is_empty() { "không tên" } else { &name }, ms(kernel) + ms(user))
}

