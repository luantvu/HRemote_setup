//! Khung làm việc: cửa sổ nhỏ trên màn hình làm việc, cho xem và dùng ứng dụng đang nằm
//! trên máy chiếu. Đổi cỡ khung chỉ đổi khung, ứng dụng trên máy chiếu vẫn thế. Đưa chuột
//! vào hình trong khung là con trỏ sang đúng chỗ đó trên máy chiếu, nên bấm và gõ là thao
//! tác thật, HRemote không phải giả lập gì.

use super::apps::*;
use super::caret::hung;
use super::cast::{Caster, CAST_EVERY};
use super::drawing::inking;
use super::os::*;
use super::pane::photograph;
use super::panel::Panel;
use super::pick::picking;
use super::refusal::higher_owner;
use super::skin::*;
use super::steer::{open_steering, Steering};
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::present::area::fitted;
use crate::present::seat::frame_spot;
use crate::present::{pick_outlet, Hold, Scene, PANE_GONE, PANE_LEFT, PANE_SMALL};
use parking_lot::Mutex;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

struct WorkFrame {
    p: Arc<Panel>,
    wnd: Wnd,
    cast: Caster, // hình của máy chiếu
    now: Scene,
    view: Rect, // hình trong khung, theo tọa độ màn hình
    out: Rect,  // máy chiếu; w bằng 0 là đang rút
    mouse: Arc<Steering>,
    skin: Skin,
    back: Option<Surface>,
    beats: u32,
    title: String,
    hidden: bool,
    showing: bool, // hình trong khung là máy chiếu, con trỏ vào được
    shot: Option<Surface>,
}

struct FrameWindow {
    f: RefCell<WorkFrame>,
    stale: Cell<bool>, // phải vẽ lại
}

static OPEN: AtomicBool = AtomicBool::new(false);
/// Người dùng đã đóng khung.
pub static FRAME_OFF: AtomicBool = AtomicBool::new(false);
/// Chỗ khung lần trước.
pub static FRAME_KEPT: Mutex<Option<Rect>> = Mutex::new(None);

pub fn framing() -> bool {
    OPEN.load(Ordering::SeqCst) && !FRAME_OFF.load(Ordering::SeqCst)
}

impl Panel {
    /// Mở khung làm việc nếu chưa có. Nó tự đóng khi thôi chiếu kiểu này.
    pub fn open_frame(self: &Arc<Self>) {
        FRAME_OFF.store(false, Ordering::SeqCst);
        if OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        self.back("khung làm việc", |p| {
            if let Err(e) = run(p) {
                log!("trình chiếu: khung làm việc: {e}");
            }
            OPEN.store(false, Ordering::SeqCst);
        });
    }

    /// Chỗ của máy chiếu; w bằng 0 là đang rút.
    pub fn projector_at(&self) -> Rect {
        let pr = &self.s.present;
        pick_outlet(&pr.scr.outlets(), &pr.get().screen).map(|o| o.at).unwrap_or_default()
    }
}

