//! Chiếu một cửa sổ, chạy trong tiến trình con. Windows (DWM) tự vẽ hình sống của cửa sổ
//! đó lên máy chiếu, nên cửa sổ có bị dời, đổi cỡ hay bị che trên màn hình làm việc thì
//! máy chiếu vẫn hiện đúng nội dung của nó. Máy không cho dùng cách này thì hỏi hình qua
//! PrintWindow.

use super::apps::*;
use super::cast::{black, plain_proc, pointer_now};
use super::desk::available;
use super::os::*;
use super::skin::*;
use super::stage::{Show, NO_STEAL};
use crate::desktop::{rect, Rect};
use crate::present::area::{covered, fitted, Pane};
use crate::present::{PANE_GONE, PANE_HIDDEN, PANE_SMALL};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const KEEP_EVERY: u32 = 10; // số nhịp giữa hai lần giữ lại hình đang chiếu

#[derive(Default)]
pub struct PaneCaster {
    pub on: Pane,
    thumb: isize,
    plain: bool, // không dùng được DWM
    open: bool,  // DWM đang vẽ lên máy chiếu
    from: Rect,  // phần nguồn và chỗ hiện đang dùng
    to: Rect,
    kept: Option<Surface>, // hình cuối, cỡ bằng máy chiếu
    fresh: Option<Surface>,
    have: bool,
    beats: u32,
    pub why: &'static str,
    shot: Option<Surface>, // cả cửa sổ, khi dùng PrintWindow
    arrow: Wnd,            // con trỏ chuột trên máy chiếu
    cursor: usize,
    still: bool,
    settled: i32, // số nhịp cửa sổ nguồn đã đứng yên
}

impl PaneCaster {
    pub fn close(&mut self) {
        self.unhook();
        if self.arrow != 0 {
            destroy(self.arrow);
        }
        *self = PaneCaster::default();
    }

    fn unhook(&mut self) {
        if self.thumb != 0 {
            unsafe { DwmUnregisterThumbnail(self.thumb) };
        }
        (self.thumb, self.open, self.from, self.to) = (0, false, Rect::default(), Rect::default());
    }

    /// Đặt phần nguồn, chỗ hiện và trạng thái ẩn hiện của hình do DWM vẽ.
    ///
    /// Tài liệu không nói DWM_THUMBNAIL_PROPERTIES có được xếp sát nhau hay không. Hai ô
    /// logic ở cuối nằm tại 37 và 41, hoặc 40 và 44; đặt byte 40 thì cả hai cách đều đọc ra
    /// "hiện" và "lấy cả cửa sổ".
    fn view(&self, from: Rect, to: Rect, on: bool) -> bool {
        let mut b = [0i32; 12];
        b[0] = 1 | 2 | 4 | 8 | 16; // cả năm mục đều có giá trị
        for (at, r) in [(1, edges(to)), (5, edges(from))] {
            b[at..at + 4].copy_from_slice(&[r.left, r.top, r.right, r.bottom]);
        }
        b[9] = 255; // độ đục, một byte
        b[10] = on as i32;
        unsafe { DwmUpdateThumbnailProperties(self.thumb, b.as_ptr() as *const _) == 0 }
    }

    fn hide(&mut self) {
        if self.open {
            self.view(self.from, self.to, false);
            self.open = false;
        }
    }

    fn hide_arrow(&self) {
        if self.arrow != 0 {
            show_window(self.arrow, SW_HIDE);
        }
    }

    /// Chuẩn bị hai ảnh cỡ bằng máy chiếu.
    fn room(&mut self, at: Rect) -> bool {
        self.have &= self.kept.as_ref().is_some_and(|s| (s.w, s.h) == (at.w, at.h));
        sized(&mut self.kept, at.w, at.h).is_some() && sized(&mut self.fresh, at.w, at.h).is_some()
    }

    /// Giữ hình vừa lấy; trả về true nếu nó chỉ toàn màu đen.
    fn take(&mut self) -> bool {
        std::mem::swap(&mut self.kept, &mut self.fresh);
        self.have = true;
        self.kept.as_ref().is_some_and(|s| black(s.view()))
    }

    /// Vẽ phần nằm dưới hình của DWM: hình cuối đã giữ, hoặc nền đen lúc mới chiếu.
    pub fn show(&self, dc: HDC, w: i32, h: i32) -> bool {
        if self.on.wnd == 0 || self.why == PANE_GONE {
            return false;
        }
        match &self.kept {
            Some(s) if self.have && (s.w, s.h) == (w, h) => s.show(dc, 0, 0),
            _ if self.open => unsafe {
                BitBlt(dc, 0, 0, w, h, null_mut(), 0, 0, BLACKNESS);
            },
            _ => return false,
        }
        true
    }

