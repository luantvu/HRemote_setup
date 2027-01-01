//! Phép tính cho kiểu chiếu "ứng dụng nằm trên máy chiếu", không phụ thuộc Windows.

use super::area::{fitted, is0, is_0, Pt};
use crate::desktop::{rect, Rect};
use serde::{Deserialize, Serialize};

/// Bảo tiến trình con đặt một cửa sổ đầy màn máy chiếu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeatOrder {
    #[serde(skip_serializing_if = "is0")]
    pub wnd: u64, // 0 là không có cửa sổ nào
    #[serde(skip_serializing_if = "is_0")]
    pub turn: i32, // đổi mỗi lần chọn, để chọn lại đúng cửa sổ đã dời đi cũng được đưa lên
    pub home: Rect,  // chỗ cũ, dùng khi tiến trình con mở lại giữa chừng
    pub cover: bool, // phủ hình của HRemote lên trên nó: tạm dừng, nền chờ, đang vẽ
}

/// Nới khung nhìn thấy cho vừa đúng at, tính ra khung mà Windows dùng khi đặt cửa sổ (gồm
/// cả viền trong suốt).
pub fn grown(at: Rect, whole: Rect, seen: Rect) -> Rect {
    rect(at.x - (seen.x - whole.x), at.y - (seen.y - whole.y), at.w + whole.w - seen.w, at.h + whole.h - seen.h)
}

/// Phần giữa của r nằm trong at.
pub fn inside(r: Rect, at: Rect) -> bool {
    at.has(r.x + r.w / 2, r.y + r.h / 2)
}

/// Nối con trỏ giữa hình trong khung làm việc và máy chiếu. Con trỏ đi vào hình thì sang
/// đúng chỗ đó trên máy chiếu, nên bấm, kéo, cuộn đều là thao tác thật trên ứng dụng. Ra
/// khỏi hình thì nó quay về ngay cạnh khung.
#[derive(Clone, Debug, Default)]
pub struct Portal {
    pub view: Rect, // hình trong khung, theo tọa độ màn hình
    pub out: Rect,  // máy chiếu
    pub inside: bool,
    x: f64, // chỗ con trỏ trong hình
    y: f64,
    from: Pt, // chỗ con trỏ vừa đi vào
    pub last: Pt, // chỗ con trỏ đang đứng trên máy chiếu
}

impl Portal {
    pub fn new(view: Rect, out: Rect) -> Portal {
        Portal { view, out, ..Portal::default() }
    }

    fn there(&self) -> Pt {
        let (v, o) = (self.view, self.out);
        let x = o.x + ((self.x - v.x as f64) * o.w as f64 / v.w as f64) as i32;
        let y = o.y + ((self.y - v.y as f64) * o.h as f64 / v.h as f64) as i32;
        (x.min(o.right() - 1).max(o.x), y.min(o.bottom() - 1).max(o.y))
    }

    /// Đưa con trỏ đang ở at, trong hình, sang máy chiếu.
    pub fn enter(&mut self, at: Pt) -> Pt {
        self.inside = true;
        (self.x, self.y) = (at.0 as f64 + 0.5, at.1 as f64 + 0.5);
        self.from = at;
        self.last = self.there();
        self.last
    }

    /// Nhận chỗ Windows định đưa con trỏ tới và trả về chỗ phải đặt nó. Con trỏ đi trong
    /// hình đúng bằng tốc độ ở ngoài khung. Đang giữ nút chuột thì không ra khỏi hình.
    pub fn moved(&mut self, to: Pt, held: bool) -> Pt {
        if to == self.from {
            return self.last; // báo lại của chính lần đi vào
        }
        self.x += (to.0 - self.last.0) as f64;
        self.y += (to.1 - self.last.1) as f64;
        let (left, top) = (self.view.x as f64, self.view.y as f64);
        let (right, bottom) = (left + self.view.w as f64, top + self.view.h as f64);
        if self.x < left || self.y < top || self.x >= right || self.y >= bottom {
            if !held {
                return self.leave();
            }
            self.x = self.x.min(right - 0.5).max(left);
            self.y = self.y.min(bottom - 0.5).max(top);
        }
        self.last = self.there();
        self.last
    }

    /// Trả con trỏ về màn hình làm việc.
    pub fn leave(&mut self) -> Pt {
        self.inside = false;
        (self.x.floor() as i32, self.y.floor() as i32)
    }
}

/// Chỗ ban đầu của khung làm việc: góc dưới bên phải, chừa chỗ cho thanh điều khiển nằm
/// bên dưới. extra là phần viền và thanh tiêu đề quanh hình.
pub fn frame_spot(work: Rect, show: Rect, extra: Pt, gap: i32, bar: i32) -> Rect {
    let mut w = work.w * 45 / 100;
    let mut h = w * show.h / show.w.max(1);
    let most = work.h * 60 / 100;
    if h > most {
        (w, h) = (most * show.w / show.h.max(1), most);
    }
    (w, h) = (w + extra.0, h + extra.1);
    rect(work.right() - w - gap, (work.bottom() - h - bar - 2 * gap).max(work.y), w, h)
}

/// Chỗ của vùng vẽ khi ứng dụng nằm trên máy chiếu: giữa màn hình làm việc, đúng cỡ máy
/// chiếu để nét vẽ không bị nhòe, thu lại khi không đủ chỗ.
pub fn canvas_spot(work: Rect, show: Rect) -> Rect {
    let mut r = rect(0, 0, show.w, show.h);
    if show.w > work.w || show.h > work.h {
        r = fitted(show.w, show.h, work.w, work.h);
    }
    rect(work.x + (work.w - r.w) / 2, work.y + (work.h - r.h) / 2, r.w, r.h)
}
