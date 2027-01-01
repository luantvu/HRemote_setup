//! Khung chọn vùng: chụp màn hình đang làm việc, làm tối đi, rồi cho người dùng kéo một
//! vùng hoặc bấm vào một cửa sổ, như khi chụp ảnh màn hình.

use super::apps::*;
use super::desk::available;
use super::frame::{seat_spot, seatable, FRAME_KEPT};
use super::os::*;
use super::panel::Panel;
use super::skin::*;
use crate::base::*;
use crate::desktop::{rect, Frame, Rect};
use crate::present::area::{span, Pane, Pt, MIN_AREA};
use crate::present::art::{store_art, HIGH_IMAGE, WIDE_IMAGE};
use crate::present::{pick_outlet, Hold, Outlet, LOOK_PLAIN};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PICK_HINT: &str = "Kéo để chọn vùng. Bấm vào một cửa sổ để lấy cửa sổ đó. Phím Esc để thôi.";
const CAST_HINT: &str = "Bấm vào một cửa sổ để mở nó đầy máy chiếu. Kéo để chỉ chiếu một vùng. Phím Esc để thôi.";

/// Đang mở khung chọn.
pub static PICKING: AtomicBool = AtomicBool::new(false);

pub fn picking() -> bool {
    PICKING.load(Ordering::SeqCst)
}

/// Phím Esc đang giữ, hoặc đã bấm từ lần hỏi trước.
fn escaped() -> bool {
    unsafe { GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8001 != 0 }
}

/// Một cửa sổ trên màn hình đang chọn. Khung tính theo góc của màn hình.
#[derive(Clone, Debug, Default)]
struct PickWindow {
    wnd: Wnd,   // 0 là cửa sổ của chính HRemote, chỉ để biết nó đang che cửa sổ khác
    seen: Rect, // phần nằm trong màn hình
    full: Rect,
}

impl PickWindow {
    /// Vùng r của cửa sổ, tính theo góc cửa sổ.
    fn part(&self, r: Rect) -> Pane {
        let crop = rect(r.x - self.full.x, r.y - self.full.y, r.w, r.h);
        Pane { wnd: self.wnd as u64, w: self.full.w, h: self.full.h, crop, full: false }
    }
}

/// Phần chọn, không dính tới việc vẽ.
#[derive(Default)]
struct Aim {
    at: Rect,                 // màn hình đang chọn
    windows: Vec<PickWindow>, // từ trên xuống dưới
    from: Pt,
    now: Pt,
    down: bool,
    chosen: Rect,
    whole: bool, // đã bấm vào một cửa sổ, không phải kéo
}

impl Aim {
    /// Tìm cửa sổ chứa trọn vùng r, để vùng đi theo cửa sổ đó. Vùng nằm trên nhiều cửa sổ
    /// thì là một chỗ cố định trên màn hình.
    fn owner(&self, r: Rect) -> Pane {
        match self.windows.iter().find(|w| w.seen.meets(r)) {
            Some(w) if w.wnd != 0 && w.seen.holds(r) => w.part(r),
            _ => Pane::default(),
        }
    }

    fn under(&self) -> Option<&PickWindow> {
        self.windows.iter().find(|w| w.wnd != 0 && w.seen.has(self.now.0, self.now.1))
    }

    /// Cả cửa sổ dưới con trỏ, kể cả khi cửa sổ khác đang che một phần của nó.
    fn clicked(&self) -> Pane {
        self.under().map_or(Pane::default(), |w| Pane { full: true, ..w.part(w.seen) })
    }

    /// Vùng sẽ lấy nếu nhả chuột lúc này.
    fn target(&self) -> Rect {
        if self.down {
            let r = span(self.from, self.now).within(self.at.w, self.at.h);
            if r.w >= MIN_AREA || r.h >= MIN_AREA {
                return r;
            }
        }
        match self.under() {
            Some(w) => w.seen,
            None if self.now.0 < 0 => Rect::default(),
            None => rect(0, 0, self.at.w, self.at.h),
        }
    }

    /// Nhả chuột; false là kéo quá mảnh, chờ chọn lại.
    fn release(&mut self, at: Pt) -> bool {
        self.now = at;
        let r = self.target();
        self.down = false;
        self.whole = r == self.target();
        let ok = r.w >= MIN_AREA && r.h >= MIN_AREA;
        if ok {
            self.chosen = r;
        }
        ok
    }
}

struct Picker {
    a: Aim,
    skin: Skin,
    shot: Surface,
    dim: Surface,
    back: Surface,
    hint: &'static str,
}

struct PickerWindow(RefCell<Picker>);

