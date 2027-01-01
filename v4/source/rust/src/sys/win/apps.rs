//! Tìm, thu nhỏ và trả lại cửa sổ của ứng dụng khác.

use super::caret::hung;
use super::desk::{header, mouse};
use super::os::*;
use super::refusal::{higher_owner, image_name};
use crate::apps::{app_gone, app_hung, app_low, app_size, join_rects, AppPlace, AppWindow};
use crate::base::*;
use crate::desktop::{rect, Rect, ZOOM_KEYS, ZOOM_SHIFT, ZOOM_WHEEL};
use crate::lock::admin_window;
use base64::prelude::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn exists(w: Wnd) -> bool {
    unsafe { IsWindow(hw(w)) != 0 }
}
pub fn visible(w: Wnd) -> bool {
    unsafe { IsWindowVisible(hw(w)) != 0 }
}
pub fn iconic(w: Wnd) -> bool {
    unsafe { IsIconic(hw(w)) != 0 }
}
pub fn zoomed(w: Wnd) -> bool {
    unsafe { IsZoomed(hw(w)) != 0 }
}

/// (kiểu, kiểu mở rộng) của cửa sổ.
pub fn window_style(w: Wnd) -> (u32, u32) {
    unsafe { (GetWindowLongPtrW(hw(w), GWL_STYLE) as u32, GetWindowLongPtrW(hw(w), GWL_EXSTYLE) as u32) }
}

/// (pid, luồng) của cửa sổ.
pub fn window_pid(w: Wnd) -> (u32, u32) {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(hw(w), &mut pid) };
    (pid, thread)
}

pub fn window_title(w: Wnd) -> String {
    let mut b = [0u16; 256];
    unsafe { GetWindowTextW(hw(w), b.as_mut_ptr(), b.len() as i32) };
    narrow(&b)
}

/// Khung Windows dùng khi đặt cửa sổ; seen_bounds bỏ phần viền trong suốt mà Windows 10
/// trở lên để quanh cửa sổ.
pub fn outer(w: Wnd) -> Rect {
    let mut r = NO_RECT;
    unsafe { GetWindowRect(hw(w), &mut r) };
    area_of(&r)
}

pub fn seen_bounds(w: Wnd) -> Rect {
    let mut r = NO_RECT;
    let hr = unsafe { DwmGetWindowAttribute(hw(w), DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) };
    if hr == 0 && r.right > r.left && r.bottom > r.top {
        return area_of(&r);
    }
    outer(w)
}

/// true với cửa sổ Windows giấu đi, như ứng dụng Store đang ngủ hoặc cửa sổ ở màn hình ảo
/// khác.
pub fn cloaked(w: Wnd) -> bool {
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(hw(w), DWMWA_CLOAKED as u32, &mut v as *mut _ as *mut _, 4) };
    v != 0
}

/// Chọn đúng những cửa sổ có mặt trên thanh tác vụ, trừ của HRemote.
pub fn is_app(w: Wnd) -> bool {
    if !visible(w) {
        return false;
    }
    let (_, ex) = window_style(w);
    let owned = unsafe { !GetWindow(hw(w), GW_OWNER).is_null() };
    if ex & WS_EX_APPWINDOW == 0 && (owned || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0) {
        return false;
    }
    if matches!(class_name(w).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow") {
        return false;
    }
    window_pid(w).0 != std::process::id() && !window_title(w).is_empty() && !cloaked(w)
}

pub fn app_windows(most: usize) -> Vec<Wnd> {
    let mut found = vec![];
    each_window(|w| {
        if is_app(w) {
            found.push(w);
        }
        found.len() < most
    });
    found
}

pub fn list_apps() -> Vec<AppWindow> {
    app_windows(40).into_iter().map(|w| AppWindow { icon: icon_url(w).unwrap_or_default(), ..describe(w) }).collect()
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or_default()
}

fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.strip_suffix(ext_of(name)).unwrap_or(name)
}

pub fn describe(w: Wnd) -> AppWindow {
    let title = window_title(w);
    let path = program_path(window_pid(w).0);
    let mut a = AppWindow { id: w as u64, exe: stem(&path).to_lowercase(), ..AppWindow::default() };
    if a.exe == "applicationframehost" || path.is_empty() {
        a.app = title; // ứng dụng Store: tên nằm ở tiêu đề
        return a;
    }
    a.app = program_name(&path);
    if title != a.app {
        a.title = title;
    }
    a
}