fn run(p: &Arc<Panel>) -> Res<()> {
    // cửa sổ thường, không có nút thu nhỏ và phóng to
    const STYLE: u32 = WS_OVERLAPPEDWINDOW & !(WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
    let Some(now) = p.s.present.scene().filter(|s| s.pane.full && p.projector_at().w > 0) else { return Ok(()) };
    let at = FRAME_KEPT.lock().unwrap_or(now.area);
    register("HRemoteFrame", Some(owned_proc), ARROW);
    let wnd = create(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, "HRemoteFrame", "Máy chiếu", STYLE, at, 0, 0);
    if wnd == 0 {
        return Err(last());
    }
    dark_title(wnd);
    let f = WorkFrame {
        p: p.clone(),
        wnd,
        cast: Caster::default(),
        now: Scene::default(),
        view: Rect::default(),
        out: Rect::default(),
        mouse: open_steering(wnd),
        skin: Skin::new(dpi_of(at)),
        back: None,
        beats: 0,
        title: String::new(),
        hidden: true,
        showing: false,
        shot: None,
    };
    let f = Rc::new(FrameWindow { f: RefCell::new(f), stale: Cell::new(true) });
    own(wnd, f.clone());
    f.refresh(&mut f.f.borrow_mut());
    timer(wnd, 1, CAST_EVERY);
    pump(|_| false);
    let mut f = f.f.borrow_mut();
    f.mouse.close();
    f.cast.close();
    f.skin.free();
    Ok(())
}

impl WorkFrame {
    /// Phần bên trong viền, theo tọa độ màn hình.
    fn client(&self) -> Rect {
        let (w, h) = client(self.wnd);
        let mut p = POINT { x: 0, y: 0 };
        unsafe { ClientToScreen(hw(self.wnd), &mut p) };
        rect(p.x, p.y, w, h)
    }

    /// Lấy hình mới; true là hình đã đổi. Đang dùng khung thì lấy dày hơn.
    fn look(&mut self) -> bool {
        self.cast.area = self.out;
        if self.out.w == 0 || !self.now.lost.is_empty() {
            return std::mem::take(&mut self.cast.have);
        }
        let got = if self.showing {
            (self.mouse.inside() || self.beats % 2 == 0) && self.cast.grab()
        } else {
            self.beats % 8 == 0 && self.peek()
        };
        got && self.cast.turn()
    }

    /// Lấy hình của chính ứng dụng khi máy chiếu đang bị phủ hình khác.
    fn peek(&mut self) -> bool {
        let wnd = self.now.pane.wnd as Wnd;
        if hung(wnd) {
            return false;
        }
        let (whole, seen, at) = (outer(wnd), seen_bounds(wnd), self.out);
        let (Some(shot), Some(to)) = (sized(&mut self.shot, whole.w, whole.h), sized(&mut self.cast.spare, at.w, at.h)) else { return false };
        if !photograph(wnd, shot) {
            return false;
        }
        to.pix().fill(0);
        unsafe {
            BitBlt(to.dc, seen.x - at.x, seen.y - at.y, seen.w, seen.h, shot.dc, seen.x - whole.x, seen.y - whole.y, SRCCOPY);
            GdiFlush();
        }
        true
    }

    /// Dòng chữ nói vì sao chưa dùng được khung; rỗng là đang dùng được.
    fn state(&self) -> &'static str {
        match self.now.lost.as_str() {
            PANE_GONE => return "Ứng dụng đã đóng. Bấm Chọn vùng để chiếu cửa sổ khác.",
            PANE_SMALL => return "Ứng dụng đang thu nhỏ. Bấm vào đây để mở lại.",
            PANE_LEFT => return "Ứng dụng đã dời khỏi máy chiếu. Bấm Chọn vùng để đưa lên lại.",
            _ => {}
        }
        match self.now.hold {
            _ if inking() => "Đang vẽ. Đóng phần vẽ để dùng lại khung này.",
            Hold::Still => "Đang tạm dừng, khung chỉ để xem. Bấm Chiếu tiếp để dùng.",
            Hold::Back => "Đang hiện nền chờ, khung chỉ để xem. Bấm Chiếu tiếp để dùng.",
            _ if self.out.w == 0 => "Máy chiếu đang bị rút.",
            _ => "",
        }
    }

    fn name(&mut self) {
        let t = match window_title(self.now.pane.wnd as Wnd) {
            s if s.is_empty() => "Máy chiếu".into(),
            s => format!("Máy chiếu: {s}"),
        };
        if t != self.title {
            set_text(self.wnd, &t);
            self.title = t;
        }
    }

    /// Giữ khung đúng tỉ lệ máy chiếu khi kéo cạnh hoặc góc.
    fn shape(&self, r: &mut RECT, edge: u32) {
        let (show, all, inner) = (self.out, outer(self.wnd), self.client());
        if show.w == 0 {
            return;
        }
        let (extra_w, extra_h) = (all.w - inner.w, all.h - inner.h);
        let mut w = r.right - r.left - extra_w;
        if matches!(edge, WMSZ_TOP | WMSZ_BOTTOM) {
            w = (r.bottom - r.top - extra_h) * show.w / show.h;
        }
        w = w.max(self.skin.px(240));
        let h = w * show.h / show.w;
        if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
            r.left = r.right - (w + extra_w);
        } else {
            r.right = r.left + w + extra_w;
        }
        if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
            r.top = r.bottom - (h + extra_h);
        } else {
            r.bottom = r.top + h + extra_h;
        }
    }

    fn paint(&mut self, dc: HDC) {
        let (w, h) = client(self.wnd);
        let (k, text) = (self.skin, self.state());
        let px = |n| k.px(n);
        let Some(s) = sized(&mut self.back, w, h) else { return };
        if !self.cast.show(s.dc, w, h) {
            s.round(0, 0, w, h, 0, BACK);
            s.lines(text, rect(px(16), h / 2 - px(24), w - px(32), px(72)), k.normal, INK, CENTER | WRAP);
        } else if !text.is_empty() {
            unsafe { GdiFlush() };
            s.round(0, h - px(36), w, px(36), 0, CARD);
            s.text(text, rect(px(12), h - px(36), w - px(24), px(36)), k.normal, INK, LEFT);
        }
        s.show(dc, 0, 0);
    }
}

