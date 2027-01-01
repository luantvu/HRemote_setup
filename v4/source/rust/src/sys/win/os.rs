//! Vài thứ nhỏ dùng khắp phần Windows: chuỗi UTF-16, mã lỗi, gọi COM, cửa sổ.

use crate::base::*;
use crate::desktop::{rect, Rect};
use parking_lot::Mutex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::core::{GUID, PCWSTR};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Số hiệu cửa sổ, để dạng số cho dễ chuyển giữa các luồng.
pub type Wnd = usize;

pub fn hw(w: Wnd) -> HWND {
    w as HWND
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|&u| u != 0).chain([0]).collect()
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// Chuỗi tới ký tự 0 đầu tiên.
pub fn narrow(u: &[u16]) -> String {
    String::from_utf16_lossy(&u[..u.iter().position(|&c| c == 0).unwrap_or(u.len())])
}

/// Đọc chuỗi kết thúc bằng 0 do Windows trả về.
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn put_text(dst: &mut [u16], s: &str) {
    let most = dst.len() - 1;
    for (d, c) in dst[..most].iter_mut().zip(s.encode_utf16()) {
        *d = c;
    }
}

pub fn code() -> u32 {
    unsafe { GetLastError() }
}

pub fn last() -> Error {
    std::io::Error::last_os_error().into()
}

pub fn win_err(code: u32) -> Error {
    std::io::Error::from_raw_os_error(code as i32).into()
}

/// Hàm trả về 0 là hỏng.
pub fn ok(r: i32) -> Res<()> {
    if r == 0 {
        Err(last())
    } else {
        Ok(())
    }
}

/// Handle tự đóng.
pub struct Owned(pub usize);

impl Owned {
    pub fn new(h: HANDLE) -> Res<Owned> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            return Err(last());
        }
        Ok(Owned(h as usize))
    }
    pub fn h(&self) -> HANDLE {
        self.0 as HANDLE
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h()) };
    }
}

pub fn metric(i: i32) -> i32 {
    unsafe { GetSystemMetrics(i) }
}

