//! Vẽ giao diện HRemote: bảng màu, nét biểu tượng, chữ, khối bo góc. Mọi thứ vẽ vào ảnh
//! tạm trong bộ nhớ rồi chép ra màn hình một lần, nên không nháy.

use super::desk::header;
use super::os::*;
use crate::desktop::{rect, Frame, Rect};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::ptr::null_mut;
use std::sync::LazyLock;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;

// Màu ghi kiểu 0xRRGGBB, cùng bảng màu với trang trên điện thoại.
pub const BACK: u32 = 0x0E1211;
pub const CARD: u32 = 0x1A201E;
pub const EDGE: u32 = 0x2B3431;
pub const KEY: u32 = 0x2A3330;
pub const HOVER: u32 = 0x36413D;
pub const PRESS: u32 = 0x434F4B;
pub const INK: u32 = 0xEEF3F1;
pub const SOFT: u32 = 0xA3B1AB;
pub const ACCENT: u32 = 0x4FD1A5;
pub const BRIGHT: u32 = 0x74E0BC;
pub const ON: u32 = 0x04231A;
pub const TINT: u32 = 0x1B3A30;
pub const BAD: u32 = 0xFF9D95;
pub const OFF: u32 = 0x46524E; // rãnh công tắc đang tắt
pub const SHEET: u32 = 0x141918;

pub fn color_ref(c: u32) -> u32 {
    (c & 0xFF) << 16 | c & 0xFF00 | c >> 16
}

static BRUSHES: Mutex<Vec<(u32, usize)>> = Mutex::new(vec![]);

/// Cọ màu, giữ suốt đời chương trình vì chỉ có vài màu.
pub fn brush(c: u32) -> HBRUSH {
    let mut m = BRUSHES.lock();
    if let Some((_, b)) = m.iter().find(|(k, _)| *k == c) {
        return *b as HBRUSH;
    }
    let b = unsafe { CreateSolidBrush(color_ref(c)) };
    m.push((c, b as usize));
    b
}

pub type Font = usize;

/// Tỉ lệ phóng và các cỡ chữ của một cửa sổ.
#[derive(Clone, Copy, Default)]
pub struct Skin {
    pub dpi: i32,
    pub normal: Font,
    pub bold: Font,
    pub big: Font,
    pub small: Font,
    pub head: Font,
}

pub fn make_font(px: i32, weight: i32) -> Font {
    unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()) as Font }
}

impl Skin {
    pub fn new(dpi: i32) -> Skin {
        let f = |size: i32, weight| make_font(size * dpi / 96, weight);
        Skin { dpi, normal: f(14, 400), bold: f(14, 600), big: f(34, 600), small: f(13, 400), head: f(17, 600) }
    }
    pub fn px(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }
    pub fn free(&self) {
        for f in [self.normal, self.bold, self.big, self.small, self.head] {
            unsafe { DeleteObject(f as HGDIOBJ) };
        }
    }
}

pub const LEFT: u32 = 0;
pub const CENTER: u32 = 1;
pub const RIGHT: u32 = 2;
pub const WRAP: u32 = 0x0010;

/// Ảnh vẽ tạm trong bộ nhớ.
pub struct Surface {
    pub w: i32,
    pub h: i32,
    bits: *mut u32,
    pub dc: HDC,
    bmp: HBITMAP,
    prior: HGDIOBJ,
}

// Ảnh tạm không gắn với luồng nào; chỉ không được dùng cùng lúc, và &mut đã lo việc đó.
unsafe impl Send for Surface {}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.prior);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

pub fn blend(under: u32, over: u32, a: f64) -> u32 {
    let mix = |s: u32| {
        let (u, o) = ((under >> s & 0xFF) as f64, (over >> s & 0xFF) as f64);
        ((u + (o - u) * a + 0.5) as u32) << s
    };
    mix(16) | mix(8) | mix(0)
}

