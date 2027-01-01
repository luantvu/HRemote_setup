//! Hỏi ứng dụng đang mở: con trỏ soạn thảo ở đâu, chỗ đang chọn có nhập chữ được không, và
//! một chỗ trên màn hình có cuộn dọc được không.

use super::os::*;
use crate::base::*;
use crate::desktop::*;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::UI::Accessibility::AccessibleObjectFromWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const IID_ACCESSIBLE: GUID = guid(0x618736e0, 0x3c3d, 0x11cf, [0x81, 0x0c, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71]);
const CLSID_AUTOMATION: GUID = guid(0xff48dba4, 0x60ef, 0x4201, [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e]);
const IID_AUTOMATION: GUID = guid(0x30cbe57d, 0xd9d0, 0x452a, [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee]);

/// Bộ hỏi đáp chạy trên luồng riêng. Lệnh hỏi đi sang ứng dụng khác nên có thể chậm; trang
/// xem chỉ đọc kết quả gần nhất và không chờ.
#[derive(Default)]
pub struct Asker {
    caret: OnceLock<SyncSender<Ask>>,
    scroll: OnceLock<SyncSender<(i32, i32, SyncSender<&'static str>)>>,
    last: Arc<Mutex<Option<Rect>>>,
    asking: Arc<AtomicBool>,
}

enum Ask {
    Caret,
    Focus(SyncSender<&'static str>),
}

/// Gửi câu hỏi và chờ trả lời, cả hai bước cùng chung một hạn. Hàng đợi chỉ có một chỗ, nên
/// ứng dụng trước đó còn chưa trả lời thì câu này nằm chờ rồi hết hạn.
fn ask_within<Q>(to: &SyncSender<Q>, mut q: Q, answer: Receiver<&'static str>, limit: Duration) -> Option<&'static str> {
    let end = Instant::now() + limit;
    loop {
        match to.try_send(q) {
            Ok(()) => break,
            Err(TrySendError::Full(back)) if Instant::now() < end => {
                q = back;
                std::thread::sleep(ms(5));
            }
            Err(_) => return None,
        }
    }
    answer.recv_timeout(end.saturating_duration_since(Instant::now())).ok()
}

impl Asker {
    fn caret_thread(&self) -> &SyncSender<Ask> {
        self.caret.get_or_init(|| {
            let (to, jobs) = sync_channel(1);
            let (last, asking) = (self.last.clone(), self.asking.clone());
            go("tìm con trỏ", move || {
                com_ready();
                let mut hint = Hint::default();
                // Sau mỗi lần tìm con trỏ thì nghỉ một chút, nhưng vẫn trả lời câu hỏi khác.
                let mut rest = Instant::now();
                loop {
                    let job = match jobs.recv_timeout(ms(500)) {
                        Ok(j) => j,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    match job {
                        Ask::Focus(reply) => {
                            let _ = reply.try_send(focus_kind(&mut hint));
                        }
                        Ask::Caret => {
                            std::thread::sleep(rest.saturating_duration_since(Instant::now()));
                            *last.lock() = find_caret();
                            asking.store(false, Ordering::SeqCst);
                            rest = Instant::now() + ms(80);
                        }
                    }
                }
            });
            to
        })
    }

    pub fn caret(&self) -> Option<Rect> {
        let to = self.caret_thread();
        if !self.asking.swap(true, Ordering::SeqCst) && to.try_send(Ask::Caret).is_err() {
            self.asking.store(false, Ordering::SeqCst);
        }
        *self.last.lock()
    }

    pub fn focus(&self) -> &'static str {
        let (reply, answer) = sync_channel(1);
        ask_within(self.caret_thread(), Ask::Focus(reply), answer, secs(1)).unwrap_or(FOCUS_UNKNOWN)
    }

    /// Có luồng riêng, để ứng dụng trả lời chậm không giữ chân việc tìm con trỏ.
    pub fn scroll_at(&self, x: i32, y: i32) -> &'static str {
        let to = self.scroll.get_or_init(|| {
            let (to, jobs) = sync_channel::<(i32, i32, SyncSender<&'static str>)>(0);
            go("hỏi chỗ cuộn", move || {
                com_ready();
                let mut auto = None;
                for (x, y, reply) in jobs {
                    if auto.is_none() {
                        auto = automation();
                    }
                    let _ = reply.try_send(scroll_kind(auto.as_ref(), POINT { x, y }));
                }
            });
            to
        });
        let (reply, answer) = sync_channel(1);
        ask_within(to, (x, y, reply), answer, ms(400)).unwrap_or(SCROLL_UNKNOWN)
    }
}

/// Mở COM kiểu nhiều luồng cho luồng này.
pub fn com_ready() {
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
}

pub fn automation() -> Option<Com> {
    Com::create(&CLSID_AUTOMATION, &IID_AUTOMATION)
}

fn gui_thread() -> Option<GUITHREADINFO> {
    unsafe {
        let mut g: GUITHREADINFO = std::mem::zeroed();
        g.cbSize = size_of::<GUITHREADINFO>() as u32;
        (GetGUIThreadInfo(0, &mut g) != 0).then_some(g)
    }
}

/// Những điều nhớ giữa các lần hỏi chỗ đang chọn.
#[derive(Default)]
struct Hint {
    auto: Option<Com>,
    caret: bool, // con trỏ trợ năng của Chrome đã có lần hiện
    edit: Wnd,   // cửa sổ Chrome gần nhất mà UI Automation thấy được ô nhập
    said: String,
}

/// Chỗ đang chọn trên máy có nhập chữ được không.
fn focus_kind(hint: &mut Hint) -> &'static str {
    let g = gui_thread();
    let w = g.map_or(0, |g| if g.hwndFocus.is_null() { g.hwndActive } else { g.hwndFocus } as Wnd);
    let (kind, how) = focus_of(g, w, hint);
    // Để biết vì sao bàn phím trên điện thoại không tự hiện; chỉ ghi khi đổi.
    let now = format!("ô nhập: {kind}, {how}, cửa sổ {}", class_name(w));
    if hint.said != now {
        log!("{now}");
        hint.said = now;
    }
    kind
}

fn focus_of(g: Option<GUITHREADINFO>, w: Wnd, hint: &mut Hint) -> (&'static str, String) {
    let say = |kind, how: &str| (kind, how.to_string());
    let Some(g) = g else { return say(FOCUS_UNKNOWN, "Windows không trả lời") };
    if !g.hwndCaret.is_null() {
        return say(FOCUS_TEXT, "con trỏ Windows");
    }
    if w == 0 {
        return say(FOCUS_UNKNOWN, "không có cửa sổ nhận phím");
    }
    let class = class_name(w);
    if class == "ConsoleWindowClass" || class == "CASCADIA_HOSTING_WINDOW_CLASS" {
        return say(FOCUS_TEXT, "cửa sổ lệnh");
    }
    let chrome = class.starts_with("Chrome_WidgetWin_");
    let caret = accessible_caret(w);
    if matches!(caret, Some((_, true))) {
        hint.caret |= chrome;
        return say(FOCUS_TEXT, "con trỏ trợ năng");
    }
    if hint.auto.is_none() {
        hint.auto = automation();
    }
    let (kind, el) = automation_focus(hint.auto.as_ref());
    let how = format!("UI Automation {el}");
    if !chrome {
        return (kind, how);
    }
    // Chrome, Edge, Claude và các ứng dụng Electron. Claude chỉ báo con trỏ và
    // dựng cây UI Automation sau khi có người hỏi, mất chừng hai giây; trong lúc đó
    // kind là "chưa rõ" và trang sẽ hỏi lại. Chỉ tin câu "không phải ô nhập" khi chính cửa
    // sổ này, hoặc con trỏ trợ năng, đã có lần trả lời đúng, để bàn phím không tự tắt giữa
    // lúc đang gõ.
    match kind {
        FOCUS_TEXT => {
            hint.edit = w;
            (FOCUS_TEXT, how)
        }
        // Bấm vào nội dung trang cũng là bấm ra ngoài ô nhập.
        _ if hint.edit == w && (kind == FOCUS_OTHER || el == 50030) => (FOCUS_OTHER, how),
        FOCUS_OTHER if hint.caret && caret.is_some() => (FOCUS_OTHER, how),
        _ => (FOCUS_UNKNOWN, how),
    }
}

fn find_caret() -> Option<Rect> {
    let g = gui_thread()?;
    if !g.hwndCaret.is_null() {
        let mut p = POINT { x: g.rcCaret.left, y: g.rcCaret.top };
        unsafe { ClientToScreen(g.hwndCaret, &mut p) };
        return Some(rect(p.x, p.y, g.rcCaret.right - g.rcCaret.left, g.rcCaret.bottom - g.rcCaret.top));
    }
    // Chrome, Edge và các ứng dụng Electron như Claude không tạo con trỏ kiểu Windows,
    // nhưng trả lời câu hỏi này của bộ hỗ trợ tiếp cận.
    accessible_caret(g.hwndFocus as Wnd).and_then(|(r, shown)| shown.then_some(r))
}

pub fn hung(w: Wnd) -> bool {
    unsafe { IsHungAppWindow(hw(w)) != 0 }
}

/// Chỗ con trỏ và nó có đang hiện không.
fn accessible_caret(w: Wnd) -> Option<(Rect, bool)> {
    if w == 0 || hung(w) {
        return None;
    }
    let mut p = std::ptr::null_mut();
    let hr = unsafe { AccessibleObjectFromWindow(hw(w), OBJID_CARET as u32, &IID_ACCESSIBLE, &mut p) };
    if hr != 0 {
        return None; // lúc này p không chắc là đối tượng thật
    }
    let acc = Com::from(p as usize)?;
    const STATE: usize = 14;
    const LOCATION: usize = 22;
    const INVISIBLE: u32 = 0x8000;
    let mut me = Variant::int(VT_I4); // CHILDID_SELF
    let mut r = Rect::default();
    if acc.call(LOCATION, &[at(&mut r.x), at(&mut r.y), at(&mut r.w), at(&mut r.h), at(&mut me)]) != 0 {
        return None;
    }
    let mut state = Variant::default();
    if acc.call(STATE, &[at(&mut me), at(&mut state)]) != 0 {
        return None;
    }
    Some((r, r.h > 0 && (state.vt != VT_I4 || state.val as u32 & INVISIBLE == 0)))
}

pub const GET_FOCUSED: usize = 8;
const GET_PROPERTY: usize = 10;

/// Đọc một thuộc tính của phần tử UI Automation.
pub fn property(el: &Com, id: usize) -> Option<Variant> {
    let mut v = Variant::default();
    (el.call(GET_PROPERTY, &[id, at(&mut v)]) == 0).then_some(v)
}

pub const PROP_TYPE: usize = 30003;

/// Hỏi UI Automation, dùng cho Chrome, Claude, Word, Cài đặt và ứng dụng khác không có con
/// trỏ kiểu Windows. Trả về thêm số hiệu loại phần tử, 0 là không hỏi được.
fn automation_focus(auto: Option<&Com>) -> (&'static str, u32) {
    const HAS_KEYS: usize = 30008;
    const READ_ONLY: usize = 30046;
    let Some(el) = auto.and_then(|a| a.get(GET_FOCUSED, &[]).ok()) else { return (FOCUS_UNKNOWN, 0) };
    let Some(kind) = property(&el, PROP_TYPE).filter(|k| k.vt == VT_I4) else { return (FOCUS_UNKNOWN, 0) };
    let yes = |id| property(&el, id).filter(|v| v.vt == VT_BOOL).map(|v| v.yes());
    let kind = kind.val as u32;
    (focus_type(kind, yes(READ_ONLY), yes(HAS_KEYS)), kind)
}

/// Loại phần tử đang chọn có nhập chữ được không. keys là nó có thật sự nhận phím không.
fn focus_type(kind: u32, locked: Option<bool>, keys: Option<bool>) -> &'static str {
    match kind {
        50004 if locked == Some(true) => FOCUS_OTHER, // Edit
        50004 => FOCUS_TEXT,
        50003 | 50030 if locked == Some(false) => FOCUS_TEXT, // ComboBox, Document
        50003 | 50030 | 50025 | 50020 => FOCUS_UNKNOWN,       // thêm Custom, Text
        // Ứng dụng chưa dựng xong cây thì chỉ đưa ra khung ngoài, không nhận phím.
        50032 | 50033 if keys != Some(true) => FOCUS_UNKNOWN, // Window, Pane
        _ => FOCUS_OTHER,
    }
}

fn scroll_kind(auto: Option<&Com>, p: POINT) -> &'static str {
    unsafe {
        let w = WindowFromPoint(p);
        if w.is_null() {
            return SCROLL_UNKNOWN;
        }
        let root = GetAncestor(w, GA_ROOT);
        if matches!(class_name(root as Wnd).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return SCROLL_NO;
        }
        // Cửa sổ kiểu cũ có thanh cuộn dọc của Windows.
        let mut h = w;
        while !h.is_null() {
            if GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_VSCROLL != 0 {
                return SCROLL_YES;
            }
            if h == root {
                break;
            }
            h = GetAncestor(h, GA_PARENT);
        }
        match auto {
            Some(a) if !hung(root as Wnd) => automation_scroll(a, p).unwrap_or(SCROLL_UNKNOWN),
            _ => SCROLL_UNKNOWN,
        }
    }
}

