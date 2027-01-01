//! Tiến độ chép tệp: tốc độ, phần trăm, thời gian còn lại.

use crate::files::size_text;
use std::time::Instant;

/// Đo tốc độ chép trong vài giây gần nhất, để thời gian còn lại đổi theo mạng lúc này
/// chứ không theo trung bình từ đầu.
#[derive(Default, Clone, Copy)]
pub struct Pace {
    at: Option<Instant>,
    done: i64,
    pub speed: f64, // byte mỗi giây
}

impl Pace {
    /// Ghi nhận đã chép được done byte ở lúc now, cách lần trước ít nhất nửa giây.
    pub fn sample(&mut self, now: Instant, done: i64) {
        let Some(at) = self.at else {
            self.at = Some(now);
            self.done = done;
            return;
        };
        let t = now.saturating_duration_since(at).as_secs_f64();
        if t < 0.5 {
            return;
        }
        let v = (done - self.done) as f64 / t;
        if self.speed == 0.0 {
            self.speed = v;
        } else {
            self.speed += (v - self.speed) * (t / 4.0).min(1.0);
        }
        self.at = Some(now);
        self.done = done;
    }
}

/// Chỉ báo 100 khi đã chép đủ.
pub fn percent_of(done: i64, size: i64) -> i32 {
    if size <= 0 || done >= size {
        return 100; // luồng tar dài hơn tổng các tệp một chút
    }
    (done as f64 / size as f64 * 100.0) as i32
}

/// Dòng dưới thanh tiến trình: đã chép bao nhiêu, nhanh cỡ nào, còn bao lâu.
pub fn progress_text(done: i64, size: i64, speed: f64) -> String {
    if done >= size {
        return size_text(size) + ", đang hoàn tất";
    }
    let s = format!("{} / {}", size_text(done), size_text(size));
    if speed < 1024.0 {
        return s;
    }
    format!("{s}, {}/giây, {}", size_text(speed as i64), left_text((size - done) as f64 / speed))
}

pub fn left_text(s: f64) -> String {
    if s < 10.0 {
        "còn vài giây".into()
    } else if s < 60.0 {
        format!("còn {} giây", (s / 5.0 + 0.99) as i64 * 5)
    } else if s < 3600.0 {
        format!("còn {} phút", (s / 60.0 + 0.99) as i64)
    } else if s < 100.0 * 3600.0 {
        let m = (s / 60.0) as i64;
        format!("còn {} giờ {} phút", m / 60, m % 60)
    } else {
        "còn rất lâu".into()
    }
}
