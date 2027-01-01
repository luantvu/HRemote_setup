//! Phép tính về vùng chiếu, không phụ thuộc Windows.

use crate::desktop::{rect, Rect};
use serde::{Deserialize, Serialize};

/// Cạnh nhỏ nhất của một vùng. Kéo ngắn hơn thì coi như một lần bấm.
pub const MIN_AREA: i32 = 16;

pub type Pt = (i32, i32);

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn meets(&self, b: Rect) -> bool {
        self.x < b.right() && b.x < self.right() && self.y < b.bottom() && b.y < self.bottom()
    }
    /// Phần chung; không chạm nhau thì rỗng.
    pub fn cut(&self, b: Rect) -> Rect {
        let (x, y) = (self.x.max(b.x), self.y.max(b.y));
        let (w, h) = (self.right().min(b.right()) - x, self.bottom().min(b.bottom()) - y);
        if w <= 0 || h <= 0 {
            Rect::default()
        } else {
            rect(x, y, w, h)
        }
    }
    /// Khung nhỏ nhất chứa cả hai.
    pub fn union(&self, b: Rect) -> Rect {
        let (x, y) = (self.x.min(b.x), self.y.min(b.y));
        rect(x, y, self.right().max(b.right()) - x, self.bottom().max(b.bottom()) - y)
    }
    /// Cắt bớt phần nằm ngoài khung w x h; nằm ngoài hẳn thì rỗng.
    pub fn within(&self, w: i32, h: i32) -> Rect {
        self.cut(rect(0, 0, w, h))
    }
}

/// Hình chữ nhật giữa hai điểm, kéo theo chiều nào cũng được.
pub fn span(a: Pt, b: Pt) -> Rect {
    rect(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

/// Chỗ đặt hình w x h vào khung, giữ tỉ lệ, phóng to nếu hình nhỏ.
pub fn fitted(w: i32, h: i32, max_w: i32, max_h: i32) -> Rect {
    let part = |a: i32, b: i32, c: i32| ((a as i64 * b as i64 / c as i64) as i32).max(1);
    let (mut fw, mut fh) = (max_w, part(h, max_w, w));
    if fh > max_h {
        (fw, fh) = (part(w, max_h, h), max_h);
    }
    rect((max_w - fw) / 2, (max_h - fh) / 2, fw, fh)
}

pub fn holds(screen: Rect, r: Rect) -> bool {
    r.x >= screen.x && r.y >= screen.y && r.right() <= screen.right() && r.bottom() <= screen.bottom()
}

/// Tìm chỗ cho thanh điều khiển w x h trên màn hình, ngoài vùng area: dưới, trên, rồi hai
/// bên. Hết chỗ thì nằm đè ở mép dưới.
pub fn bar_spot(area: Rect, screen: Rect, w: i32, h: i32, gap: i32) -> Rect {
    let x = (area.x + (area.w - w) / 2).min(screen.right() - w).max(screen.x);
    let y = (area.y + (area.h - h) / 2).min(screen.bottom() - h).max(screen.y);
    [(x, area.bottom() + gap), (x, area.y - gap - h), (area.right() + gap, y), (area.x - gap - w, y)]
        .into_iter()
        .map(|(x, y)| rect(x, y, w, h))
        .find(|&r| holds(screen, r))
        .unwrap_or(rect(x, screen.bottom() - h - gap, w, h))
}

/// Tìm chỗ cho thanh công cụ vẽ w x h: ngoài vùng area và không đè lên thanh điều khiển
/// taken, thẳng mép phải của vùng như HKeys. Hết chỗ thì nằm trong vùng, ở mép dưới, trên
/// thanh điều khiển.
pub fn tool_spot(area: Rect, screen: Rect, taken: Rect, w: i32, h: i32, gap: i32) -> Rect {
    let in_y = |y: i32| y.min(screen.bottom() - h).max(screen.y);
    let x = (area.right() - w).min(screen.right() - w).max(screen.x);
    let spots = [
        (x, area.bottom() + gap),
        (x, taken.bottom() + gap),
        (x, area.y - gap - h),
        (x, taken.y - gap - h),
        (area.right() + gap, in_y(area.y)),
        (area.x - gap - w, in_y(area.y)),
    ];
    let free = |r: &Rect| !r.meets(area) && !r.meets(taken) && holds(screen, *r);
    if let Some(r) = spots.into_iter().map(|(x, y)| rect(x, y, w, h)).find(free) {
        return r;
    }
    let mut at = rect(x, screen.bottom() - h - gap, w, h);
    if at.meets(taken) {
        at.y = in_y(taken.y - gap - h);
    }
    at
}

/// Vùng chiếu gắn với một cửa sổ. crop tính theo góc cửa sổ, w và h là cỡ cửa sổ lúc chọn
/// vùng. wnd bằng 0 là vùng cố định trên màn hình.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pane {
    #[serde(skip_serializing_if = "is0")]
    pub wnd: u64,
    #[serde(skip_serializing_if = "is_0")]
    pub w: i32,
    #[serde(skip_serializing_if = "is_0")]
    pub h: i32,
    pub crop: Rect,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub full: bool, // cả cửa sổ nằm trên máy chiếu; crop là chỗ cũ của nó
}

pub(super) fn is0(n: &u64) -> bool {
    *n == 0
}
pub(super) fn is_0(n: &i32) -> bool {
    *n == 0
}

impl Pane {
    /// Vùng cần chiếu khi cửa sổ đang ở cỡ w x h.
    pub fn at(&self, w: i32, h: i32) -> Rect {
        let (x, cw) = follow(self.crop.x, self.crop.w, self.w, w);
        let (y, ch) = follow(self.crop.y, self.crop.h, self.h, h);
        rect(x, y, cw, ch)
    }
}

/// Tính lại một chiều của vùng khi cửa sổ đổi cỡ từ was sang now. Vùng ra gần tới mép
/// cuối thì co giãn cùng cửa sổ, vì nội dung cũng dàn lại theo. Vùng nhỏ hơn thì giữ
/// nguyên cỡ và chỗ, chỉ cắt khi cửa sổ không còn đủ rộng.
fn follow(from: i32, mut size: i32, was: i32, now: i32) -> (i32, i32) {
    if now != was {
        let end = was - from - size;
        if end * 100 <= was * 15 {
            size = now - end - from;
        }
        size = size.max(MIN_AREA);
    }
    let from = from.min(now - MIN_AREA).max(0);
    (from, size.min(now - from).max(1))
}

/// r bị các hình trong list che kín.
pub fn covered(r: Rect, list: &[Rect]) -> bool {
    if r.w <= 0 || r.h <= 0 {
        return true;
    }
    for (i, o) in list.iter().enumerate() {
        if !o.meets(r) {
            continue;
        }
        // Bỏ phần bị o che, xét tiếp tối đa bốn mảnh còn lại quanh nó.
        let c = o.cut(r);
        let rest = &list[i + 1..];
        return [
            rect(r.x, r.y, r.w, c.y - r.y),
            rect(r.x, c.bottom(), r.w, r.bottom() - c.bottom()),
            rect(r.x, c.y, c.x - r.x, c.h),
            rect(c.right(), c.y, r.right() - c.right(), c.h),
        ]
        .into_iter()
        .all(|p| covered(p, rest));
    }
    false
}