impl Drop for Picker {
    fn drop(&mut self) {
        self.skin.free();
    }
}

pub fn no_shot() -> Error {
    err("Không chụp được màn hình để chọn vùng.")
}

/// Màn hình đang có con trỏ, trừ máy chiếu.
fn work_screen(list: &[Outlet], projector: &str) -> Option<Rect> {
    let (x, y) = cursor();
    let mine = || list.iter().filter(|o| o.primary || o.key != projector);
    mine().find(|o| o.at.has(x, y)).or_else(|| mine().find(|o| o.primary)).map(|o| o.at)
}

/// Thứ đã chọn: vùng theo tọa độ của Windows, cửa sổ chứa nó, và hình trong vùng.
type Picked = (Rect, Pane, Frame);

/// Mở khung chọn trên màn hình at và chờ tới khi chọn xong. None là người dùng thôi.
fn pick_area(at: Rect, hint: &'static str) -> Res<Option<Picked>> {
    std::thread::scope(|s| s.spawn(|| pick_here(at, hint)).join()).unwrap_or_else(|_| Err(no_shot()))
}

fn pick_here(at: Rect, hint: &'static str) -> Res<Option<Picked>> {
    let sheet = || Surface::new(at.w, at.h, 0).ok_or_else(no_shot);
    let (shot, mut dim, back) = (sheet()?, sheet()?, sheet()?);
    if available().is_err() || !shot.grab(at.x, at.y) {
        return Err(no_shot());
    }
    for (d, c) in dim.pix().iter_mut().zip(shot.view()) {
        *d = c >> 1 & 0x7F7F7F; // tối đi một nửa
    }
    let a = Aim { at, windows: windows_on(at), from: (-1, -1), now: (-1, -1), ..Aim::default() };
    let look = ClassLook { cursor: IDC_CROSS, ..PLAIN };
    let wnd = popup("HRemotePick", "HRemote chọn vùng", look, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, at, 0)?;
    let p = Rc::new(PickerWindow(RefCell::new(Picker { a, skin: Skin::new(dpi_of(at)), shot, dim, back, hint })));
    own(wnd, p.clone());
    show_window(wnd, SW_SHOW);
    bring_forward(wnd); // để nhận phím Esc
    escaped(); // bỏ lần bấm từ trước khi mở
    timer(wnd, 1, 50);
    pump(|_| false);

    let p = p.0.borrow();
    let c = p.a.chosen;
    if c.w == 0 {
        return Ok(None);
    }
    let on = if p.a.whole { p.a.clicked() } else { p.a.owner(c) };
    let mut art = Frame::new(c.w, c.h);
    for (y, row) in (c.y..).zip(art.pix.chunks_exact_mut(c.w as usize * 4)) {
        let from = &p.shot.view()[(y * at.w + c.x) as usize..];
        for (q, v) in row.chunks_exact_mut(4).zip(from) {
            q.copy_from_slice(&(v | 0xFF00_0000).to_le_bytes());
        }
    }
    Ok(Some((rect(at.x + c.x, at.y + c.y, c.w, c.h), on, art)))
}

fn windows_on(at: Rect) -> Vec<PickWindow> {
    let mut list = vec![];
    each_window(|w| {
        let app = is_app(w);
        let name = class_name(w);
        let mine = !app && !name.starts_with("HRemoteInk") && name != "HRemoteBar" && window_pid(w).0 == std::process::id() && visible(w);
        if (app || mine) && !iconic(w) {
            let b = seen_bounds(w);
            let full = rect(b.x - at.x, b.y - at.y, b.w, b.h);
            let seen = full.within(at.w, at.h);
            if seen.w >= MIN_AREA && seen.h >= MIN_AREA {
                list.push(PickWindow { wnd: if mine { 0 } else { w }, seen, full });
            }
        }
        true
    });
    list
}

impl Window for PickerWindow {
    fn handle(&self, wnd: Wnd, msg: u32, a: usize, b: isize) -> Option<isize> {
        let at = (low(b), high(b));
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            WM_RBUTTONDOWN => destroy(wnd),
            WM_KEYDOWN if a as u16 != VK_ESCAPE => {}
            WM_KEYDOWN => destroy(wnd),
            // Windows có thể không trao bàn phím cho khung chọn, nên hỏi thẳng
            WM_TIMER if escaped() => destroy(wnd),
            WM_TIMER => {}
            WM_MOUSEMOVE => {
                if std::mem::replace(&mut self.0.borrow_mut().a.now, at) != at {
                    redraw(wnd, None);
                }
            }
            WM_LBUTTONDOWN => {
                {
                    let a = &mut self.0.borrow_mut().a;
                    (a.down, a.from, a.now) = (true, at, at);
                }
                unsafe { SetCapture(hw(wnd)) };
            }
            WM_LBUTTONUP => {
                let done = {
                    let a = &mut self.0.borrow_mut().a;
                    a.down.then(|| a.release(at))
                };
                if let Some(done) = done {
                    unsafe { ReleaseCapture() };
                    if done { destroy(wnd) } else { redraw(wnd, None) }
                }
            }
            WM_PAINT => painting(wnd, |dc, _| self.0.borrow_mut().paint(dc)),
            _ => return None,
        }
        Some(0)
    }
}