pub fn area_of(r: &RECT) -> Rect {
    rect(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

pub const NO_RECT: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };

pub fn edges(r: Rect) -> RECT {
    RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

pub fn front() -> Wnd {
    unsafe { GetForegroundWindow() as Wnd }
}

pub fn post(w: Wnd, msg: u32, a: usize, b: isize) {
    unsafe { PostMessageW(hw(w), msg, a, b) };
}

pub fn low(l: isize) -> i32 {
    l as i16 as i32
}

pub fn high(l: isize) -> i32 {
    (l >> 16) as i16 as i32
}

pub fn set_text(w: Wnd, s: &str) {
    unsafe { SetWindowTextW(hw(w), wide(s).as_ptr()) };
}

pub fn class_name(w: Wnd) -> String {
    let mut b = [0u16; 128];
    unsafe { GetClassNameW(hw(w), b.as_mut_ptr(), b.len() as i32) };
    narrow(&b)
}

pub fn module() -> HINSTANCE {
    unsafe { GetModuleHandleW(null()) }
}

/// Vòng nhận tin của một luồng cửa sổ; before trả về true là đã lo xong tin đó.
pub fn pump(mut before: impl FnMut(&MSG) -> bool) {
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if !before(&m) {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

pub struct ClassLook {
    pub icon: HICON,
    pub cursor: PCWSTR,
    pub back: *mut c_void,
    pub style: u32,
}

pub const PLAIN: ClassLook = ClassLook { icon: null_mut(), cursor: null(), back: null_mut(), style: 0 };
pub const ARROW: ClassLook = ClassLook { cursor: IDC_ARROW, ..PLAIN };

pub fn register(name: &str, proc: WNDPROC, look: ClassLook) {
    let name = wide(name);
    unsafe {
        let c = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: module(),
            hIcon: look.icon,
            hIconSm: look.icon,
            hCursor: if look.cursor.is_null() { null_mut() } else { LoadCursorW(null_mut(), look.cursor) },
            style: look.style,
            hbrBackground: look.back,
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassExW(&c);
    }
}

/// Tạo cửa sổ; 0 là hỏng, lý do nằm trong last().
#[allow(clippy::too_many_arguments)]
pub fn create(ex: u32, class: &str, title: &str, style: u32, r: Rect, parent: Wnd, id: usize) -> Wnd {
    let (class, title) = (wide(class), wide(title));
    unsafe { CreateWindowExW(ex, class.as_ptr(), title.as_ptr(), style, r.x, r.y, r.w, r.h, hw(parent), id as HMENU, module(), null()) as Wnd }
}

/// Biểu tượng HRemote cạnh side.
pub fn app_hicon(side: i32) -> HICON {
    let art = crate::server::app_icon(side);
    unsafe { CreateIconFromResourceEx(art.as_ptr(), art.len() as u32, 1, 0x0003_0000, side, side, 0) }
}

/// Hàm lấy từ thư viện hệ thống khi cần, cho những thư viện máy có thể không có.
pub fn proc(dll: &str, name: &'static std::ffi::CStr) -> Res<usize> {
    unsafe {
        let h = LoadLibraryExW(wide(dll).as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if h.is_null() {
            return Err(last());
        }
        GetProcAddress(h, name.as_ptr() as *const u8).map(|f| f as usize).ok_or_else(last)
    }
}

/* ---- COM ---- */

/// Đối tượng COM, tự nhả khi bỏ.
pub struct Com(pub usize);

pub const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> GUID {
    GUID { data1: a, data2: b, data3: c, data4: d }
}

impl Com {
    pub fn from(p: usize) -> Option<Com> {
        (p != 0).then_some(Com(p))
    }

    pub fn create(class: &GUID, iid: &GUID) -> Option<Com> {
        let mut p: *mut c_void = null_mut();
        let hr = unsafe { CoCreateInstance(class, null_mut(), CLSCTX_INPROC_SERVER, iid, &mut p) };
        if hr != 0 {
            return None;
        }
        Com::from(p as usize)
    }

    /// Gọi hàm thứ i trong bảng hàm. Mọi tham số đều là số nguyên hay con trỏ, vừa đúng một
    /// ô 8 byte theo quy ước gọi 64 bit của Windows.
    pub fn call(&self, i: usize, a: &[usize]) -> u32 {
        type P = usize;
        unsafe {
            let f = *(*(self.0 as *const *const usize)).add(i);
            macro_rules! go {
                ($($n:literal)*) => {{
                    let f: unsafe extern "system" fn(P $(, go!(@ $n))*) -> u32 = std::mem::transmute(f);
                    f(self.0 $(, a[$n])*)
                }};
                (@ $n:literal) => { P };
            }
            match a.len() {
                0 => go!(),
                1 => go!(0),
                2 => go!(0 1),
                3 => go!(0 1 2),
                4 => go!(0 1 2 3),
                5 => go!(0 1 2 3 4),
                6 => go!(0 1 2 3 4 5),
                _ => unreachable!("COM: quá nhiều tham số"),
            }
        }
    }

    /// Hàm trả về một đối tượng khác qua tham số cuối.
    pub fn get(&self, i: usize, a: &[usize]) -> Result<Com, u32> {
        let mut p = 0usize;
        let mut all = a.to_vec();
        all.push(at(&mut p));
        match self.call(i, &all) {
            0 => Com::from(p).ok_or(0),
            hr => Err(hr),
        }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        self.call(2, &[]);
    }
}

/// Địa chỉ của biến, để đưa cho Com::call.
pub fn at<T>(v: &mut T) -> usize {
    v as *mut T as usize
}

/// VARIANT của COM trên Windows 64 bit.
#[repr(C)]
#[derive(Default)]
pub struct Variant {
    pub vt: u16,
    pad: [u16; 3],
    pub val: u64,
    more: u64,
}

pub const VT_I4: u16 = 3;
pub const VT_BSTR: u16 = 8;
pub const VT_BOOL: u16 = 11;

impl Variant {
    pub fn int(vt: u16) -> Variant {
        Variant { vt, ..Variant::default() }
    }
    pub fn yes(&self) -> bool {
        self.vt == VT_BOOL && self.val as u16 != 0
    }
}

/* ---- ô nhớ dùng chung ---- */

/// Ô nhớ nhỏ của một cửa sổ. Windows có thể gọi lại hàm cửa sổ ngay giữa một lệnh, nên
/// không bao giờ giữ ô này khi gọi sang Windows: chỉ sửa tại chỗ.
#[derive(Default)]
pub struct Slot<T>(Mutex<T>);

impl<T> Slot<T> {
    pub const fn new(v: T) -> Slot<T> {
        Slot(Mutex::new(v))
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        f(&mut self.0.lock())
    }
}

/* ---- cửa sổ chỉ dùng trong luồng tạo ra nó ---- */

/// Chủ của một cửa sổ. Windows có thể gọi lại handle ngay giữa một lệnh, nên chủ chỉ có
/// &self và giữ trạng thái trong Cell, RefCell mượn thật ngắn. None là để Windows xử lý.
pub trait Window {
    fn handle(&self, w: Wnd, msg: u32, a: usize, b: isize) -> Option<isize>;
}

thread_local! {
    static OWNERS: RefCell<HashMap<Wnd, Rc<dyn Window>>> = RefCell::default();
}

pub unsafe extern "system" fn owned_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    let owner = OWNERS.try_with(|m| m.borrow().get(&(w as Wnd)).cloned()).ok().flatten();
    if let Some(r) = owner.and_then(|o| o.handle(w as Wnd, msg, a, b)) {
        return r;
    }
    if msg == WM_NCDESTROY {
        let gone = OWNERS.try_with(|m| m.borrow_mut().remove(&(w as Wnd)));
        drop(gone);
    }
    DefWindowProcW(w, msg, a, b)
}

/// Từ lúc này tin của cửa sổ w tới owner.
pub fn own(w: Wnd, owner: Rc<dyn Window>) {
    OWNERS.with(|m| m.borrow_mut().insert(w, owner));
}

/* ---- chạy lại hàm cho từng cửa sổ ---- */

unsafe extern "system" fn each_step(w: HWND, l: LPARAM) -> i32 {
    let f = &mut *(l as *mut &mut dyn FnMut(Wnd) -> bool);
    f(w as Wnd) as i32
}

/// Đi qua các cửa sổ từ trên xuống dưới, dừng khi f trả về false.
pub fn each_window(mut f: impl FnMut(Wnd) -> bool) {
    let mut g: &mut dyn FnMut(Wnd) -> bool = &mut f;
    unsafe { EnumWindows(Some(each_step), &mut g as *mut _ as LPARAM) };
}

pub fn each_window_on(desk: *mut c_void, mut f: impl FnMut(Wnd) -> bool) {
    let mut g: &mut dyn FnMut(Wnd) -> bool = &mut f;
    unsafe { windows_sys::Win32::System::StationsAndDesktops::EnumDesktopWindows(desk, Some(each_step), &mut g as *mut _ as LPARAM) };
}

/// Các tiến trình đang chạy: (tên tệp chạy, pid). None là không hỏi được.
pub fn processes() -> Option<Vec<(String, u32)>> {
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let list = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)).ok()?;
        let mut p: PROCESSENTRY32W = std::mem::zeroed();
        p.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut out = vec![];
        let mut more = Process32FirstW(list.h(), &mut p);
        while more != 0 {
            out.push((narrow(&p.szExeFile), p.th32ProcessID));
            more = Process32NextW(list.h(), &mut p);
        }
        (code() == ERROR_NO_MORE_FILES).then_some(out)
    }
}

/// Phím vk đang giữ theo hàng tin của cửa sổ.
pub fn key_held(vk: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(vk) < 0 }
}

