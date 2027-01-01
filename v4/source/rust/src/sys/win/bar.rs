//! Thanh điều khiển nhỏ, có mặt trong lúc chiếu một vùng màn hình. Nó đứng ngoài vùng đang
//! chiếu và không giành bàn phím của ứng dụng đang trình bày.

use super::apps::redraw;
use super::display::monitors_now;
use super::drawing::inking;
use super::frame::{framing, FRAME_OFF};
use super::os::*;
use super::panel::Panel;
use super::pick::picking;
use super::skin::*;
use super::stage::NO_STEAL;
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::present::area::{bar_spot, Pane, Pt};
use crate::present::{Hold, Scene, PANE_GONE, PANE_HIDDEN, PANE_LEFT, PANE_SMALL};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Hold, // tạm dừng hoặc chiếu tiếp
    Draw,
    Back,
    Area,
    Shot,
    Stop,
    Frame, // hiện hoặc ẩn khung làm việc
}

struct Key {
    id: Do,
    label: &'static str,
    at: Rect,
    on: bool,
}

struct CastBar {
    p: Arc<Panel>,
    wnd: Wnd,
    skin: Skin,
    at: Rect,
    screen: Rect,
    area: Rect,
    pane: Pane,
    moved: bool, // người dùng đã tự kéo đi
    label: &'static str,
    dot: u32,
    keys: Vec<Key>,
    hot: Option<Do>,
    drag: Option<Pt>, // chỗ nắm khi đang kéo cả thanh
    ink: bool,        // đang mở lớp vẽ
    frame: bool,      // khung làm việc đang mở
    secret: bool,     // đang được giấu khỏi ảnh chụp màn hình
    hidden: bool,
}

struct BarWindow(RefCell<CastBar>);

static OPEN: AtomicBool = AtomicBool::new(false);
static WND: AtomicUsize = AtomicUsize::new(0);

/// Cửa sổ của thanh, 0 khi chưa mở.
pub fn bar_wnd() -> Wnd {
    WND.load(Ordering::SeqCst)
}

impl Panel {
    /// Mở thanh điều khiển nếu chưa có. Nó tự đóng khi thôi chiếu.
    pub fn open_bar(self: &Arc<Self>) {
        if OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        self.back("thanh trình chiếu", |p| {
            if let Err(e) = run(p) {
                log!("trình chiếu: thanh điều khiển: {e}");
            }
            WND.store(0, Ordering::SeqCst);
            OPEN.store(false, Ordering::SeqCst);
        });
    }
}

fn run(p: &Arc<Panel>) -> Res<()> {
    let wnd = popup("HRemoteBar", "HRemote điều khiển trình chiếu", ARROW, NO_STEAL, rect(0, 0, 1, 1), 0)?;
    WND.store(wnd, Ordering::SeqCst);
    let mut b = CastBar {
        p: p.clone(),
        wnd,
        skin: Skin::default(),
        at: Rect::default(),
        screen: Rect::default(),
        area: Rect::default(),
        pane: Pane::default(),
        moved: false,
        label: "",
        dot: 0,
        keys: vec![],
        hot: None,
        drag: None,
        ink: false,
        frame: false,
        secret: false,
        hidden: true,
    };
    b.refresh();
    let b = Rc::new(BarWindow(RefCell::new(b)));
    own(wnd, b.clone());
    timer(wnd, 1, 200);
    pump(|_| false);
    b.0.borrow().skin.free();
    Ok(())
}

/// Nói đang chiếu gì, hiện ở trang Trình chiếu.
pub fn scene_text(c: &Scene) -> String {
    let lost = c.lost.as_str();
    if c.area.w == 0 {
        "Đang chiếu hình nền"
    } else if c.hold == Hold::Still {
        "Đang tạm dừng, máy chiếu giữ nguyên hình"
    } else if c.hold == Hold::Back {
        "Đang hiện nền chờ"
    } else if lost == PANE_GONE {
        "Cửa sổ đang chiếu đã đóng, máy chiếu hiện hình nền"
    } else if lost == PANE_SMALL && c.pane.full {
        "Ứng dụng đang thu nhỏ, máy chiếu hiện hình nền"
    } else if lost == PANE_LEFT {
        "Ứng dụng đã dời khỏi máy chiếu, đang hiện hình nền"
    } else if lost == PANE_SMALL {
        "Cửa sổ đang thu nhỏ, máy chiếu giữ hình cuối"
    } else if lost == PANE_HIDDEN {
        "Cửa sổ bị che kín, máy chiếu giữ hình cuối. Để hở một góc thì hình chạy tiếp"
    } else if c.blind {
        "Không lấy được hình của vùng, đang hiện nền chờ"
    } else if c.dark {
        "Vùng này chỉ có màu đen, có thể là nội dung có bản quyền"
    } else if c.pane.full {
        "Ứng dụng đang mở đầy máy chiếu. Dùng nó ở khung nhỏ trên màn hình này"
    } else if c.pane.wnd != 0 {
        "Đang chiếu theo cửa sổ. Dời, đổi cỡ hoặc che nó đều được"
    } else {
        return format!("Đang chiếu vùng {} × {}", c.area.w, c.area.h);
    }
    .into()
}