fn copy_part(to: &mut Surface, from: &Surface, r: Rect) {
    let w = to.w;
    let pix = to.pix();
    for y in r.y..r.bottom() {
        let row = (y * w + r.x) as usize..(y * w + r.right()) as usize;
        pix[row.clone()].copy_from_slice(&from.view()[row]);
    }
}

impl Picker {
    fn paint(&mut self, dc: HDC) {
        let k = self.skin;
        let px = |n| k.px(n);
        let r = self.a.target();
        let s = &mut self.back;
        let (w, h) = (s.w, s.h);
        copy_part(s, &self.dim, rect(0, 0, w, h));
        if r.w > 0 {
            let line = px(2);
            s.round(r.x - line, r.y - line, r.w + 2 * line, r.h + 2 * line, 0, ACCENT);
            copy_part(s, &self.shot, r);
            if r.x == 0 || r.y == 0 || r.right() == w || r.bottom() == h {
                // viền ngoài bị cắt thì vẽ vào trong
                s.round(r.x, r.y, r.w, line, 0, ACCENT);
                s.round(r.x, r.bottom() - line, r.w, line, 0, ACCENT);
                s.round(r.x, r.y, line, r.h, 0, ACCENT);
                s.round(r.right() - line, r.y, line, r.h, 0, ACCENT);
            }
            let t = format!("{} × {}", r.w, r.h);
            let (tw, th) = (s.width(&t, k.bold) + px(20), px(28));
            let (mut x, mut y) = (r.x.min(w - tw), r.y - th - px(6));
            if y < 0 {
                (x, y) = ((r.x + px(6)).min(w - tw), r.y + px(6));
            }
            s.round(x, y, tw, th, px(8), ACCENT);
            s.text(&t, rect(x, y, tw, th), k.bold, ON, CENTER);
        }
        if !self.a.down {
            let (tw, th) = ((s.width(self.hint, k.normal) + px(36)).min(w), px(44));
            let mut at = rect((w - tw) / 2, px(24), tw, th);
            if at.has(self.a.now.0, self.a.now.1) {
                at.y = h - th - px(24);
            }
            s.fill(at, px(14), EDGE);
            s.fill(at.grow(-1), px(14) - 1, CARD);
            s.text(self.hint, at, k.normal, INK, CENTER);
        }
        s.show(dc, 0, 0);
    }
}

/* ---- từ nút bấm tới khung chọn ---- */

impl Panel {
    /// Chạy ở luồng riêng khi bấm Chọn vùng (back là false) hoặc Chụp nền chờ (back là
    /// true), từ trang Trình chiếu hay từ thanh điều khiển.
    pub fn choose_area(self: &Arc<Self>, back: bool) {
        if PICKING.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Err(e) = self.choose(back) {
            log!("trình chiếu: {e}");
            self.say(e.text);
        }
        PICKING.store(false, Ordering::SeqCst);
    }