impl FrameWindow {
    /// Một nhịp của khung.
    fn refresh(&self, f: &mut WorkFrame) {
        let now = f.p.s.present.scene().filter(|s| s.pane.full && !FRAME_OFF.load(Ordering::SeqCst));
        let Some(now) = now else {
            f.mouse.aim(f.view, f.out, false);
            if !f.hidden {
                *FRAME_KEPT.lock() = Some(outer(f.wnd));
            }
            return destroy(f.wnd);
        };
        let hide = picking();
        if std::mem::replace(&mut f.hidden, hide) != hide {
            if hide {
                f.mouse.aim(f.view, f.out, false);
                show_window(f.wnd, SW_HIDE);
            } else {
                place(f.wnd, TOP, Rect::default(), SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            }
        }
        if hide {
            return;
        }
        if now != f.now {
            f.now = now;
            self.stale.set(true);
            f.name();
        }
        f.beats += 1;
        if f.beats % 30 == 1 {
            let at = f.p.projector_at();
            if at != f.out {
                f.out = at;
                f.cast.close();
                self.stale.set(true);
            }
            f.name();
        }
        f.showing = f.now.hold == Hold::None && f.now.lost.is_empty() && !inking() && f.out.w > 0;
        let inner = f.client();
        if inner.w > 0 && inner.h > 0 && f.out.w > 0 {
            let v = fitted(f.out.w, f.out.h, inner.w, inner.h);
            f.view = rect(inner.x + v.x, inner.y + v.y, v.w, v.h);
        }
        f.mouse.aim(f.view, f.out, f.showing);
        if f.look() || self.stale.get() {
            self.stale.set(false);
            redraw(f.wnd, None);
        }
    }
}

impl Window for FrameWindow {
    fn handle(&self, wnd: Wnd, msg: u32, w: usize, l: isize) -> Option<isize> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_SIZE => {
                self.stale.set(true);
                return None;
            }
            WM_MOUSEACTIVATE if l as u32 & 0xFFFF == HTCLIENT => return Some(MA_NOACTIVATE as isize),
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return Some(0);
            }
            WM_CLOSE => FRAME_OFF.store(true, Ordering::SeqCst),
            WM_TIMER | WM_SIZING | WM_EXITSIZEMOVE | WM_LBUTTONUP | WM_PAINT => {}
            _ => return None,
        }
        let Ok(mut f) = self.f.try_borrow_mut() else { return Some(0) };
        let app = f.now.pane.wnd as Wnd;
        match msg {
            WM_PAINT => painting(wnd, |dc, _| f.paint(dc)),
            WM_SIZING => {
                f.shape(unsafe { &mut *(l as *mut RECT) }, w as u32);
                return Some(1);
            }
            WM_EXITSIZEMOVE => {
                // trả bàn phím cho ứng dụng, vì kéo khung đã lấy mất
                if f.showing {
                    take_front(app);
                }
            }
            WM_LBUTTONUP => {
                if f.now.lost == PANE_SMALL {
                    unsafe { ShowWindowAsync(hw(app), SW_RESTORE) };
                }
            }
            _ => self.refresh(&mut f),
        }
        Some(0)
    }
}

/* ---- từ khung chọn tới máy chiếu ---- */

/// Đặt được cửa sổ lên máy chiếu không, và vì sao không.
pub fn seatable(wnd: Wnd) -> Result<(), String> {
    if window_style(wnd).0 & WS_THICKFRAME == 0 {
        return Err("Cửa sổ này không đổi cỡ được nên HRemote chiếu lại hình của nó.".into());
    }
    match higher_owner(wnd) {
        (name, true) => Err(format!("{name} chạy với quyền quản trị nên HRemote không dời được, chỉ chiếu lại hình của nó.")),
        _ => Ok(()),
    }
}

/// Vị trí đầu tiên của khung làm việc trên màn hình at.
pub fn seat_spot(at: Rect, show: Rect) -> Rect {
    let dpi = dpi_of(at);
    let px = |n: i32| n * dpi / 96;
    frame_spot(at, show, (px(16), px(39)), px(16), px(52) + px(48))
}