const LABELS: [&str; 12] = [
    "Đang chiếu trực tiếp",
    "Đang tạm dừng",
    "Đang hiện nền chờ",
    "Không lấy được hình",
    "Vùng toàn màu đen",
    "Đang chiếu cửa sổ",
    "Cửa sổ đã đóng",
    "Đang thu nhỏ, giữ hình",
    "Bị che kín, giữ hình",
    "Đang chiếu ứng dụng",
    "Ứng dụng đang thu nhỏ",
    "Đã rời máy chiếu",
];

fn bar_label(c: &Scene) -> &'static str {
    LABELS[match (c.hold, c.lost.as_str()) {
        (Hold::Still, _) => 1,
        (Hold::Back, _) => 2,
        (_, PANE_GONE) => 6,
        (_, PANE_SMALL) if c.pane.full => 10,
        (_, PANE_LEFT) => 11,
        (_, PANE_SMALL) => 7,
        (_, PANE_HIDDEN) => 8,
        _ if c.blind => 3,
        _ if c.dark => 4,
        _ if c.pane.full => 9,
        _ if c.pane.wnd != 0 => 5,
        _ => 0,
    }]
}

/// Nhờ Windows bỏ cửa sổ khỏi ảnh chụp màn hình, có từ Windows 10 bản 2004.
pub fn hide_from_capture(w: Wnd, on: bool, what: &str) {
    if unsafe { SetWindowDisplayAffinity(hw(w), if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) } == 0 {
        log!("trình chiếu: Windows không giấu được {what} khỏi máy chiếu: {}", last());
    }
}

/// Hình chữ nhật bo góc để cắt cửa sổ.
pub fn round_region(r: Rect, radius: i32) -> HRGN {
    unsafe { CreateRoundRectRgn(r.x, r.y, r.right() + 1, r.bottom() + 1, 2 * radius, 2 * radius) }
}

impl CastBar {
    fn refresh(&mut self) {
        let Some(now) = self.p.s.present.scene().filter(|s| s.area.w > 0) else { return destroy(self.wnd) };
        if picking() {
            if !std::mem::replace(&mut self.hidden, true) {
                show_window(self.wnd, SW_HIDE);
            }
            return;
        }
        let label = bar_label(&now);
        let (mut dot, mut hold) = (ACCENT, "Tạm dừng");
        if now.hold != Hold::None {
            (dot, hold) = (OFF, "Chiếu tiếp");
        } else if now.blind || now.dark || !now.lost.is_empty() {
            dot = BAD;
        }
        let (ink, frame) = (inking(), framing());
        if (label, now.area, now.pane, ink, frame) != (self.label, self.area, self.pane, self.ink, self.frame) {
            (self.ink, self.pane, self.frame) = (ink, now.pane, frame);
            if now.area != self.area {
                (self.area, self.moved) = (now.area, false);
                if let Some(m) = monitors_now().iter().rfind(|m| m.at.meets(now.area)) {
                    self.screen = m.at;
                }
                self.skin.free();
                self.skin = Skin::new(dpi_of(now.area));
            }
            (self.label, self.dot) = (label, dot);
            self.layout(hold);
            self.place();
        }
        if std::mem::take(&mut self.hidden) {
            self.place();
        }
    }

    /// Chừa sẵn chỗ cho dòng chữ dài nhất, để các nút không chạy đi dưới con trỏ.
    fn layout(&mut self, hold: &'static str) {
        let k = self.skin;
        let px = |n| k.px(n);
        let Some(s) = Surface::new(1, 1, 0) else { return };
        let mut x = LABELS.iter().map(|t| px(34) + s.width(t, k.normal) + px(16)).max().unwrap_or(0);
        self.keys.clear();
        let list = [
            (Do::Hold, hold),
            (Do::Draw, "Vẽ"),
            (Do::Back, "Nền chờ"),
            (Do::Area, "Chọn vùng"),
            (Do::Shot, "Chụp nền chờ"),
            (Do::Frame, "Khung"),
            (Do::Stop, "Dừng chiếu"),
        ];
        for (id, label) in list.into_iter().filter(|k| k.0 != Do::Frame || self.pane.full) {
            let mut w = s.width(label, k.bold);
            if id == Do::Hold {
                w = s.width("Tạm dừng", k.bold).max(s.width("Chiếu tiếp", k.bold));
            }
            w += px(28);
            let on = id == Do::Hold || id == Do::Draw && self.ink || id == Do::Frame && self.frame;
            self.keys.push(Key { id, label, at: rect(x, px(6), w, px(40)), on });
            x += w + px(6);
        }
        (self.at.w, self.at.h) = (x, px(52));
    }

