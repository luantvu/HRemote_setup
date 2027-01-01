//! Thực hiện thao tác chuột, phím nhận từ thiết bị điều khiển.

use crate::base::*;
use crate::desktop::{Desktop, Frame, Rect};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub t: String,
    pub x: f64,
    pub y: f64,
    pub b: i32,
    pub dx: i32,
    pub dy: i32,
    pub k: String,
    pub keys: Vec<String>,
    pub s: String,
    pub n: i32,  // số lần bấm của "press", 0 là một lần
    pub ms: i32, // "wheel": quãng thời gian ngón tay đi hết đoạn này
}

pub fn event(t: &str) -> Event {
    Event { t: t.into(), ..Event::default() }
}

pub static VKEYS: LazyLock<HashMap<String, u16>> = LazyLock::new(|| {
    let mut m: HashMap<String, u16> = [
        ("backspace", 0x08), ("tab", 0x09), ("enter", 0x0D), ("shift", 0x10), ("ctrl", 0x11), ("alt", 0x12),
        ("capslock", 0x14), ("esc", 0x1B), ("space", 0x20), ("pageup", 0x21), ("pagedown", 0x22), ("end", 0x23),
        ("home", 0x24), ("left", 0x25), ("up", 0x26), ("right", 0x27), ("down", 0x28), ("insert", 0x2D),
        ("delete", 0x2E), ("win", 0x5B), (";", 0xBA), ("=", 0xBB), (",", 0xBC), ("-", 0xBD), (".", 0xBE),
        ("printscreen", 0x2C), ("pause", 0x13), ("menu", 0x5D),
        ("num*", 0x6A), ("num+", 0x6B), ("num-", 0x6D), ("num.", 0x6E), ("num/", 0x6F),
        ("/", 0xBF), ("`", 0xC0), ("[", 0xDB), ("\\", 0xDC), ("]", 0xDD), ("'", 0xDE),
    ]
    .iter()
    .map(|&(k, v)| (k.to_string(), v))
    .collect();
    for c in b'a'..=b'z' {
        m.insert((c as char).to_string(), c.to_ascii_uppercase() as u16);
    }
    for c in b'0'..=b'9' {
        m.insert((c as char).to_string(), c as u16);
        m.insert(format!("num{}", c as char), (c - b'0') as u16 + 0x60);
    }
    for i in 1..=12 {
        m.insert(format!("f{i}"), 0x6F + i);
    }
    m
});

pub fn vkey(name: &str) -> Option<u16> {
    VKEYS.get(name).copied()
}

fn need(name: &str) -> Res<u16> {
    vkey(name).ok_or_else(|| err(format!("không có phím {name:?}")))
}

/// Thực hiện thao tác lần lượt và nhớ phím, nút chuột đang giữ, để nhả ra khi thiết
/// bị điều khiển mất kết nối giữa chừng.
pub struct Controller {
    d: Arc<dyn Desktop>,
    pub m: Mutex<Held>,
}

pub struct Held {
    keys: BTreeSet<u16>,
    buttons: BTreeSet<i32>,
    pub last: Instant,
    roll_x: i32, // phần cuộn còn phải rải
    roll_y: i32,
    roll_for: Duration,
    rolling: bool,
}

// Lệnh cuộn từ điện thoại tới theo từng cụm vì mạng lúc nhanh lúc chậm. Mỗi cụm kèm
// quãng thời gian ngón tay đã đi, và được rải đều lại trong chừng đó thời gian để hình
// không nhảy cục.
const ROLL_STEP: Duration = Duration::from_millis(8);
const ROLL_MIN: Duration = Duration::from_millis(24);
const ROLL_MAX: Duration = Duration::from_millis(80);

/// Đổi vị trí theo tỉ lệ trong khung m ra điểm ảnh của cả bàn làm việc.
pub fn spot(m: Rect, x: f64, y: f64) -> (i32, i32) {
    let at = |v: f64, n: i32| ((v * n as f64) as i32).max(0).min(n - 1);
    (m.x + at(x, m.w), m.y + at(y, m.h))
}

impl Controller {
    pub fn new(d: Arc<dyn Desktop>) -> Arc<Controller> {
        Arc::new(Controller {
            d,
            m: Mutex::new(Held {
                keys: BTreeSet::new(),
                buttons: BTreeSet::new(),
                last: long_ago(),
                roll_x: 0,
                roll_y: 0,
                roll_for: Duration::ZERO,
                rolling: false,
            }),
        })
    }

    pub fn touch(&self) {
        self.m.lock().last = Instant::now();
    }

    pub fn release_idle(&self, after: Duration) {
        let mut m = self.m.lock();
        if m.last.elapsed() > after {
            self.release_all(&mut m);
        }
    }

    fn release_all(&self, m: &mut Held) {
        for k in std::mem::take(&mut m.keys) {
            let _ = self.d.key(k, false);
        }
        for b in std::mem::take(&mut m.buttons) {
            let _ = self.d.button(b, false);
        }
    }

    fn key(&self, m: &mut Held, vk: u16, down: bool) -> Res<()> {
        if down {
            m.keys.insert(vk);
        } else {
            m.keys.remove(&vk);
        }
        self.d.key(vk, down)
    }

