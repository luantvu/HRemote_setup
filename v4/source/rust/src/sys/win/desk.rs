//! Màn hình, chuột, bàn phím, bộ nhớ tạm của máy Windows này.

use super::apps::*;
use super::caret::Asker;
use super::lock::{AskMsg, LockClient};
use super::os::*;
use super::refusal::{above, refused, why_hidden};
use super::tap::ScreenTap;
use crate::apps::{AppPlace, AppWindow};
use crate::base::*;
use crate::clipboard::{dib_frame, Clip};
use crate::desktop::*;
use crate::display::{ModeChange, ScreenMode, ScreenModes};
use crate::lock::{locked, LockState};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Job = Box<dyn FnOnce(&mut Gdi) + Send>;

/// Chạy mọi lệnh GDI và clipboard trên một luồng cố định, vì Windows gắn các tài nguyên đó
/// với luồng đã tạo ra chúng.
pub struct WindowsDesktop {
    calls: Mutex<Sender<Job>>,
    woke: Once,
    tap: ScreenTap,
    mons: Mutex<Option<Vec<Rect>>>, // các màn hình ở lần hỏi gần nhất
    pub asker: Asker,
    pub lock: Arc<LockClient>,
    seen: Mutex<(bool, Instant)>, // đang khóa không, và lúc hỏi
}

/// Đang là trợ giúp trong màn hình khóa, vốn làm việc trên màn hình đó.
pub static ON_HELPER: AtomicBool = AtomicBool::new(false);

pub fn on_helper() -> bool {
    ON_HELPER.load(Ordering::Relaxed)
}

/// Vùng nhớ để chụp, chỉ luồng GDI dùng.
#[derive(Default)]
pub struct Gdi {
    dc: usize,
    bitmap: usize,
    old: usize,
    bits: usize,
    w: i32,
    h: i32,
}

pub fn header(w: i32, h: i32, bits: u16) -> BITMAPINFO {
    let mut b: BITMAPINFO = unsafe { std::mem::zeroed() };
    b.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    b.bmiHeader.biWidth = w;
    b.bmiHeader.biHeight = h;
    b.bmiHeader.biPlanes = 1;
    b.bmiHeader.biBitCount = bits;
    b
}

impl Gdi {
    fn prepare(&mut self, screen: HDC, w: i32, h: i32) -> Res<()> {
        if self.bitmap != 0 && self.w == w && self.h == h {
            return Ok(());
        }
        unsafe {
            if self.bitmap != 0 {
                SelectObject(self.dc as HDC, self.old as HGDIOBJ);
                DeleteObject(self.bitmap as HGDIOBJ);
                DeleteDC(self.dc as HDC);
                self.bitmap = 0;
            }
            let bi = header(w, -h, 32);
            let dc = CreateCompatibleDC(screen);
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                DeleteDC(dc);
                return Err(err(format!("không tạo được vùng nhớ chụp màn hình {w}x{h}")));
            }
            let old = SelectObject(dc, bitmap);
            *self = Gdi { dc: dc as usize, bitmap: bitmap as usize, old: old as usize, bits: bits as usize, w, h };
        }
        Ok(())
    }

    fn blit(&mut self, r: Rect, f: &mut Frame) -> Res<()> {
        available()?;
        unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return Err(locked(Kind::NoPicture));
            }
            let done = self.prepare(screen, r.w, r.h).and_then(|_| {
                if BitBlt(self.dc as HDC, 0, 0, r.w, r.h, screen, r.x, r.y, SRCCOPY) == 0 {
                    return Err(locked(Kind::NoPicture));
                }
                GdiFlush();
                Ok(())
            });
            ReleaseDC(null_mut(), screen);
            done?;
            f.size(r.w, r.h);
            let n = f.pix.len();
            f.pix.copy_from_slice(std::slice::from_raw_parts(self.bits as *const u8, n));
        }
        Ok(())
    }
}

/// Khai báo để Windows cho biết tọa độ thật trên màn hình phóng to 125%, 150%.
pub fn dpi_aware() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            SetProcessDPIAware();
        }
    }
}

