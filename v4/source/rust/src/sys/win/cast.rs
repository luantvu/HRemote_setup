//! Chiếu trực tiếp một vùng màn hình. Vùng được chụp bằng GDI khoảng 25 lần mỗi giây;
//! hình không đổi thì không vẽ lại.

use super::desk::available;
use super::os::*;
use super::skin::*;
use super::stage::{Show, NO_STEAL};
use crate::desktop::{rect, Rect};
use crate::present::area::fitted;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Mili giây giữa hai lần chụp vùng đang chiếu.
pub const CAST_EVERY: u32 = 33;

#[derive(Default)]
pub struct Caster {
    pub area: Rect,  // w bằng 0 là đang hiện hình nền
    pub asked: Rect, // vùng trong lệnh mới nhất; vùng của cửa sổ thì area còn đổi theo cửa sổ
    pub still: bool,
    pub spare: Option<Surface>, // hình đang chụp
    last: Option<Surface>,      // và hình đang hiện
    back: Option<Surface>,      // cả màn hình chiếu, để không nháy
    pub have: bool,             // last đang có hình
    pub blind: bool,
    pub dark: bool,
    rim: Wnd, // khung quanh vùng đang chiếu
}

/// Hình chỉ toàn màu đen.
pub fn black(pix: &[u32]) -> bool {
    pix.iter().all(|p| p & 0xFFFFFF == 0)
}

/// Con trỏ chuột đang hiện: (con trỏ, chỗ đứng, điểm nhắm). None là đang ẩn.
pub fn pointer_now() -> Option<(HCURSOR, POINT, (i32, i32))> {
    unsafe {
        let mut now: CURSORINFO = std::mem::zeroed();
        now.cbSize = size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut now) == 0 || now.flags != CURSOR_SHOWING || now.hCursor.is_null() {
            return None;
        }
        let mut icon: ICONINFO = std::mem::zeroed();
        if GetIconInfo(now.hCursor, &mut icon) == 0 {
            return None;
        }
        DeleteObject(icon.hbmMask);
        if !icon.hbmColor.is_null() {
            DeleteObject(icon.hbmColor);
        }
        Some((now.hCursor, now.ptScreenPos, (icon.xHotspot as i32, icon.yHotspot as i32)))
    }
}

impl Caster {
    pub fn close(&mut self) {
        (self.spare, self.last, self.back, self.have) = (None, None, None, false);
        self.no_rim();
    }

    pub fn no_rim(&mut self) {
        if self.rim != 0 {
            destroy(std::mem::take(&mut self.rim));
        }
    }

    /// Chụp vùng vào spare, kèm con trỏ chuột vì ảnh chụp màn hình không có nó.
    pub fn grab(&mut self) -> bool {
        let a = self.area;
        if available().is_err() {
            return false;
        }
        let Some(s) = sized(&mut self.spare, a.w, a.h) else { return false };
        if !s.grab(a.x, a.y) {
            return false;
        }
        if let Some((cursor, p, hot)) = pointer_now() {
            unsafe {
                DrawIconEx(s.dc, p.x - a.x - hot.0, p.y - a.y - hot.1, cursor, 0, 0, 0, null_mut(), DI_NORMAL);
                GdiFlush();
            }
        }
        true
    }

    /// Đưa hình vừa chụp lên; false là nó giống hệt hình đang hiện.
    pub fn turn(&mut self) -> bool {
        let same = |a: &Option<Surface>, b: &Option<Surface>| matches!((a, b), (Some(a), Some(b)) if a.view() == b.view());
        if self.have && same(&self.spare, &self.last) {
            return false;
        }
        std::mem::swap(&mut self.spare, &mut self.last);
        self.have = true;
        true
    }

    /// Vẽ vùng đang chiếu lên cửa sổ w x h; false là phải vẽ hình nền.
    pub fn show(&mut self, dc: HDC, w: i32, h: i32) -> bool {
        let a = self.area;
        let Some(last) = self.last.as_ref().filter(|_| a.w > 0 && self.have) else { return false };
        let Some(back) = sized(&mut self.back, w, h) else { return false };
        back.stretch(fitted(a.w, a.h, w, h), last.dc, rect(0, 0, a.w, a.h));
        back.show(dc, 0, 0);
        true
    }
}

const RIM: &str = "HRemoteRim";
const RIM_THICK: i32 = 4;

pub unsafe extern "system" fn plain_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    DefWindowProcW(w, msg, a, b)
}

impl Show {
    /// Chụp vùng một lần. Không chụp được, như khi máy bị khóa, thì máy chiếu quay về hình
    /// nền thay vì giữ hình cũ mà không ai biết.
    pub fn capture(&mut self) {
        if self.cast.area.w == 0 || self.cast.still || self.at.w == 0 {
            return;
        }
        let ok = self.reachable() && self.cast.grab();
        self.cast.blind = !ok;
        self.mark(ok);
        if !ok {
            if std::mem::take(&mut self.cast.have) {
                self.redraw();
            }
        } else if self.cast.turn() {
            self.cast.dark = self.cast.last.as_ref().is_some_and(|s| black(s.view()));
            self.redraw();
        }
    }

    /// false khi vùng đã chọn nằm ngoài mọi màn hình làm việc, hoặc lấn sang máy chiếu và sẽ
    /// chiếu lại chính nó.
    fn reachable(&self) -> bool {
        !self.cast.area.meets(self.at) && self.others.iter().any(|m| m.meets(self.cast.area))
    }

    /// Hiện hoặc bỏ khung viền quanh vùng đang chiếu trực tiếp. Khung nằm ngoài vùng nên
    /// không lên máy chiếu, và chuột bấm xuyên qua nó.
    pub fn mark(&mut self, on: bool) {
        if !on {
            return self.cast.no_rim();
        }
        if self.cast.rim != 0 {
            return;
        }
        let (a, o) = (self.cast.area, self.rim_around());
        if o == a {
            return; // vùng là cả màn hình, không còn chỗ cho khung
        }
        register(RIM, Some(plain_proc), ClassLook { back: brush(ACCENT), ..PLAIN });
        let ex = NO_STEAL | WS_EX_TRANSPARENT | WS_EX_LAYERED;
        let rim = create(ex, RIM, "HRemote vùng chiếu", WS_POPUP, o, 0, 0);
        if rim == 0 {
            return;
        }
        self.cast.rim = rim;
        let region = |r: Rect| unsafe { CreateRectRgn(r.x, r.y, r.right(), r.bottom()) };
        unsafe {
            let shape = region(rect(0, 0, o.w, o.h));
            let hole = region(rect(a.x - o.x, a.y - o.y, a.w, a.h));
            CombineRgn(shape, shape, hole, RGN_DIFF);
            DeleteObject(hole);
            SetWindowRgn(hw(rim), shape, 0); // Windows giữ luôn shape
            SetLayeredWindowAttributes(hw(rim), 0, 255, LWA_ALPHA);
        }
        place(rim, TOP, Rect::default(), SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
    }

    /// Vùng đang chiếu nới ra mỗi phía một chút, không lấn khỏi màn hình chứa nó.
    fn rim_around(&self) -> Rect {
        let a = self.cast.area;
        let wide = rect(a.x - RIM_THICK, a.y - RIM_THICK, a.w + 2 * RIM_THICK, a.h + 2 * RIM_THICK);
        self.others.iter().find(|m| m.meets(a)).map_or(a, |m| wide.cut(*m))
    }
}