pub fn program_path(pid: u32) -> String {
    match Owned::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }) {
        Ok(p) => image_name(&p),
        Err(_) => String::new(),
    }
}

static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None); // đường dẫn -> tên

/// Đọc tên ứng dụng ghi trong tệp chạy, như Task Manager.
fn program_name(path: &str) -> String {
    if let Some(n) = NAMES.lock().as_ref().and_then(|m| m.get(path)) {
        return n.clone();
    }
    let name = file_description(path).filter(|n| !n.is_empty() && n.chars().count() <= 40).unwrap_or_else(|| stem(path).to_string());
    NAMES.lock().get_or_insert_default().insert(path.into(), name.clone());
    name
}

fn file_description(path: &str) -> Option<String> {
    let path = wide(path);
    unsafe {
        let n = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if n == 0 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, n, b.as_mut_ptr() as *mut _) == 0 {
            return None;
        }
        let ask = |key: &str| {
            let (mut p, mut size) = (null_mut(), 0);
            (VerQueryValueW(b.as_ptr() as *const _, wide(key).as_ptr(), &mut p, &mut size) != 0 && size > 0).then_some((p as *const u16, size as usize))
        };
        let (lang, size) = ask(r"\VarFileInfo\Translation")?;
        if size < 4 {
            return None;
        }
        let (text, size) = ask(&format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", *lang, *lang.add(1)))?;
        Some(narrow(std::slice::from_raw_parts(text, size)).trim().to_string())
    }
}