/// Phím hoặc nút chuột vk đang giữ ngay lúc này.
pub fn key_now(vk: i32) -> bool {
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) < 0 }
}

pub fn show_window(w: Wnd, how: SHOW_WINDOW_CMD) {
    unsafe { ShowWindow(hw(w), how) };
}

pub fn destroy(w: Wnd) {
    unsafe { DestroyWindow(hw(w)) };
}

/// Dời, đổi cỡ, xếp lớp cửa sổ mà không giành bàn phím.
pub fn place(w: Wnd, after: Wnd, r: Rect, flags: SET_WINDOW_POS_FLAGS) {
    unsafe { SetWindowPos(hw(w), hw(after), r.x, r.y, r.w, r.h, SWP_NOACTIVATE | flags) };
}

pub const TOP: Wnd = usize::MAX; // HWND_TOPMOST
pub const NOT_TOP: Wnd = usize::MAX - 1; // HWND_NOTOPMOST

pub fn timer(w: Wnd, id: usize, every: u32) {
    unsafe { SetTimer(hw(w), id, every, None) };
}

/// Tạo cửa sổ nổi không viền, tin của nó tới own(). look.style là kiểu của lớp cửa sổ.
pub fn popup(class: &str, title: &str, look: ClassLook, ex: u32, r: Rect, owner: Wnd) -> Res<Wnd> {
    register(class, Some(owned_proc), look);
    match create(ex, class, title, WS_POPUP, r, owner, 0) {
        0 => Err(last()),
        w => Ok(w),
    }
}

/// Tỉ lệ phóng của màn hình chứa vùng r, 96 là 100%.
pub fn dpi_of(r: Rect) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::HiDpi::*;
    let (mut x, mut y) = (96, 96);
    unsafe { GetDpiForMonitor(MonitorFromRect(&edges(r), MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    x.max(96) as i32
}