/// Báo lỗi khi Windows đang ở màn hình khóa hoặc hộp thoại UAC.
pub fn available() -> Res<()> {
    unsafe {
        let h = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if h.is_null() {
            return Err(why_hidden("", code()));
        }
        let now = desktop_name(h as usize);
        CloseDesktop(h);
        if !now.is_empty() && !now.eq_ignore_ascii_case("Default") && !on_helper() {
            return Err(why_hidden(&now, 0));
        }
    }
    Ok(())
}

pub fn desktop_name(h: usize) -> String {
    let (mut name, mut n) = ([0u16; 64], 0);
    unsafe { GetUserObjectInformationW(h as HANDLE, UOI_NAME, name.as_mut_ptr() as *mut _, size_of_val(&name) as u32, &mut n) };
    narrow(&name)
}

unsafe extern "system" fn monitor_step(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> i32 {
    (*(l as *mut Vec<Rect>)).push(area_of(&*r));
    1
}

pub fn monitors() -> Vec<Rect> {
    let mut list: Vec<Rect> = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(monitor_step), &mut list as *mut _ as LPARAM) };
    list.sort_by_key(|m| (m.x, m.y) != (0, 0)); // màn hình chính luôn có gốc (0, 0); đưa nó lên đầu
    list
}

fn send(list: &[INPUT]) -> Res<()> {
    available()?;
    // Windows bỏ qua thao tác nhắm vào cửa sổ quyền cao hơn mà SendInput vẫn báo đã nhận, nên phải
    // tự xem trước. Thao tác nhả nút, nhả phím và di con trỏ thì luôn cho qua.
    let first = &list[0];
    let (acts, by_mouse) = unsafe {
        match first.r#type {
            INPUT_KEYBOARD => (first.Anonymous.ki.dwFlags & KEYEVENTF_KEYUP == 0, false),
            _ => (first.Anonymous.mi.dwFlags & (MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_RIGHTDOWN | MOUSEEVENTF_MIDDLEDOWN | MOUSEEVENTF_WHEEL | MOUSEEVENTF_HWHEEL) != 0, true),
        }
    };
    if acts {
        above(by_mouse)?;
    }
    unsafe {
        let got = SendInput(list.len() as u32, list.as_ptr(), size_of::<INPUT>() as i32);
        if got as usize != list.len() {
            return Err(refused(list[0].r#type != INPUT_KEYBOARD, code()));
        }
    }
    Ok(())
}

pub fn mouse(x: i32, y: i32, data: i32, flags: u32) -> Res<()> {
    let mi = MOUSEINPUT { dx: x, dy: y, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(&[INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }])
}

pub fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    let ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

pub fn send_key(vk: u16, scan: u16, flags: u32) -> Res<()> {
    send(&[key_input(vk, scan, flags)])
}

const CF_FILES: u32 = 15; // CF_HDROP
const CF_TEXT: u32 = 13; // CF_UNICODETEXT
const CF_IMAGE: u32 = 8; // CF_DIB

/// Bộ nhớ tạm đang mở, tự đóng khi xong.
struct Board;

impl Board {
    fn open(busy: &str) -> Res<Board> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Ok(Board);
            }
            std::thread::sleep(ms(25)); // ứng dụng khác đang giữ
        }
        Err(err(busy))
    }

    fn put(&self, format: u32, data: &[u8]) -> Res<()> {
        unsafe {
            EmptyClipboard();
            if data.is_empty() {
                return Ok(());
            }
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if h.is_null() {
                return Err(err("máy đích không đủ bộ nhớ"));
            }
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                GlobalUnlock(h);
            }
            if p.is_null() || SetClipboardData(format, h).is_null() {
                GlobalFree(h);
                return Err(err("không ghi được vào bộ nhớ tạm"));
            }
        }
        Ok(())
    }

    fn get(&self, format: u32) -> Vec<u8> {
        unsafe {
            let h = GetClipboardData(format);
            if h.is_null() {
                return vec![];
            }
            let n = GlobalSize(h);
            let p = GlobalLock(h) as *const u8;
            if p.is_null() || n == 0 || n > 400 << 20 {
                return vec![];
            }
            let b = std::slice::from_raw_parts(p, n).to_vec();
            GlobalUnlock(h);
            b
        }
    }

    fn has(&self, format: u32) -> bool {
        unsafe { IsClipboardFormatAvailable(format) != 0 }
    }

    fn read(&self) -> Clip {
        let named = |n: &str| unsafe { RegisterClipboardFormatW(wide(n).as_ptr()) };
        let private = Clip { private: true, ..Clip::default() };
        // Trình quản lý mật khẩu dùng các dấu này để dặn đừng ghi lại nội dung.
        if ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"].iter().any(|n| self.has(named(n))) {
            return private;
        }
        for n in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
            let f = named(n);
            if self.has(f) && self.get(f).get(..4).is_some_and(|b| b == [0; 4]) {
                return private;
            }
        }
        if self.has(CF_FILES) {
            return Clip { files: dropped(&self.get(CF_FILES)), ..Clip::default() };
        }
        if self.has(CF_TEXT) {
            let b = self.get(CF_TEXT);
            if b.len() < 2 || b.len() > 2 * crate::clipboard::MAX_CLIP_TEXT {
                return Clip { unknown: b.len() > 2, ..Clip::default() };
            }
            let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            return Clip::text(narrow(&u).replace("\r\n", "\n"));
        }
        let image = if self.has(CF_IMAGE) { dib_frame(&self.get(CF_IMAGE)) } else { None };
        let unknown = image.is_none() && unsafe { CountClipboardFormats() } > 0;
        Clip { image, unknown, ..Clip::default() }
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

