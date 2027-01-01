//! Điều khiển riêng một ứng dụng: thu cửa sổ của nó theo khổ màn hình điện thoại, chỉ gửi
//! hình phần đó, và trả cửa sổ về chỗ cũ khi thôi dùng.

use crate::base::*;
use crate::desktop::{Desktop, Rect, ZOOM_KEYS, ZOOM_SHIFT};
use crate::http::{Req, Resp};
use crate::input::{event, Event};
use crate::server::Server;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Một cửa sổ người dùng có thể chọn. id là số hiệu cửa sổ Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppWindow {
    pub id: u64,
    pub app: String,
    pub exe: String,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String, // data URL của ảnh PNG
}

/// Đủ để đưa cửa sổ về chỗ cũ. pid để không nhầm sang cửa sổ khác được Windows cấp lại
/// đúng số hiệu đó.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPlace {
    pub id: u64,
    pub pid: u32,
    pub show: u32,
    pub frame: Rect,    // khung lúc đầu
    pub rest: [i32; 4], // khung khi không phóng tối đa
    pub set: Rect,      // khung HRemote đặt; khác đi là người ngồi tại máy đã dời
}

pub const APP_LINGER: Duration = Duration::from_secs(60); // mất kết nối lâu hơn thế thì trả cửa sổ về chỗ cũ

pub fn app_gone() -> Error {
    Error::of(Kind::AppGone, "Cửa sổ này đã đóng.")
}

pub fn app_hung() -> Error {
    err("Ứng dụng này đang không phản hồi trên máy đích. Hãy thử lại sau.")
}

/// Nhớ cửa sổ đang được thu theo điện thoại.
pub struct AppStage {
    d: Arc<dyn Desktop>,
    file: PathBuf,
    pub m: Mutex<Staged>,
}

pub struct Staged {
    pub now: Option<AppPlace>,
    pub seen: Instant,
}

impl AppStage {
    pub fn new(d: Arc<dyn Desktop>, file: PathBuf) -> AppStage {
        // Lần chạy trước dừng đột ngột: trả cửa sổ nó để lại về chỗ cũ, trừ khi điện thoại
        // vẫn đang dùng tiếp trong một phút tới.
        let now = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<AppPlace>(&b).ok()).filter(|p| p.id != 0);
        AppStage { d, file, m: Mutex::new(Staged { now, seen: Instant::now() }) }
    }

    fn save(&self, m: &Staged) {
        match &m.now {
            None => {
                let _ = std::fs::remove_file(&self.file);
            }
            Some(p) => {
                if let Err(e) = std::fs::write(&self.file, serde_json::to_vec(p).unwrap_or_default()) {
                    log!("nhớ chỗ cũ của cửa sổ: {e}");
                }
            }
        }
    }

    /// Đưa cửa sổ lên trước và thu theo khổ w x h; wide là số điểm trên máy đích ứng với
    /// một điểm trên điện thoại.
    pub fn open(&self, id: u64, w: f64, h: f64, wide: f64) -> Res<()> {
        let mut m = self.m.lock();
        if m.now.as_ref().is_some_and(|p| p.id != id) {
            self.restore(&mut m);
        }
        if m.now.is_none() {
            m.now = Some(self.d.app_place(id)?);
            self.save(&m); // trước khi đổi cỡ, để dừng giữa chừng vẫn trả lại được
        }
        m.seen = Instant::now();
        match self.d.fit_app(id, w, h, wide) {
            Err(e) => {
                self.restore(&mut m);
                Err(e)
            }
            Ok(set) => {
                if let Some(p) = &mut m.now {
                    p.set = set;
                }
                self.save(&m);
                Ok(())
            }
        }
    }

    fn restore(&self, m: &mut Staged) {
        let Some(p) = m.now.take() else { return };
        if let Err(e) = self.d.restore_app(&p) {
            log!("trả cửa sổ về chỗ cũ: {e}");
        }
        self.save(m);
    }

    pub fn close(&self) {
        self.restore(&mut self.m.lock());
    }

    pub fn touch(&self, id: u64) {
        let mut m = self.m.lock();
        if m.now.as_ref().is_some_and(|p| p.id == id) {
            m.seen = Instant::now();
        }
    }

    /// Cửa sổ id có đang được thu theo điện thoại không.
    pub fn holds(&self, id: u64) -> bool {
        self.m.lock().now.as_ref().is_some_and(|p| p.id == id)
    }

    pub fn busy(&self) -> bool {
        self.m.lock().now.is_some()
    }

    pub fn expire(&self, after: Duration) {
        let mut m = self.m.lock();
        if m.now.is_some() && m.seen.elapsed() > after {
            log!("không còn ai điều khiển riêng ứng dụng, trả cửa sổ về chỗ cũ");
            self.restore(&mut m);
        }
    }
}