/// Vẽ biểu tượng cửa sổ thành PNG; None nếu ứng dụng không có.
fn icon_url(w: Wnd) -> Option<String> {
    const SIDE: i32 = 48;
    unsafe {
        let mut icon = 0usize;
        SendMessageTimeoutW(hw(w), WM_GETICON, ICON_BIG as usize, 0, SMTO_ABORTIFHUNG, 100, &mut icon);
        if icon == 0 {
            icon = GetClassLongPtrW(hw(w), GCLP_HICON);
        }
        if icon == 0 {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &header(SIDE, -SIDE, 32), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut pix = None;
        if !bmp.is_null() {
            let old = SelectObject(dc, bmp);
            if DrawIconEx(dc, 0, 0, icon as HICON, SIDE, SIDE, 0, null_mut(), DI_NORMAL) != 0 {
                GdiFlush();
                pix = Some(std::slice::from_raw_parts(bits as *const u8, (SIDE * SIDE * 4) as usize).to_vec());
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        let mut pix = pix?;
        let clear = pix.chunks_exact(4).all(|p| p[3] == 0);
        for p in pix.chunks_exact_mut(4) {
            p.swap(0, 2);
            if clear {
                p[3] = 255; // biểu tượng kiểu cũ không có độ trong suốt
            } else if p[3] > 0 && p[3] < 255 {
                for c in 0..3 {
                    p[c] = (p[c] as u32 * 255 / p[3] as u32).min(255) as u8; // bỏ phần đã nhân sẵn với độ đục
                }
            }
        }
        let img = image::RgbaImage::from_raw(SIDE as u32, SIDE as u32, pix)?;
        let mut out = std::io::Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(format!("data:image/png;base64,{}", BASE64_STANDARD.encode(out.into_inner())))
    }
}

pub fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

pub fn whole_desk() -> Rect {
    rect(metric(76), metric(77), metric(78), metric(79))
}

pub fn app_area(w: Wnd) -> Option<(Rect, Option<AppWindow>)> {
    if !exists(w) || !visible(w) || iconic(w) {
        return None;
    }
    let (pid, thread) = window_pid(w);
    let mut more = vec![];
    let mut over = 0; // ứng dụng khác nằm đè lên, kể cả khi chưa nhận phím
    let base = seen_bounds(w);
    each_window(|o| {
        // Chỉ các cửa sổ nằm trên nó mới che hoặc bung ra ngoài.
        if o == w {
            return false;
        }
        if belongs(o, w, pid, thread) {
            more.push(seen_bounds(o));
        } else if over == 0 && window_style(o).1 & WS_EX_TOPMOST == 0 && is_app(o) && overlap(seen_bounds(o), base) {
            over = o;
        }
        true
    });
    let area = join_rects(base, whole_desk(), &more);
    if area.w <= 0 || area.h <= 0 {
        return None;
    }
    let f = front();
    if f != 0 && f != w {
        let root = root_owner(f);
        if root != w && is_app(root) {
            over = root;
        }
    }
    Some((area, (over != 0).then(|| describe(over))))
}

fn root_owner(w: Wnd) -> Wnd {
    unsafe { GetAncestor(hw(w), GA_ROOTOWNER) as Wnd }
}

/// w là menu, bảng chọn hoặc hộp thoại do cửa sổ main bung ra.
fn belongs(w: Wnd, main: Wnd, pid: u32, thread: u32) -> bool {
    if !visible(w) || window_pid(w) != (pid, thread) {
        return false;
    }
    let (_, ex) = window_style(w);
    if ex & WS_EX_TRANSPARENT != 0 {
        return false; // bóng đổ, viền sáng
    }
    if root_owner(w) != main && class_name(w) != "#32768" && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0 {
        return false;
    }
    let b = outer(w);
    b.w > 8 && b.h > 8 && !cloaked(w)
}

pub fn placement(w: Wnd) -> WINDOWPLACEMENT {
    unsafe {
        let mut p: WINDOWPLACEMENT = std::mem::zeroed();
        p.length = size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(hw(w), &mut p);
        p
    }
}

pub fn app_place(w: Wnd) -> Res<AppPlace> {
    if !exists(w) {
        return Err(app_gone());
    }
    let p = placement(w);
    let n = p.rcNormalPosition;
    Ok(AppPlace { id: w as u64, pid: window_pid(w).0, show: p.showCmd, frame: outer(w), rest: [n.left, n.top, n.right, n.bottom], set: Rect::default() })
}

/// Chờ tới khi ok trả về true; không chờ quá limit.
pub fn wait_for(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if ok() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(ms(15));
    }
}

/// Mọi lệnh đổi cửa sổ đều là kiểu không chờ, để ứng dụng treo không giữ chân HRemote.
const SET_ASYNC: u32 = SWP_ASYNCWINDOWPOS | SWP_NOZORDER | SWP_NOACTIVATE;

pub fn fit_app(w: Wnd, wide: f64, high: f64, scale: f64) -> Res<Rect> {
    if !exists(w) {
        return Err(app_gone());
    }
    let (name, higher) = higher_owner(w);
    if higher {
        return Err(admin_window(&name));
    }
    if hung(w) {
        return Err(app_hung());
    }
    if iconic(w) || zoomed(w) {
        let restore = || unsafe { ShowWindowAsync(hw(w), SW_RESTORE) };
        restore();
        wait_for(ms(700), || !iconic(w));
        if zoomed(w) {
            restore(); // thu nhỏ từ lúc đang phóng tối đa: phải bung hai lần
            wait_for(ms(700), || !zoomed(w));
        }
    }
    bring_forward(w);
    let (work, dpi) = work_area(w);
    let (want_w, want_h) = app_size(work, wide, high, scale, dpi);
    let sizable = window_style(w).0 & WS_THICKFRAME != 0;
    let got = place(w, work, want_w, want_h, sizable);
    if sizable && got.w > want_w + 2 {
        place(w, work, got.w, app_low(work, wide, high, got.w), true); // ứng dụng không chịu hẹp hơn
    }
    Ok(outer(w))
}

/// Đặt cửa sổ sát mép phải vùng làm việc: menu bung ra sẽ quay vào trong, nên khung hình ít
/// khi phải nới. Trả về phần nhìn thấy sau khi đặt.
fn place(wnd: Wnd, work: Rect, w: i32, h: i32, size: bool) -> Rect {
    let (o, s) = (outer(wnd), seen_bounds(wnd));
    let (w, h) = if size { (w, h) } else { (s.w, s.h) };
    let put = |w: i32| {
        let flags = if size { SET_ASYNC } else { SET_ASYNC | SWP_NOSIZE };
        let (x, y) = (work.x.max(work.x + work.w - w) - (s.x - o.x), work.y - (s.y - o.y));
        unsafe { SetWindowPos(hw(wnd), null_mut(), x, y, w + o.w - s.w, h + o.h - s.h, flags) };
    };
    put(w);
    let (mut since, mut last) = (Instant::now(), seen_bounds(wnd));
    wait_for(ms(700), || {
        let now = seen_bounds(wnd);
        if now != last {
            last = now;
            since = Instant::now();
        }
        now.w == w && now.h == h && now.y == work.y || since.elapsed() > ms(250)
    });
    if last.w != w {
        put(last.w);
        wait_for(ms(200), || seen_bounds(wnd).x + last.w <= work.x + work.w + 1);
    }
    seen_bounds(wnd)
}

/// Thông tin màn hình chứa cửa sổ: (cả màn, vùng làm việc, màn hình).
pub fn monitor_of(w: Wnd) -> (Rect, Rect, HMONITOR) {
    unsafe {
        let mon = MonitorFromWindow(hw(w), MONITOR_DEFAULTTONEAREST);
        let mut m: MONITORINFO = std::mem::zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut m);
        (area_of(&m.rcMonitor), area_of(&m.rcWork), mon)
    }
}

pub fn work_area(w: Wnd) -> (Rect, f64) {
    let (_, work, mon) = monitor_of(w);
    let (mut x, mut y) = (96, 96);
    unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    (work, x.max(96) as f64)
}

/// Đưa cửa sổ lên trước. Windows chỉ cho chương trình vừa có thao tác làm việc này, nên gửi
/// trước một thao tác chuột rỗng.
pub fn bring_forward(w: Wnd) {
    take_front(w);
    // Có lúc cửa sổ nhận phím rồi mà vẫn nằm dưới cửa sổ khác.
    unsafe { SetWindowPos(hw(w), HWND_TOP, 0, 0, 0, 0, SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) };
}

pub fn take_front(w: Wnd) {
    let is_front = || front() == w;
    if is_front() {
        return;
    }
    let _ = mouse(0, 0, 0, 0);
    unsafe { SetForegroundWindow(hw(w)) };
    if wait_for(ms(150), is_front) {
        return;
    }
    // Cách thứ hai: nhập chung hàng đợi phím với cửa sổ đang ở trước.
    let f = front();
    if f == 0 || hung(f) {
        return;
    }
    let theirs = window_pid(f).1;
    unsafe {
        let mine = GetCurrentThreadId();
        AttachThreadInput(mine, theirs, 1);
        SetForegroundWindow(hw(w));
        AttachThreadInput(mine, theirs, 0);
    }
    wait_for(ms(150), is_front);
}

pub fn restore_app(p: &AppPlace) -> Res<()> {
    let w = p.id as Wnd;
    if !exists(w) || window_pid(w).0 != p.pid {
        return Ok(()); // đã đóng
    }
    let (now, small) = (outer(w), iconic(w));
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    let same = near(now.x, p.set.x) && near(now.y, p.set.y) && near(now.w, p.set.w) && near(now.h, p.set.h);
    if !small && p.set.w > 0 && !same {
        return Ok(()); // người ngồi tại máy đã tự dời, để nguyên
    }
    let show = p.show as i32;
    if show != SW_SHOWMINIMIZED && show != SW_SHOWMAXIMIZED && !small {
        unsafe { SetWindowPos(hw(w), null_mut(), p.frame.x, p.frame.y, p.frame.w, p.frame.h, SET_ASYNC) };
        return Ok(());
    }
    let mut n = placement(w);
    n.flags = WPF_ASYNCWINDOWPLACEMENT;
    n.showCmd = if small || show == SW_SHOWMINIMIZED { SW_SHOWMINNOACTIVE as u32 } else { p.show };
    n.rcNormalPosition = RECT { left: p.rest[0], top: p.rest[1], right: p.rest[2], bottom: p.rest[3] };
    ok(unsafe { SetWindowPlacement(hw(w), &n) })
}

pub fn app_zoom(w: Wnd) -> Res<(&'static str, Rect)> {
    if !exists(w) {
        return Err(app_gone());
    }
    bring_forward(w);
    let area = seen_bounds(w);
    let exe = file_name(&program_path(window_pid(w).0)).to_lowercase();
    let class = class_name(w);
    let how = if matches!(class.as_str(), "CASCADIA_HOSTING_WINDOW_CLASS" | "MozillaWindowClass") || matches!(exe.as_str(), "chrome.exe" | "msedge.exe" | "brave.exe" | "code.exe") {
        ZOOM_KEYS
    } else if class.starts_with("Chrome_WidgetWin_") {
        ZOOM_SHIFT
    } else {
        ZOOM_WHEEL
    };
    Ok((how, area))
}

/// Tỉ lệ phóng của màn hình chính, 96 là 100%.
pub fn screen_dpi() -> i32 {
    unsafe {
        let screen = GetDC(null_mut());
        let d = GetDeviceCaps(screen, LOGPIXELSY as i32);
        ReleaseDC(null_mut(), screen);
        d.max(96)
    }
}

pub fn redraw(w: Wnd, r: Option<&RECT>) {
    unsafe { InvalidateRect(hw(w), r.map_or(null(), |r| r), 0) };
}