pub fn dropped(b: &[u8]) -> Vec<PathBuf> {
    if b.len() < 20 || b[16] == 0 {
        return vec![];
    }
    let start = u16::from_le_bytes([b[0], b[1]]) as usize;
    let units: Vec<u16> = b.get(start..).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    use std::os::windows::ffi::OsStringExt;
    let mut parts: Vec<&[u16]> = units.split(|&u| u == 0).collect();
    parts.pop(); // sau số 0 cuối cùng không còn tên nào
    parts.iter().take_while(|n| !n.is_empty()).map(|n| std::ffi::OsString::from_wide(n).into()).collect()
}

pub fn drop_list(paths: &[PathBuf]) -> Vec<u8> {
    const HEAD: u8 = 20; // DROPFILES: vị trí danh sách, điểm thả, fNC, fWide
    let mut data = vec![0; HEAD as usize];
    data[0] = HEAD;
    data[16] = 1;
    for p in paths {
        data.extend(wide_path(p).iter().flat_map(|u| u.to_le_bytes()));
    }
    data.extend([0, 0]);
    data
}

pub fn image_dib(f: &Frame) -> Vec<u8> {
    // 24 bit, dòng dưới lên trên: dạng mà mọi ứng dụng cũ mới đều đọc được.
    let stride = (f.w as usize * 3 + 3) & !3;
    let mut bi = header(f.w, f.h, 24).bmiHeader;
    bi.biSizeImage = (stride * f.h as usize) as u32;
    let n = size_of::<BITMAPINFOHEADER>();
    let mut data = vec![0; n + stride * f.h as usize];
    data[..n].copy_from_slice(unsafe { std::slice::from_raw_parts(&bi as *const _ as *const u8, n) });
    for (dst, src) in data[n..].chunks_exact_mut(stride).rev().zip(f.pix.chunks_exact(f.w as usize * 4)) {
        for (d, s) in dst.chunks_exact_mut(3).zip(src.chunks_exact(4)) {
            d.copy_from_slice(&s[..3]);
        }
    }
    data
}

impl WindowsDesktop {
    pub fn new() -> WindowsDesktop {
        dpi_aware();
        let (calls, jobs) = channel::<Job>();
        go("GDI", move || {
            let mut g = Gdi::default();
            for f in jobs {
                f(&mut g);
            }
        });
        WindowsDesktop {
            calls: Mutex::new(calls),
            woke: Once::new(),
            tap: ScreenTap::default(),
            mons: Mutex::new(None),
            asker: Asker::default(),
            lock: Arc::default(),
            seen: Mutex::new((false, long_ago())),
        }
    }