/// Cỡ phần nhìn thấy của cửa sổ, theo điểm ảnh của máy đích. Cỡ giữ đúng tỉ lệ khung trên
/// điện thoại; lớn hơn vùng làm việc thì thu cả hai chiều.
pub fn app_size(work: Rect, w: f64, h: f64, wide: f64, dpi: f64) -> (i32, i32) {
    let k = (wide * dpi / 96.0).min(work.w as f64 / w).min(work.h as f64 / h);
    ((w * k).round() as i32, (h * k).round() as i32)
}

/// Chiều cao đúng tỉ lệ khi ứng dụng không chịu hẹp như đã xin.
pub fn app_low(work: Rect, w: f64, h: f64, got: i32) -> i32 {
    ((got as f64 * h / w).round() as i32).min(work.h)
}

/// Gộp các khung cửa sổ con bung ra ngoài vào khung chính, cắt theo vùng cho phép.
pub fn join_rects(base: Rect, limit: Rect, more: &[Rect]) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (base.x, base.y, base.x + base.w, base.y + base.h);
    for r in more {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    x0 = x0.max(limit.x);
    y0 = y0.max(limit.y);
    x1 = x1.min(limit.x + limit.w);
    y1 = y1.min(limit.y + limit.h);
    Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

impl Server {
    pub fn list_apps(&self, _: &mut Req, w: &mut Resp) {
        w.json(&self.desk.apps());
    }

    pub fn use_app(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            #[serde(rename = "do")]
            act: String, // open, close, bigger, smaller
            id: u64,
            w: f64,
            h: f64,
            wide: f64,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let done = match i.act.as_str() {
            "open" => {
                if !((100.0..=4000.0).contains(&i.w) && (50.0..=4000.0).contains(&i.h) && (0.5..=4.0).contains(&i.wide)) {
                    return w.error(400, "Khổ màn hình không hợp lệ");
                }
                self.apps.open(i.id, i.w, i.h, i.wide)
            }
            "close" => {
                self.apps.close();
                Ok(())
            }
            "bigger" | "smaller" => self.zoom_app(i.id, i.act == "bigger"),
            _ => return w.error(400, "Lệnh không đúng"),
        };
        match done {
            Err(e) => w.conflict(&e),
            Ok(()) => w.no_content(),
        }
    }

    /// Đổi cỡ chữ bằng lệnh có sẵn của ứng dụng. Trình duyệt, Claude và cửa sổ lệnh dùng
    /// phím; nơi khác lăn chuột kèm Ctrl, vì Ctrl + dấu cộng trong Excel là chèn ô.
    fn zoom_app(&self, id: u64, bigger: bool) -> Res<()> {
        let (how, at) = self.desk.app_zoom(id)?;
        let (turn, sign) = if bigger { (120, "=") } else { (-120, "-") };
        let press = |keys: &[&str]| vec![Event { keys: keys.iter().map(|k| k.to_string()).collect(), ..event("press") }];
        let ev = match how {
            // Electron chỉ nhận dấu cộng thật, tức là có Shift.
            ZOOM_SHIFT if bigger => press(&["ctrl", "shift", sign]),
            ZOOM_KEYS | ZOOM_SHIFT => press(&["ctrl", sign]),
            _ => vec![
                Event { x: 0.5, y: 0.5, ..event("move") },
                Event { k: "ctrl".into(), ..event("keydown") },
                Event { dy: turn, ..event("wheel") },
                Event { k: "ctrl".into(), ..event("keyup") },
            ],
        };
        self.ctl.apply(at, &ev)
    }
}