    fn place(&mut self) {
        if !self.moved {
            self.at = bar_spot(self.area, self.screen, self.at.w, self.at.h, self.skin.px(12));
        }
        // Buộc phải đè lên vùng đang chiếu thì giấu nó khỏi ảnh chụp. Đứng ngoài thì không
        // giấu, để người điều khiển từ xa cũng thấy và bấm được.
        let secret = self.pane.wnd == 0 && self.at.meets(self.area);
        if std::mem::replace(&mut self.secret, secret) != secret {
            hide_from_capture(self.wnd, secret, "thanh điều khiển");
        }
        let shape = round_region(rect(0, 0, self.at.w, self.at.h), self.skin.px(14));
        unsafe { SetWindowRgn(hw(self.wnd), shape, 0) };
        place(self.wnd, TOP, self.at, SWP_SHOWWINDOW);
        redraw(self.wnd, None);
    }

    fn key(&self, at: Pt) -> Option<Do> {
        self.keys.iter().find(|k| k.at.has(at.0, at.1)).map(|k| k.id)
    }

    fn press(&mut self, id: Do) {
        let p = self.p.clone();
        let pr = &p.s.present;
        match id {
            Do::Hold => {
                let live = pr.scene().is_some_and(|s| s.hold == Hold::None);
                pr.hold(if live { Hold::Still } else { Hold::None });
            }
            Do::Draw => p.toggle_drawing(),
            Do::Back => pr.hold(Hold::Back),
            Do::Area | Do::Shot => {
                p.back("chọn vùng", move |p| p.choose_area(id == Do::Shot));
                std::thread::sleep(ms(30)); // để refresh dưới đây thấy khung chọn đang mở
            }
            Do::Frame if self.frame => FRAME_OFF.store(true, Ordering::SeqCst),
            Do::Frame => p.open_frame(),
            Do::Stop => p.toggle_present(),
        }
        self.refresh();
    }

    fn paint(&self, dc: HDC) {
        let k = self.skin;
        let px = |n| k.px(n);
        let Some(mut s) = Surface::new(self.at.w, self.at.h, EDGE) else { return };
        let (w, h) = (s.w, s.h);
        s.round(1, 1, w - 2, h - 2, px(14) - 1, CARD);
        s.round(px(16), h / 2 - px(5), px(10), px(10), px(5), self.dot);
        s.text(self.label, rect(px(34), 0, w, h), k.normal, INK, LEFT);
        for c in &self.keys {
            let hot = self.hot == Some(c.id);
            let look = if c.on {
                Look::Main
            } else if c.id == Do::Stop {
                Look::Bad
            } else {
                Look::Key
            };
            button(&mut s, &k, c.at, c.label, look, hot, false);
        }
        s.show(dc, 0, 0);
    }
}

impl Window for BarWindow {
    fn handle(&self, wnd: Wnd, msg: u32, _: usize, l: isize) -> Option<isize> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as isize),
            WM_CLOSE => return Some(0),
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return Some(0);
            }
            WM_TIMER | WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_PAINT => {}
            _ => return None,
        }
        let Ok(mut b) = self.0.try_borrow_mut() else { return Some(0) };
        let at = (low(l), high(l));
        match msg {
            WM_PAINT => painting(wnd, |dc, _| b.paint(dc)),
            WM_TIMER => {
                let c = cursor();
                if b.hot.is_some() && !b.at.has(c.0, c.1) {
                    b.hot = None;
                    redraw(wnd, None);
                }
                b.refresh();
            }
            WM_MOUSEMOVE => {
                if let Some(from) = b.drag {
                    b.at.x += at.0 - from.0;
                    b.at.y += at.1 - from.1;
                    b.moved = true;
                    b.place();
                } else if b.key(at) != b.hot {
                    b.hot = b.key(at);
                    redraw(wnd, None);
                }
            }
            WM_LBUTTONDOWN => {
                if b.key(at).is_none() {
                    b.drag = Some(at);
                    unsafe { SetCapture(hw(wnd)) };
                }
            }
            _ => {
                if b.drag.take().is_some() {
                    unsafe { ReleaseCapture() };
                } else if let Some(id) = b.key(at) {
                    b.press(id);
                }
            }
        }
        Some(0)
    }
}