impl Surface {
    pub fn new(w: i32, h: i32, fill: u32) -> Option<Surface> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let mut bits = null_mut();
            let bmp = CreateDIBSection(null_mut(), &header(w, -h, 32), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(null_mut());
            let prior = SelectObject(dc, bmp);
            let mut s = Surface { w, h, bits: bits as *mut u32, dc, bmp, prior };
            s.pix().fill(fill);
            Some(s)
        }
    }

    pub fn pix(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    pub fn view(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) }
    }

    /// Chép phần from của vùng vẽ khác vào chỗ to, co giãn cho vừa.
    pub fn stretch(&self, to: Rect, from: HDC, r: Rect) -> bool {
        unsafe {
            SetStretchBltMode(self.dc, HALFTONE);
            SetBrushOrgEx(self.dc, 0, 0, null_mut());
            let ok = StretchBlt(self.dc, to.x, to.y, to.w, to.h, from, r.x, r.y, r.w, r.h, SRCCOPY);
            GdiFlush();
            ok != 0
        }
    }

    /// Chép màn hình, từ điểm (x, y), vào ảnh này.
    pub fn grab(&self, x: i32, y: i32) -> bool {
        with_screen(|dc| unsafe {
            let ok = BitBlt(self.dc, 0, 0, self.w, self.h, dc, x, y, SRCCOPY);
            GdiFlush();
            ok != 0
        })
    }

    /// Các điểm ảnh ở dạng byte B, G, R, A.
    pub fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits as *mut u8, (self.w * self.h * 4) as usize) }
    }

    pub fn show(&self, dc: HDC, x: i32, y: i32) {
        unsafe { BitBlt(dc, x, y, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }

    /// Phần của r nằm trong ảnh: (trái, trên, phải, dưới).
    fn clip(&self, r: Rect) -> (i32, i32, i32, i32) {
        (r.x.max(0), r.y.max(0), (r.x + r.w).min(self.w), (r.y + r.h).min(self.h))
    }

    /// Tô hình chữ nhật bo góc có khử răng cưa.
    pub fn round(&mut self, x: i32, y: i32, w: i32, h: i32, radius: i32, c: u32) {
        let r = (radius as f64).min(w.min(h) as f64 / 2.0);
        let (hw, hh) = (w as f64 / 2.0, h as f64 / 2.0);
        let (cx, cy) = (x as f64 + hw, y as f64 + hh);
        let (x0, y0, x1, y1) = self.clip(rect(x, y, w, h));
        let wide = self.w;
        if x0 >= x1 {
            return;
        }
        let pix = self.pix();
        for j in y0..y1 {
            let row = &mut pix[(j * wide + x0) as usize..(j * wide + x1) as usize];
            let dy = (j as f64 + 0.5 - cy).abs() - hh + r;
            if dy <= 0.0 {
                row.fill(c);
                continue;
            }
            for (i, p) in (x0..).zip(row) {
                let dx = (i as f64 + 0.5 - cx).abs() - hw + r;
                if dx <= 0.0 {
                    *p = c;
                    continue;
                }
                let a = (r - dx.hypot(dy) + 0.5).min(1.0);
                if a > 0.0 {
                    *p = blend(*p, c, a);
                }
            }
        }
    }

    pub fn fill(&mut self, r: Rect, radius: i32, c: u32) {
        self.round(r.x, r.y, r.w, r.h, radius, c);
    }

    fn write(&mut self, t: &str, r: Rect, font: Font, c: u32, flags: u32) {
        let mut at = edges(r);
        unsafe {
            GdiFlush();
            let old = SelectObject(self.dc, font as HGDIOBJ);
            SetBkMode(self.dc, 1);
            SetTextColor(self.dc, color_ref(c));
            DrawTextW(self.dc, wide(t).as_ptr(), -1, &mut at, flags | DT_NOPREFIX);
            SelectObject(self.dc, old);
            GdiFlush();
        }
    }

    /// Viết một dòng, nằm giữa chiều cao của r.
    pub fn text(&mut self, t: &str, r: Rect, font: Font, c: u32, align: u32) {
        self.write(t, r, font, c, align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }

    /// Viết chữ nhiều dòng.
    pub fn lines(&mut self, t: &str, r: Rect, font: Font, c: u32, flags: u32) {
        self.write(t, r, font, c, flags);
    }

    pub fn width(&self, t: &str, font: Font) -> i32 {
        let mut r = NO_RECT;
        unsafe {
            let old = SelectObject(self.dc, font as HGDIOBJ);
            DrawTextW(self.dc, wide(t).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(self.dc, old);
        }
        r.right
    }

    pub fn toggle(&mut self, x: i32, y: i32, w: i32, h: i32, on: bool) {
        let (track, knob, at) = if on { (ACCENT, ON, w - h + h / 8) } else { (OFF, 0xFFFFFF, h / 8) };
        self.round(x, y, w, h, h / 2, track);
        self.round(x + at, y + h / 8, h - 2 * (h / 8), h - 2 * (h / 8), h / 2, knob);
    }

    /// Vẽ biểu tượng cạnh size, góc trên bên trái ở (x, y).
    pub fn sign(&mut self, name: &str, x: i32, y: i32, size: i32, c: u32) {
        let Some(lines) = SIGNS.get(name) else { return };
        let k = size as f64 / 24.0;
        let half = (0.85 * k).max(0.6); // nửa bề dày nét
        let (x0, y0, x1, y1) = self.clip(rect(x - 1, y - 1, size + 2, size + 2));
        let wide = self.w;
        let pix = self.pix();
        for j in y0..y1 {
            for i in x0..x1 {
                let (px, py) = (((i - x) as f64 + 0.5) / k, ((j - y) as f64 + 0.5) / k);
                let mut best = f64::INFINITY;
                for line in lines {
                    for p in line.windows(2) {
                        let ((ax, ay), (bx, by)) = (p[0], p[1]);
                        let (dx, dy) = (bx - ax, by - ay);
                        let l = dx * dx + dy * dy;
                        let t = if l > 0.0 { (((px - ax) * dx + (py - ay) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
                        best = best.min((px - ax - t * dx).hypot(py - ay - t * dy));
                    }
                }
                let a = (half - best * k + 0.5).min(1.0);
                if a > 0.0 {
                    let p = &mut pix[(j * wide + i) as usize];
                    *p = blend(*p, c, a);
                }
            }
        }
    }

    /// Vẽ biểu tượng HRemote cạnh size, lấy trung bình các điểm ảnh khi thu nhỏ.
    pub fn logo(&mut self, x: i32, y: i32, size: i32) {
        let f = &*LOGO;
        let (x0, y0, x1, y1) = self.clip(rect(x, y, size, size));
        let wide = self.w;
        let pix = self.pix();
        for j in y0..y1 {
            for i in x0..x1 {
                let (u0, v0) = ((i - x) * f.w / size, (j - y) * f.h / size);
                let (u1, v1) = (((i - x + 1) * f.w / size).max(u0 + 1), ((j - y + 1) * f.h / size).max(v0 + 1));
                let mut sum = [0u32; 4];
                for v in v0..v1 {
                    for u in u0..u1 {
                        let p = ((v * f.w + u) * 4) as usize;
                        for (s, b) in sum.iter_mut().zip(&f.pix[p..p + 4]) {
                            *s += *b as u32;
                        }
                    }
                }
                let n = ((u1 - u0) * (v1 - v0)) as u32;
                let p = &mut pix[(j * wide + i) as usize];
                let mix = |c: usize, s: u32| (sum[c] / n + (*p >> s & 0xFF) * (255 - sum[3] / n) / 255).min(255) << s;
                *p = mix(0, 0) | mix(1, 8) | mix(2, 16);
            }
        }
    }
}

static LOGO: LazyLock<Frame> = LazyLock::new(|| {
    image::load_from_memory(crate::server::app_icon(64)).map(crate::present::art::premultiplied).unwrap_or_else(|_| Frame::new(1, 1))
});

/* ---- biểu tượng nét mảnh, trên ô 24 x 24 ---- */

type Stroke = Vec<(f64, f64)>;

fn arc(cx: f64, cy: f64, r: f64, from: f64, to: f64) -> Stroke {
    (0..=24)
        .map(|i| {
            let a = (from + (to - from) * i as f64 / 24.0) * PI / 180.0;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn frame_of(x0: f64, y0: f64, x1: f64, y1: f64) -> Stroke {
    const C: f64 = 1.2; // vát góc cho mềm
    vec![(x0 + C, y0), (x1 - C, y0), (x1, y0 + C), (x1, y1 - C), (x1 - C, y1), (x0 + C, y1), (x0, y1 - C), (x0, y0 + C), (x0 + C, y0)]
}

/// Đọc các nét viết dạng "x y x y, x y x y".
fn lines(s: &str) -> Vec<Stroke> {
    s.split(',')
        .map(|l| {
            let n: Vec<f64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            n.chunks_exact(2).map(|p| (p[0], p[1])).collect()
        })
        .collect()
}

static SIGNS: LazyLock<HashMap<&'static str, Vec<Stroke>>> = LazyLock::new(|| {
    let with = |mut a: Vec<Stroke>, b: &str| {
        a.extend(lines(b));
        a
    };
    let gear = (0..8).map(|i| {
        let (sin, cos) = (i as f64 * PI / 4.0).sin_cos();
        vec![(12.0 + 7.6 * cos, 12.0 + 7.6 * sin), (12.0 + 9.8 * cos, 12.0 + 9.8 * sin)]
    });
    let circle = |r| arc(12.0, 12.0, r, 0.0, 360.0);
    HashMap::from([
        ("monitor", with(vec![frame_of(2., 3., 22., 17.)], "8 21 16 21, 12 17 12 21")),
        (
            "pair",
            with(
                vec![frame_of(3., 3., 8., 8.), frame_of(16., 3., 21., 8.), frame_of(3., 16., 8., 21.)],
                "21 16 17 16 16 17 16 21, 21 21 21 21, 12 7 12 11 11 12 7 12, 3 12 3 12, 12 3 12 3, 12 16 12 16, 16 12 17 12, 21 12 21 12, 12 21 12 20",
            ),
        ),
        ("gear", [circle(3.0), circle(7.2)].into_iter().chain(gear).collect()),
        ("phone", with(vec![frame_of(5., 2., 19., 22.)], "12 18 12 18")),
        ("full", lines("8 3 4 3 3 4 3 8, 16 3 20 3 21 4 21 8, 21 16 21 20 20 21 16 21, 8 21 4 21 3 20 3 16")),
        ("shrink", lines("8 3 8 7 7 8 3 8, 16 3 16 7 17 8 21 8, 21 16 17 16 16 17 16 21, 8 21 8 17 7 16 3 16")),
        (
            "camera",
            with(vec![arc(12., 13., 3., 0., 360.)], "3.2 7 7 7 9.5 4 14.5 4 17 7 20.8 7 22 8.2 22 18.8 20.8 20 3.2 20 2 18.8 2 8.2 3.2 7"),
        ),
        ("copy", with(vec![frame_of(8., 8., 22., 22.)], "4 16 3 15.7 2 14 2 4 2.6 2.6 4 2 14 2 15.7 3 16 4")),
        ("project", with(vec![frame_of(2., 3., 22., 15.)], "12 15 12 18, 7 21 12 18 17 21, 10 7 14 9 10 11 10 7")),
        ("power", with(vec![arc(12., 13., 9., -45., 225.)], "12 2 12 12")),
        ("right", lines("9 6 15 12 9 18")),
        ("left", lines("15 6 9 12 15 18")),
        ("close", lines("6 6 18 18, 18 6 6 18")),
        ("locked", with(vec![frame_of(4., 11., 20., 21.), arc(12., 7., 5., 180., 360.)], "7 11 7 7, 17 7 17 11")),
        (
            "lost",
            lines("2 2 22 22, 12 20 12 20, 8.5 16.4 10 15.4 12 15 14 15.4 15.5 16.4, 5 12.9 7.5 11.2 10.2 10.2, 19 12.9 17 11.4, 2 8.8 4 7.4 6.2 6.2, 22 8.8 18.6 6.6 14.8 5.3 10.7 5"),
        ),
    ])
});

/* ---- nút ---- */

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Key,
    Main, // việc chính, nền màu nhấn
    Bad,  // gỡ, xóa, thoát
}

impl Look {
    pub fn ink(self) -> u32 {
        match self {
            Look::Key => INK,
            Look::Main => ON,
            Look::Bad => BAD,
        }
    }
    pub fn font(self, k: &Skin) -> Font {
        if self == Look::Main { k.bold } else { k.normal }
    }
}

/// Nền đỏ nhạt của các nút gỡ, xóa, ngắt, pha từ nền bên dưới.
pub fn bad_back(under: u32, hot: bool) -> u32 {
    blend(under, 0xFF786E, if hot { 0.22 } else { 0.13 })
}

/// Vẽ một nút lên phần nền đã có sẵn trong s.
pub fn button(s: &mut Surface, k: &Skin, r: Rect, label: &str, l: Look, hot: bool, ring: bool) {
    let fill = match l {
        Look::Key => if hot { HOVER } else { KEY },
        Look::Main => if hot { BRIGHT } else { ACCENT },
        Look::Bad => {
            let at = ((r.y + r.h / 2) * s.w + r.x + r.w / 2) as usize;
            bad_back(s.pix()[at], hot)
        }
    };
    let px = |n| k.px(n);
    if ring {
        s.fill(r, px(12), if l == Look::Main { INK } else { ACCENT });
        s.round(r.x + px(2), r.y + px(2), r.w - 2 * px(2), r.h - 2 * px(2), px(10), fill);
    } else {
        s.fill(r, px(12), fill);
    }
    if !label.is_empty() {
        s.text(label, r, l.font(k), l.ink(), CENTER);
    }
}

/// Đổi thanh tiêu đề sang màu tối và bo góc cửa sổ. Bản Windows chưa có các thuộc tính này
/// thì bỏ qua.
pub fn dark_title(w: Wnd) {
    // tiêu đề tối, bo góc, màu thanh tiêu đề
    for (attribute, v) in [(20, 1), (33, 2), (35, color_ref(BACK))] {
        unsafe { DwmSetWindowAttribute(hw(w), attribute, &v as *const u32 as *const _, 4) };
    }
}

/// Gọi f với vùng cần vẽ lại, giữa BeginPaint và EndPaint.
pub fn painting(w: Wnd, f: impl FnOnce(HDC, &RECT)) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hw(w), &mut ps);
        f(dc, &ps.rcPaint);
        EndPaint(hw(w), &ps);
    }
}

pub fn client(w: Wnd) -> (i32, i32) {
    let mut r = NO_RECT;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hw(w), &mut r) };
    (r.right, r.bottom)
}


/// Gọi f với vùng vẽ của cả màn hình.
pub fn with_screen<T>(f: impl FnOnce(HDC) -> T) -> T {
    unsafe {
        let dc = GetDC(null_mut());
        let r = f(dc);
        ReleaseDC(null_mut(), dc);
        r
    }
}

/// Chỉ giữ ảnh trong o khi nó đúng cỡ w x h; không thì tạo ảnh mới.
pub fn sized(o: &mut Option<Surface>, w: i32, h: i32) -> Option<&mut Surface> {
    if o.as_ref().is_none_or(|s| s.w != w || s.h != h) {
        *o = None; // bỏ ảnh cũ trước để không chiếm hai lần bộ nhớ
        *o = Surface::new(w, h, 0);
    }
    o.as_mut()
}