    fn press(&self, m: &mut Held, names: &[&str]) -> Res<()> {
        self.release_all(m);
        let vks = names.iter().map(|n| need(n)).collect::<Res<Vec<u16>>>()?;
        let r = (|| {
            for &vk in &vks {
                self.key(m, vk, true)?;
                std::thread::sleep(ms(8)); // vài ứng dụng bỏ sót tổ hợp phím quá nhanh
            }
            for &vk in vks.iter().rev() {
                self.key(m, vk, false)?;
            }
            Ok(())
        })();
        self.release_all(m);
        r
    }

    fn type_text(&self, m: &mut Held, s: &str) -> Res<()> {
        self.release_all(m);
        let s = s.replace("\r\n", "\n");
        // Xuống dòng bằng phím Enter sẽ gửi tin dở dang trong Zalo, Messenger, nên
        // đoạn nhiều dòng hoặc dài được dán nguyên khối.
        if s.contains(['\n', '\t']) || s.len() > 600 {
            self.d.copy_text(&s)?;
            return self.press(m, &["ctrl", "v"]);
        }
        self.d.type_text(&s)
    }

    pub fn paste_image(&self, f: &Frame) -> Res<()> {
        let mut m = self.m.lock();
        m.last = Instant::now();
        self.d.copy_image(f)?;
        self.press(&mut m, &["ctrl", "v"])
    }

    pub fn paste_files(&self, paths: &[PathBuf]) -> Res<()> {
        let mut m = self.m.lock();
        m.last = Instant::now();
        self.d.copy_files(paths)?;
        self.press(&mut m, &["ctrl", "v"])
    }

    /// Cuộn phần ứng với một khoảng thời gian; 0 là cuộn hết phần còn lại.
    fn roll(&self, m: &mut Held, step: Duration) -> Res<()> {
        let (mut dx, mut dy) = (m.roll_x, m.roll_y);
        if !step.is_zero() && step < m.roll_for {
            let (n, all) = (step.as_millis() as i32, m.roll_for.as_millis() as i32);
            dx = dx * n / all;
            dy = dy * n / all;
            m.roll_for -= step;
        } else {
            m.roll_for = Duration::ZERO;
        }
        m.roll_x -= dx;
        m.roll_y -= dy;
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        let r = self.d.wheel(dx, dy);
        if r.is_err() {
            m.roll_x = 0;
            m.roll_y = 0;
            m.roll_for = Duration::ZERO;
        }
        r
    }

    fn keep_rolling(&self) {
        loop {
            std::thread::sleep(ROLL_STEP);
            let mut m = self.m.lock();
            let _ = self.roll(&mut m, ROLL_STEP);
            if m.roll_x == 0 && m.roll_y == 0 {
                m.rolling = false;
                return;
            }
        }
    }

    pub fn apply(self: &Arc<Self>, area: Rect, events: &[Event]) -> Res<()> {
        let mut m = self.m.lock();
        m.last = Instant::now();
        for e in events {
            if e.t != "wheel" {
                self.roll(&mut m, Duration::ZERO)?; // phần cuộn còn lại thuộc về chỗ con trỏ đang đứng
            }
            match e.t.as_str() {
                "move" => {
                    if area.w <= 0 || area.h <= 0 {
                        return Err(err("không còn màn hình này"));
                    }
                    let (x, y) = spot(area, e.x, e.y);
                    self.d.move_to(x, y)?;
                }
                "down" | "up" => {
                    if !(0..=2).contains(&e.b) {
                        return Err(err("nút chuột không hợp lệ"));
                    }
                    m.buttons.remove(&e.b);
                    self.d.button(e.b, e.t == "down")?;
                    if e.t == "down" {
                        m.buttons.insert(e.b); // bị từ chối thì không có gì để nhả
                    }
                }
                "wheel" => {
                    let (dx, dy) = (e.dx.clamp(-2400, 2400), e.dy.clamp(-2400, 2400));
                    if e.ms <= 0 {
                        self.d.wheel(dx, dy)?; // chuột thật: từng nấc, giữ nguyên
                        continue;
                    }
                    m.roll_x += dx;
                    m.roll_y += dy;
                    m.roll_for = m.roll_for.max(ms(e.ms as u64)).max(ROLL_MIN).min(ROLL_MAX);
                    self.roll(&mut m, ROLL_STEP)?; // bước đầu chạy ngay để báo được lỗi
                    if !m.rolling {
                        m.rolling = true;
                        let c = self.clone();
                        go("cuộn", move || c.keep_rolling());
                    }
                }
                "keydown" | "keyup" => {
                    let vk = need(&e.k)?;
                    self.key(&mut m, vk, e.t == "keydown")?;
                }
                "press" => {
                    if !(0..=500).contains(&e.n) {
                        return Err(err("số lần bấm phím không hợp lệ"));
                    }
                    let keys: Vec<&str> = e.keys.iter().map(String::as_str).collect();
                    for _ in 0..e.n.max(1) {
                        self.press(&mut m, &keys)?;
                    }
                }
                "text" => self.type_text(&mut m, &e.s)?,
                "release" => self.release_all(&mut m),
                other => return Err(err(format!("thao tác {other:?} không hợp lệ"))),
            }
        }
        Ok(())
    }
}
