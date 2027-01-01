//! Biểu tượng cạnh đồng hồ: bấm trái để mở cửa sổ, bấm phải để hiện menu.

use super::misc::show_info;
use super::os::*;
use crate::base::*;
use crate::desktop::Rect;
use crate::server::{Server, VERSION};
use std::ptr::null_mut;
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;

const MENU_OPEN: usize = 1;
const MENU_QUIT: usize = 2;
const MENU_INFO: usize = 3;
const MENU_UPDATE: usize = 4;

struct State {
    s: Arc<Server>,
    icon: usize,
    restarted: u32, // Explorer vừa khởi động lại
}

static STATE: OnceLock<State> = OnceLock::new();

/// Biểu tượng tự gỡ khi bỏ.
pub struct Tray {
    wnd: Wnd,
    done: Arc<Signal>,
}

impl Drop for Tray {
    fn drop(&mut self) {
        if self.wnd != 0 {
            post(self.wnd, WM_CLOSE, 0, 0);
            self.done.wait(secs(1)); // menu còn mở thì thôi; Windows tự gỡ biểu tượng
        }
    }
}

fn data(w: Wnd) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hw(w);
    d.uID = 1;
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = STATE.get().map_or(0, |s| s.icon) as HICON;
    put_text(&mut d.szTip, &format!("HRemote {VERSION} đang chạy"));
    d
}

fn add(w: Wnd) -> bool {
    let done = unsafe { Shell_NotifyIconW(NIM_ADD, &data(w)) } != 0;
    if !done {
        log!("đặt biểu tượng cạnh đồng hồ: {}", last());
    }
    done
}

unsafe extern "system" fn tray_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    let Some(st) = STATE.get() else { return DefWindowProcW(w, msg, a, b) };
    let run = |f: fn(&Arc<Server>)| {
        let s = st.s.clone();
        go("menu cạnh đồng hồ", move || f(&s));
    };
    let open = |s: &Arc<Server>| {
        let show = s.hooks.lock().show.clone();
        show();
    };
    match msg {
        WM_TRAY => match b as u32 & 0xFFFF {
            WM_LBUTTONUP => run(open),
            WM_RBUTTONUP => show_menu(w),
            _ => {}
        },
        WM_COMMAND => match a & 0xFFFF {
            MENU_OPEN => run(open),
            MENU_INFO => run(|s| show_info(&s.summary())),
            MENU_UPDATE => run(|s| {
                let ask = s.hooks.lock().ask_update.clone();
                let show = s.hooks.lock().show.clone();
                show();
                ask();
            }),
            MENU_QUIT => st.s.quit.set(),
            _ => {}
        },
        WM_CLOSE => {
            DestroyWindow(w);
        }
        WM_DESTROY => {
            Shell_NotifyIconW(NIM_DELETE, &data(w as Wnd));
            PostQuitMessage(0);
        }
        _ if msg == st.restarted => {
            add(w as Wnd);
        }
        _ => return DefWindowProcW(w, msg, a, b),
    }
    0
}

pub fn start_tray(s: &Arc<Server>) -> Tray {
    let (to, wnd) = channel();
    let done = Signal::new();
    let (s, end) = (s.clone(), done.clone());
    go("biểu tượng cạnh đồng hồ", move || {
        let icon = app_hicon(metric(SM_CXSMICON)); // cỡ theo độ phóng của màn hình
        if icon.is_null() {
            log!("tạo biểu tượng: {}", last());
        }
        let restarted = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        let _ = STATE.set(State { s, icon: icon as usize, restarted });
        register("HRemoteTray", Some(tray_proc), PLAIN);
        let w = create(0, "HRemoteTray", "HRemote", 0, Rect::default(), 0, 0);
        let _ = to.send(w);
        if w == 0 {
            log!("tạo cửa sổ ẩn: {}", last());
        } else {
            if add(w) {
                let mut hint = data(w);
                hint.uFlags = NIF_INFO;
                put_text(&mut hint.szInfoTitle, "HRemote đang chạy ở đây");
                put_text(&mut hint.szInfo, "Đóng cửa sổ thì HRemote vẫn chạy. Bấm biểu tượng này để mở lại, bấm chuột phải để thoát.");
                unsafe { Shell_NotifyIconW(NIM_MODIFY, &hint) };
            }
            pump(|_| false);
        }
        end.set();
    });
    Tray { wnd: wnd.recv().unwrap_or(0), done }
}

unsafe fn show_menu(w: HWND) {
    let menu = CreatePopupMenu();
    let add = |flags, id, text: &str| {
        AppendMenuW(menu, flags, id, wide(text).as_ptr());
    };
    add(MF_GRAYED, 0, &format!("HRemote bản {VERSION}"));
    add(MF_STRING, MENU_UPDATE, "Cập nhật lên bản mới nhất");
    add(MF_SEPARATOR, 0, "");
    add(MF_STRING, MENU_OPEN, "Mở HRemote");
    add(MF_STRING, MENU_INFO, "Xem mã ghép và địa chỉ");
    add(MF_STRING, MENU_QUIT, "Thoát");
    let (x, y) = cursor();
    SetForegroundWindow(w); // thiếu bước này thì menu không tự đóng khi bấm ra ngoài
    TrackPopupMenu(menu, 0, x, y, 0, w, null_mut());
    DestroyMenu(menu);
}