    /// Hiện con trỏ chuột trên máy chiếu khi nó đang ở trong vùng chiếu và không bị cửa sổ
    /// khác che. Hình của DWM không có con trỏ nên nó là một cửa sổ nhỏ riêng do stage làm
    /// chủ, nhờ vậy luôn nằm trên hình đang chiếu.
    fn point(&mut self, stage: Wnd, screen: Rect, on: Rect, to: Rect) {
        const SIDE: i32 = 96;
        const CLEAR: u32 = 0x010101; // màu coi là trong suốt
        let over = |p: POINT| on.has(p.x, p.y) && unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) as u64 == self.on.wnd };
        let Some((cursor, p, hot)) = pointer_now().filter(|c| over(c.1)) else { return self.hide_arrow() };
        if self.arrow == 0 {
            register("HRemoteArrow", Some(plain_proc), PLAIN);
            let ex = NO_STEAL | WS_EX_TRANSPARENT | WS_EX_LAYERED;
            self.arrow = create(ex, "HRemoteArrow", "HRemote con trỏ", WS_POPUP, rect(0, 0, SIDE, SIDE), stage, 0);
            if self.arrow == 0 {
                return;
            }
            unsafe { SetLayeredWindowAttributes(hw(self.arrow), color_ref(CLEAR), 0, LWA_COLORKEY) };
        }
        let x = screen.x + to.x + (p.x - on.x) * to.w / on.w - hot.0;
        let y = screen.y + to.y + (p.y - on.y) * to.h / on.h - hot.1;
        place(self.arrow, 0, rect(x, y, SIDE, SIDE), SWP_SHOWWINDOW | SWP_NOZORDER);
        if self.cursor != cursor as usize {
            self.cursor = cursor as usize;
            if let Some(s) = Surface::new(SIDE, SIDE, CLEAR) {
                unsafe {
                    DrawIconEx(s.dc, 0, 0, cursor, 0, 0, 0, null_mut(), DI_NORMAL);
                    let dc = GetDC(hw(self.arrow));
                    s.show(dc, 0, 0);
                    ReleaseDC(hw(self.arrow), dc);
                }
            }
        }
    }
}

/// Đổi vùng crop, tính theo khung nhìn thấy của cửa sổ, sang tọa độ của hình do DWM giữ.
/// Hình đó có thể gồm cả viền trong suốt quanh cửa sổ.
fn source_in(crop: Rect, w: i32, h: i32, whole: Rect, seen: Rect) -> Rect {
    if (w, h) == (whole.w, whole.h) {
        return rect(crop.x + seen.x - whole.x, crop.y + seen.y - whole.y, crop.w, crop.h);
    }
    if (w, h) != (seen.w, seen.h) {
        let (sx, sy) = (seen.w.max(1), seen.h.max(1));
        return rect(crop.x * w / sx, crop.y * h / sy, crop.w * w / sx, crop.h * h / sy);
    }
    crop
}

/// Lấy hình cả cửa sổ vào s, cỡ của s bằng khung ngoài của cửa sổ.
pub fn photograph(wnd: Wnd, s: &mut Surface) -> bool {
    const FULL_CONTENT: u32 = 2;
    const BLANK: u32 = 0x01020304; // dấu để biết cửa sổ có vẽ gì vào không
    s.pix().fill(BLANK);
    unsafe {
        let ok = PrintWindow(hw(wnd), s.dc, FULL_CONTENT) != 0;
        GdiFlush();
        if ok && s.view().iter().any(|&p| p != BLANK) {
            return true;
        }
        // Cửa sổ không chịu tự vẽ: chép thẳng từ bề mặt của nó.
        let dc = GetWindowDC(hw(wnd));
        if dc.is_null() {
            return false;
        }
        let ok = BitBlt(s.dc, 0, 0, s.w, s.h, dc, 0, 0, SRCCOPY) != 0;
        ReleaseDC(hw(wnd), dc);
        GdiFlush();
        ok
    }
}

/// Trình duyệt và ứng dụng nhân Chromium: bị che kín thì chúng ngừng vẽ, có khi để lại hình
/// trắng.
fn draws_only_when_seen(wnd: Wnd) -> bool {
    class_name(wnd).starts_with("Chrome_WidgetWin")
}

impl Show {
    /// Một nhịp chiếu cửa sổ.
    pub fn watch(&mut self) {
        let wnd = self.pane.on.wnd as Wnd;
        if wnd == 0 || self.pane.still || self.at.w == 0 {
            return;
        }
        self.pane.beats += 1;
        let was = self.pane.why;
        let look = self.pane.beats % 5 == 1;
        let why = if !exists(wnd) {
            PANE_GONE
        } else if iconic(wnd) || !visible(wnd) || cloaked(wnd) {
            PANE_SMALL
        } else if !look && was == PANE_HIDDEN || (look || !was.is_empty()) && draws_only_when_seen(wnd) && self.buried(wnd) {
            PANE_HIDDEN
        } else {
            ""
        };
        self.pane.why = why;
        if !why.is_empty() {
            self.mark(false);
            self.pane.hide_arrow();
            if was != why {
                if why == PANE_GONE {
                    self.pane.have = false;
                }
                self.repaint();
                self.pane.hide();
            }
            return;
        }
        let seen = seen_bounds(wnd);
        let crop = self.pane.on.at(seen.w, seen.h);
        let to = fitted(crop.w, crop.h, self.at.w, self.at.h);
        let mut ok = false;
        if !self.pane.plain {
            ok = self.live(crop, to, seen);
            if !ok {
                self.pane.unhook();
                self.pane.plain = true;
            }
        }
        if self.pane.plain {
            ok = self.ask(crop, to, seen);
        }
        self.cast.blind = !ok;
        if !ok {
            return;
        }
        let on = rect(seen.x + crop.x, seen.y + crop.y, crop.w, crop.h);
        self.pane.point(self.wnd, self.at, on, to);
        self.frame(wnd, on);
    }