    fn choose(self: &Arc<Self>, back: bool) -> Res<()> {
        let pr = &self.s.present;
        self.say("");
        if !back && !pr.active() {
            pr.start()?;
        }
        // Đứng hình máy chiếu trước, để người xem không thấy khung chọn vùng.
        let live = pr.scene();
        let froze = live.as_ref().is_some_and(|s| s.hold == Hold::None);
        if froze {
            pr.hold(Hold::Still);
        }
        let resume = || {
            if froze {
                pr.hold(Hold::None);
            }
        };
        let list = pr.scr.outlets();
        let projector = pick_outlet(&list, &pr.get().screen).filter(|_| live.is_some()).map(|o| o.key).unwrap_or_default();
        let Some(at) = work_screen(&list, &projector) else {
            resume();
            return Err(no_shot());
        };
        let wnd = self.wnd();
        let open = visible(wnd) && !iconic(wnd);
        let turn = |how| unsafe { ShowWindowAsync(hw(wnd), how) };
        if open {
            turn(SW_HIDE);
            wait_for(secs(1), || !visible(wnd));
        }
        std::thread::sleep(ms(350)); // chờ cửa sổ ẩn hẳn và máy chiếu đứng hình
        let mut after = SW_SHOW;
        let got = pick_area(at, if back { PICK_HINT } else { CAST_HINT });
        let done = match got {
            Err(e) => {
                resume();
                Err(e)
            }
            Ok(None) => {
                resume();
                Ok(())
            }
            Ok(Some((_, _, art))) if back => {
                let kept = self.keep_back(art);
                if kept.is_ok() { pr.hold(Hold::Back) } else { resume() }
                kept
            }
            Ok(Some(_)) if !pr.active() => Err(err("Đã dừng chiếu trước khi chọn xong vùng.")),
            Ok(Some((mut area, mut on, _))) => {
                let target = on.wnd as Wnd;
                if on.full {
                    let show = self.projector_at();
                    match seatable(target) {
                        Ok(()) if show.w > 0 => {
                            on.crop = seen_bounds(target);
                            area = FRAME_KEPT.lock().unwrap_or_else(|| seat_spot(at, show));
                        }
                        no => {
                            on.full = false;
                            self.say(no.err().unwrap_or_default());
                        }
                    }
                }
                pr.project(area, on);
                self.open_bar();
                if on.full {
                    self.open_frame();
                    take_front(target);
                }
                after = SW_SHOWMINNOACTIVE; // mở lại có thể che đúng vùng đang chiếu
                Ok(())
            }
        };
        if open {
            turn(after);
        }
        done
    }

    /// Lấy hình vừa chọn làm nền chờ, hiện nguyên hình không thêm chữ.
    fn keep_back(&self, art: Frame) -> Res<()> {
        let path = store_art(art, &self.s.data_dir, "present-image", WIDE_IMAGE, HIGH_IMAGE, true)?;
        self.set_art(&path.to_string_lossy(), |b| {
            b.template = LOOK_PLAIN.into();
            &mut b.image
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(wnd: Wnd, seen: Rect, full: Rect) -> PickWindow {
        PickWindow { wnd, seen, full }
    }

    #[test]
    fn pick_owner() {
        let a = Aim {
            windows: vec![
                window(5, rect(0, 0, 400, 300), rect(-8, 0, 408, 308)),
                window(0, rect(500, 0, 200, 200), Rect::default()),
                window(6, rect(300, 0, 600, 600), rect(300, 0, 600, 600)),
            ],
            ..Aim::default()
        };
        let on = |wnd, w, h, crop| Pane { wnd, w, h, crop, full: false };
        for (r, want) in [
            (rect(10, 20, 100, 90), on(5, 408, 308, rect(18, 20, 100, 90))),
            (rect(350, 20, 100, 90), Pane::default()), // nằm trên hai cửa sổ
            (rect(520, 20, 100, 90), Pane::default()), // có cửa sổ của HRemote
            (rect(520, 300, 100, 90), on(6, 600, 600, rect(220, 300, 100, 90))),
            (rect(0, 700, 100, 90), Pane::default()), // màn hình trống
        ] {
            assert_eq!(a.owner(r), want, "{r:?}");
        }
    }

    /// Bấm vào một cửa sổ đang bị cửa sổ khác che một góc thì vẫn lấy đúng cửa sổ đó.
    #[test]
    fn pick_clicked_window() {
        let (top, low) = (rect(0, 0, 200, 200), rect(100, 100, 800, 600));
        let mut a = Aim { at: rect(0, 0, 1920, 1080), windows: vec![window(5, top, top), window(6, low, low)], now: (500, 500), ..Aim::default() };
        assert_eq!(a.clicked(), Pane { wnd: 6, w: 800, h: 600, crop: rect(0, 0, 800, 600), full: true });
        assert_eq!(a.owner(a.target()).wnd, 0, "vùng kéo trùm lên hai cửa sổ thì phải là vùng cố định");
        a.now = (1500, 900);
        assert_eq!(a.clicked(), Pane::default());
    }

    #[test]
    fn pick_drag_or_click() {
        let mut a = Aim { at: rect(0, 0, 1920, 1080), down: true, from: (100, 100), ..Aim::default() };
        assert!(!a.release((400, 105)), "kéo quá mảnh");
        a.down = true;
        assert!(a.release((400, 300)));
        assert_eq!((a.chosen, a.whole), (rect(100, 100, 300, 200), false));
        a.down = true;
        assert!(a.release((101, 101)));
        assert_eq!((a.chosen, a.whole), (rect(0, 0, 1920, 1080), true));
    }
}
