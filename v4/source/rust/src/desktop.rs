//! Phần phụ thuộc hệ điều hành: xem màn hình và giả lập chuột, bàn phím.

use crate::apps::{AppPlace, AppWindow};
use crate::base::*;
use crate::clipboard::Clip;
use crate::display::{ModeChange, ScreenMode, ScreenModes};
use crate::lock::LockState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const FOCUS_TEXT: &str = "text";
pub const FOCUS_OTHER: &str = "other";
pub const FOCUS_UNKNOWN: &str = "unknown";
pub const ZOOM_KEYS: &str = "keys";
pub const ZOOM_SHIFT: &str = "shift";
pub const ZOOM_WHEEL: &str = "wheel";
pub const SCROLL_YES: &str = "yes";
pub const SCROLL_NO: &str = "no";
pub const SCROLL_UNKNOWN: &str = "unknown";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rect {
    #[serde(rename = "X")]
    pub x: i32,
    #[serde(rename = "Y")]
    pub y: i32,
    #[serde(rename = "W")]
    pub w: i32,
    #[serde(rename = "H")]
    pub h: i32,
}

pub const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

/// Một ảnh màn hình, mỗi điểm 4 byte theo thứ tự B, G, R, bỏ trống.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub w: i32,
    pub h: i32,
    pub pix: Vec<u8>,
}

impl Frame {
    pub fn new(w: i32, h: i32) -> Frame {
        Frame { w, h, pix: vec![0; (w * h * 4) as usize] }
    }
    /// Đổi cỡ, giữ lại vùng nhớ cũ nếu vừa.
    pub fn size(&mut self, w: i32, h: i32) {
        self.w = w;
        self.h = h;
        self.pix.resize((w * h * 4) as usize, 0);
    }
}

/// Lần chạy trước dừng giữa chừng thì chưa chụp qua card đồ họa vội: nếu chính trình điều
/// khiển card làm hỏng, HRemote cứ mở lại là hỏng tiếp và người ở xa không vào được nữa.
pub const TAP_REST: Duration = Duration::from_secs(600);
pub static TAP_AFTER: Mutex<Option<Instant>> = Mutex::new(None);

pub trait Desktop: Send + Sync {
    fn monitors(&self) -> Vec<Rect>;
    /// Liệt kê độ phân giải của màn hình thứ mon; set_mode đổi thử, chưa lưu.
    fn modes(&self, mon: i32) -> Res<ScreenModes>;
    fn set_mode(&self, mon: i32, m: ScreenMode) -> Res<ModeChange>;
    /// Phiên Windows đang khóa; các hàm kế tiếp lo việc mở khóa.
    fn locked(&self) -> bool;
    fn lock_state(&self) -> LockState;
    /// retry: người dùng bảo thử lại mật khẩu đã lưu.
    fn unlock(&self, retry: bool) -> Res<()>;
    fn lock_screen(&self);
    fn idle(&self) -> Duration;
    fn capture(&self, r: Rect, f: &mut Frame) -> Res<()>;
    /// Mở bộ nén video bằng card đồ họa cho hình cỡ w x h.
    fn video(&self, _w: i32, _h: i32, _fps: u32) -> Res<Box<dyn crate::stream::Video>> {
        Err(err("máy này chưa nén được video"))
    }
    /// Tín hiệu sẽ bật khi màn hình có hình mới; None là không biết trước, phải tự
    /// chụp lại để so.
    fn changed(&self) -> Option<Arc<Signal>>;
    fn cursor(&self) -> (i32, i32);
    /// Chỗ con trỏ soạn thảo đang nhấp nháy, nếu ứng dụng cho biết.
    fn caret(&self) -> Option<Rect>;
    /// Chỗ đang chọn có nhập chữ được không.
    fn focus(&self) -> &'static str;
    /// Chỗ (x, y) trên màn hình có cuộn dọc được không.
    fn scroll_at(&self, x: i32, y: i32) -> &'static str;
    /// Các cửa sổ ứng dụng đang mở, cửa sổ vừa dùng đứng trước.
    fn apps(&self) -> Vec<AppWindow>;
    /// Khung của cửa sổ, kể cả menu và hộp thoại nó đang bung ra, và ứng dụng khác
    /// đang ở trước nếu có. None là đã đóng.
    fn app_area(&self, id: u64) -> Option<(Rect, Option<AppWindow>)>;
    fn app_place(&self, id: u64) -> Res<AppPlace>;
    /// Đưa cửa sổ lên trước, đổi cỡ, và trả về khung đã đặt.
    fn fit_app(&self, id: u64, w: f64, h: f64, wide: f64) -> Res<Rect>;
    fn restore_app(&self, p: &AppPlace) -> Res<()>;
    /// Đổi cỡ chữ của ứng dụng bằng cách nào, và khung của nó.
    fn app_zoom(&self, id: u64) -> Res<(&'static str, Rect)>;
    fn move_to(&self, x: i32, y: i32) -> Res<()>;
    fn button(&self, button: i32, down: bool) -> Res<()>;
    fn wheel(&self, dx: i32, dy: i32) -> Res<()>;
    fn key(&self, vk: u16, down: bool) -> Res<()>;
    fn type_text(&self, text: &str) -> Res<()>;
    fn copy_text(&self, text: &str) -> Res<()>;
    fn copy_image(&self, f: &Frame) -> Res<()>;
    fn copy_files(&self, paths: &[PathBuf]) -> Res<()>;
    fn clear_clip(&self) -> Res<()>;
    /// Bật lại màn hình đang tắt và giữ cho nó không tự tắt; force là đang chụp được
    /// hình toàn màu đen.
    fn wake(&self, force: bool);
    /// Đổi mỗi khi bộ nhớ tạm có nội dung mới.
    fn clip_seq(&self) -> u32;
    /// Trả về clip rỗng khi không có chữ hay ảnh, hoặc khi ứng dụng đã đánh dấu nội
    /// dung là riêng tư, như trình quản lý mật khẩu.
    fn read_clip(&self) -> Res<Clip>;
}