    /// Chạy f trên luồng GDI và chờ xong.
    pub fn run<T: Send>(&self, f: impl FnOnce(&mut Gdi) -> T + Send) -> T {
        let (done, got) = channel();
        let job: Box<dyn FnOnce(&mut Gdi) + Send + '_> = Box::new(move |g| {
            let _ = done.send(f(g));
        });
        // Nơi gọi đứng chờ ở dưới tới khi f chạy xong, nên những gì f mượn vẫn còn sống.
        let job: Job = unsafe { std::mem::transmute(job) };
        self.calls.lock().send(job).expect("luồng GDI đã dừng");
        got.recv().expect("luồng GDI đã dừng")
    }

    fn put_clip(&self, format: u32, data: &[u8]) -> Res<()> {
        self.run(|_| Board::open("bộ nhớ tạm đang bị ứng dụng khác giữ, hãy thử lại")?.put(format, data))
    }

    /// Quên lần hỏi trước, để lần sau hỏi lại Windows ngay.
    pub fn ask_lock_again(&self) {
        self.seen.lock().1 = long_ago();
    }
}

impl Desktop for WindowsDesktop {
    fn monitors(&self) -> Vec<Rect> {
        let list = self.run(|_| monitors());
        *self.mons.lock() = Some(list.clone());
        list
    }

    fn modes(&self, mon: i32) -> Res<ScreenModes> {
        super::modes::modes(&self.monitors(), mon)
    }

    fn set_mode(&self, mon: i32, m: ScreenMode) -> Res<ModeChange> {
        super::modes::set_mode(&self.monitors(), mon, m)
    }

    fn locked(&self) -> bool {
        if on_helper() {
            return false;
        }
        let mut m = self.seen.lock();
        if m.1.elapsed() > ms(150) {
            let now = super::lock::session_locked(super::lock::CURRENT_SESSION);
            if m.0 && !now {
                let lock = self.lock.clone();
                go("nhả màn hình khóa", move || lock.drop_pipe());
            }
            *m = (now, Instant::now());
        }
        m.0
    }

    fn lock_state(&self) -> LockState {
        self.lock.get()
    }

    fn unlock(&self, retry: bool) -> Res<()> {
        super::lock::unlock(self, retry)
    }