    /// Để DWM vẽ, và thỉnh thoảng giữ lại hình đang hiện để dùng khi tạm dừng.
    fn live(&mut self, crop: Rect, to: Rect, seen: Rect) -> bool {
        let c = &mut self.pane;
        let wnd = c.on.wnd as Wnd;
        let mut size = SIZE { cx: 0, cy: 0 };
        unsafe {
            if c.thumb == 0 && (DwmRegisterThumbnail(hw(self.wnd), hw(wnd), &mut c.thumb) != 0 || c.thumb == 0) {
                c.thumb = 0;
                return false;
            }
            if DwmQueryThumbnailSourceSize(c.thumb, &mut size) != 0 || size.cx <= 0 || size.cy <= 0 {
                return false;
            }
        }
        let from = source_in(crop, size.cx, size.cy, outer(wnd), seen);
        if !c.open || from != c.from || to != c.to {
            if !c.view(from, to, true) {
                return false;
            }
            let moved = to != c.to;
            (c.open, c.from, c.to) = (true, from, to);
            if moved {
                c.have = false; // phần thừa quanh hình phải là màu đen
                self.redraw();
            }
        } else if c.beats % KEEP_EVERY == 0 {
            self.keep();
        }
        true
    }

    /// Chép hình đang hiện trên máy chiếu.
    fn keep(&mut self) {
        let at = self.at;
        let c = &mut self.pane;
        if c.room(at) && available().is_ok() && c.fresh.as_ref().is_some_and(|s| s.grab(at.x, at.y)) {
            self.cast.dark = c.take();
        }
    }

    /// Lấy hình bằng PrintWindow, cho máy không dùng được DWM.
    fn ask(&mut self, crop: Rect, to: Rect, seen: Rect) -> bool {
        let at = self.at;
        let c = &mut self.pane;
        let wnd = c.on.wnd as Wnd;
        let whole = outer(wnd);
        if !c.room(at) {
            return false;
        }
        let (Some(shot), Some(fresh)) = (sized(&mut c.shot, whole.w, whole.h), &mut c.fresh) else { return false };
        if !photograph(wnd, shot) {
            return false;
        }
        fresh.pix().fill(0);
        fresh.stretch(to, shot.dc, source_in(crop, whole.w, whole.h, whole, seen));
        if c.have && c.kept.as_ref().is_some_and(|k| k.view() == fresh.view()) {
            return true;
        }
        self.cast.dark = c.take();
        self.redraw();
        true
    }

    /// Giữ nguyên hình đang chiếu, hoặc chiếu tiếp.
    pub fn pause(&mut self, on: bool) {
        if std::mem::replace(&mut self.pane.still, on) == on || !on {
            return;
        }
        if self.pane.open {
            self.keep();
        }
        self.repaint();
        self.pane.hide();
        self.pane.hide_arrow(); // hình vừa giữ đã có con trỏ
        self.mark(false);
    }

    /// Đóng khung quanh vùng đang chiếu, chỉ khi cửa sổ đó đang được dùng và đã đứng yên;
    /// lúc khác khung sẽ nằm đè lên cửa sổ không liên quan.
    fn frame(&mut self, wnd: Wnd, on: Rect) {
        if on != self.cast.area {
            self.mark(false);
            (self.cast.area, self.pane.settled) = (on, 0);
        } else if front() != wnd {
            self.mark(false);
        } else {
            self.pane.settled += 1;
            if self.pane.settled > 8 {
                self.mark(true);
            }
        }
    }

    /// Cửa sổ bị che kín trên mọi màn hình. Cửa sổ trong suốt hoặc có hình dạng riêng không
    /// tính là che, giống cách Chromium tính.
    fn buried(&self, wnd: Wnd) -> bool {
        let mut above = vec![];
        each_window(|o| {
            if o == wnd {
                return false;
            }
            let see_through = window_style(o).1 & (WS_EX_LAYERED | WS_EX_TRANSPARENT) != 0;
            let mut r = NO_RECT;
            let gone = see_through || !visible(o) || iconic(o) || cloaked(o) || unsafe { GetWindowRgnBox(hw(o), &mut r) } != 0;
            if !gone {
                above.push(seen_bounds(o));
            }
            true
        });
        let at = seen_bounds(wnd);
        self.others.iter().chain([&self.at]).map(|m| at.cut(*m)).all(|part| part.w == 0 || covered(part, &above))
    }
}