/// Đi từ phần tử dưới điểm đó lên tới cửa sổ, tìm vùng cuộn dọc.
fn automation_scroll(auto: &Com, p: POINT) -> Option<&'static str> {
    const FROM_POINT: usize = 7;
    const WALKER: usize = 14;
    const PARENT: usize = 3;
    const FRAMEWORK: usize = 30024;
    const VSCROLL: usize = 30058;
    let walker = auto.get(WALKER, &[]).ok()?;
    let spot = p.x as u32 as usize | (p.y as u32 as usize) << 32; // POINT truyền trong một thanh ghi
    let mut el = auto.get(FROM_POINT, &[spot]).ok()?;
    // Chỉ tin câu "không cuộn được" của những bộ giao diện luôn khai báo vùng cuộn.
    let mut honest = false;
    if let Some(v) = property(&el, FRAMEWORK).filter(|v| v.vt == VT_BSTR && v.val != 0) {
        let name = unsafe { from_wide(v.val as *const u16) };
        honest = name == "WPF" || name == "XAML";
        unsafe { SysFreeString(v.val as *const u16) };
    }
    let until = Instant::now() + ms(300);
    for _ in 0..80 {
        if property(&el, VSCROLL).is_some_and(|v| v.yes()) {
            return Some(SCROLL_YES);
        }
        el = match walker.get(PARENT, &[el.0]) {
            Ok(up) => up,
            Err(0) if honest => return Some(SCROLL_NO), // đã tới gốc
            Err(_) => return None,
        };
        if Instant::now() > until {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Các số đo được trên Claude cho Windows 20.3155.
    #[test]
    fn claude_focus() {
        for (kind, locked, keys, want) in [
            (50033, None, Some(false), FOCUS_UNKNOWN),      // khung ngoài, cây chưa dựng xong
            (50004, Some(false), Some(true), FOCUS_TEXT),   // ô nhắn tin
            (50033, Some(true), Some(true), FOCUS_OTHER),   // thân trang
            (50013, Some(false), Some(true), FOCUS_OTHER),  // nút chọn
            (50030, Some(true), Some(true), FOCUS_UNKNOWN), // nội dung cuộc trò chuyện
        ] {
            assert_eq!(focus_type(kind, locked, keys), want, "loại {kind}");
        }
    }
}