    fn lock_screen(&self) {
        unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() };
    }

    fn idle(&self) -> Duration {
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        unsafe {
            if GetLastInputInfo(&mut i) == 0 {
                return Duration::ZERO;
            }
            ms(GetTickCount().wrapping_sub(i.dwTime) as u64)
        }
    }

    fn capture(&self, r: Rect, f: &mut Frame) -> Res<()> {
        if self.locked() {
            return self.lock.capture(r, f);
        }
        if !on_helper() {
            let mons = self.mons.lock().clone();
            if let Some(mons) = mons {
                available()?;
                if self.tap.read(r, &mons, f) {
                    return Ok(());
                }
            }
        }
        // BitBlt chậm hơn nhiều nhưng máy nào cũng chạy, và luôn ra hình lúc này.
        self.run(|g| g.blit(r, f))
    }

    fn video(&self, w: i32, h: i32, fps: u32) -> Res<Box<dyn crate::stream::Video>> {
        super::video::open(w, h, fps)
    }

    fn changed(&self) -> Option<Arc<Signal>> {
        self.tap.changed()
    }

    fn cursor(&self) -> (i32, i32) {
        cursor()
    }

    fn caret(&self) -> Option<Rect> {
        self.asker.caret()
    }

    fn focus(&self) -> &'static str {
        if self.locked() {
            return FOCUS_UNKNOWN;
        }
        self.asker.focus()
    }

    fn scroll_at(&self, x: i32, y: i32) -> &'static str {
        if self.locked() {
            return SCROLL_UNKNOWN;
        }
        self.asker.scroll_at(x, y)
    }

    fn apps(&self) -> Vec<AppWindow> {
        if self.locked() {
            return vec![];
        }
        list_apps()
    }

    fn app_area(&self, id: u64) -> Option<(Rect, Option<AppWindow>)> {
        app_area(id as Wnd)
    }

    fn app_place(&self, id: u64) -> Res<AppPlace> {
        app_place(id as Wnd)
    }

    fn fit_app(&self, id: u64, w: f64, h: f64, wide: f64) -> Res<Rect> {
        if self.locked() {
            return Err(err("Máy đích đang khóa màn hình."));
        }
        fit_app(id as Wnd, w, h, wide)
    }

    fn restore_app(&self, p: &AppPlace) -> Res<()> {
        restore_app(p)
    }

    fn app_zoom(&self, id: u64) -> Res<(&'static str, Rect)> {
        app_zoom(id as Wnd)
    }

    fn move_to(&self, x: i32, y: i32) -> Res<()> {
        if self.locked() {
            return self.lock.act(AskMsg { a: x, b: y, ..AskMsg::op("move") });
        }
        let (left, top, w, h) = (metric(76) as i64, metric(77) as i64, metric(78) as i64, metric(79) as i64);
        if w < 1 || h < 1 {
            return Err(locked(Kind::SignIn));
        }
        // Cộng nửa điểm ảnh để phép chia của Windows không lệch sang điểm bên cạnh.
        let nx = ((x as i64 - left) * 65536 + 32768) / w;
        let ny = ((y as i64 - top) * 65536 + 32768) / h;
        mouse(nx as i32, ny as i32, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
    }

    fn button(&self, b: i32, down: bool) -> Res<()> {
        if self.locked() {
            return self.lock.act(AskMsg { b, down, ..AskMsg::op("button") });
        }
        // trái, giữa, phải: (nhả, nhấn)
        let (up, press) = [(0x0004, 0x0002), (0x0040, 0x0020), (0x0010, 0x0008)][b as usize];
        mouse(0, 0, 0, if down { press } else { up })
    }

    fn wheel(&self, dx: i32, dy: i32) -> Res<()> {
        if self.locked() {
            return self.lock.act(AskMsg { a: dx, b: dy, ..AskMsg::op("wheel") });
        }
        if dy != 0 {
            mouse(0, 0, dy, MOUSEEVENTF_WHEEL)?;
        }
        if dx != 0 {
            mouse(0, 0, dx, MOUSEEVENTF_HWHEEL)?;
        }
        Ok(())
    }

    fn key(&self, vk: u16, down: bool) -> Res<()> {
        if self.locked() {
            return self.lock.act(AskMsg { a: vk as i32, down, ..AskMsg::op("key") });
        }
        let scan = unsafe { MapVirtualKeyW(vk as u32, 0) } as u16;
        let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
        if matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B | 0x5D | 0x6F) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        send_key(vk, scan, flags)
    }

    fn type_text(&self, text: &str) -> Res<()> {
        if self.locked() {
            return self.lock.act(AskMsg { text: text.into(), ..AskMsg::op("type") });
        }
        let keys: Vec<INPUT> = text
            .encode_utf16()
            .flat_map(|u| [key_input(0, u, KEYEVENTF_UNICODE), key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        send(&keys)
    }

    fn copy_text(&self, text: &str) -> Res<()> {
        let b: Vec<u8> = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n")).iter().flat_map(|u| u.to_le_bytes()).collect();
        self.put_clip(CF_TEXT, &b)
    }

    fn copy_image(&self, f: &Frame) -> Res<()> {
        self.put_clip(CF_IMAGE, &image_dib(f))
    }

    /// Đặt đường dẫn tệp vào bộ nhớ tạm như khi chép trong File Explorer.
    fn copy_files(&self, paths: &[PathBuf]) -> Res<()> {
        self.put_clip(CF_FILES, &drop_list(paths))
    }

    fn clear_clip(&self) -> Res<()> {
        self.put_clip(0, &[])
    }

    fn wake(&self, force: bool) {
        if self.locked() {
            let _ = self.lock.act(AskMsg { down: force, ..AskMsg::op("wake") });
            return;
        }
        self.run(|_| {
            // Đặt lại đồng hồ chờ, không đổi cài đặt nguồn.
            unsafe { SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
            if force {
                self.woke.call_once(|| log!("thử bật màn hình; đang ở phiên Remote Desktop: {}", metric(SM_REMOTESESSION) != 0));
                // Màn hình đã tắt chỉ bật lại khi có thao tác chuột hoặc phím.
                let _ = mouse(1, 0, 0, MOUSEEVENTF_MOVE);
                let _ = mouse(-1, 0, 0, MOUSEEVENTF_MOVE);
            }
        });
    }

    fn clip_seq(&self) -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    fn read_clip(&self) -> Res<Clip> {
        self.run(|_| Ok(Board::open("bộ nhớ tạm đang bị ứng dụng khác giữ")?.read()))
    }
}
