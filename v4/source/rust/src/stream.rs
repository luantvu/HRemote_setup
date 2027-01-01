//! Gửi màn hình thành luồng video H.264 trên một kết nối giữ mở, cho ứng dụng iPad. Trang
//! web vẫn dùng cách gửi từng mảnh JPEG trong screen.rs.
//!
//! Mỗi gói: 4 byte độ dài phần đầu, 4 byte độ dài video (đều là số nguyên thứ tự lớn
//! trước), phần đầu JSON, rồi video dạng Annex B. Gói không có video chỉ báo con trỏ, tình
//! trạng khóa, hoặc để giữ kết nối.

use crate::base::*;
use crate::desktop::{Desktop, Frame, Rect};
use serde::Serialize;
use std::io::{self, Write};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

pub const FPS: u32 = 60;
const STEP: Duration = Duration::from_millis(15); // nhịp nhanh nhất, hơi dày hơn 60 hình mỗi giây
const STILL: Duration = Duration::from_millis(40);
const BEAT: Duration = Duration::from_secs(2); // im lâu hơn thì gửi một gói rỗng
const POLISH: i32 = 4; // hình vừa đứng yên thì nén lại vài lần nữa cho nét
const LATE: i64 = 12; // số hình bên xem chưa báo nhận; quá mức này thì chờ, kẻo hình cũ dồn trên đường
const GIVE_UP: Duration = Duration::from_secs(10);

/// Bộ nén video của một luồng. Nhận hình NV12 cỡ chẵn, trả về các gói đã nén xong.
pub trait Video: Send {
    fn encode(&mut self, nv12: &[u8], key: bool) -> Res<Vec<Packet>>;
    fn name(&self) -> String;
}

pub struct Packet {
    pub key: bool,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Head {
    pub seq: i64,
    pub w: i32,
    pub h: i32,
    pub key: bool,
    pub cx: f64,
    pub cy: f64,
    pub mon: i32,
    pub monitors: i32,
    pub area: String, // gửi lại kèm thao tác, như FrameHead::area
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub cost: [f64; 3], // ms chụp, đổi màu, nén
}

/// Số của hình mới nhất bên xem đã nhận, None là bên đó không báo.
#[derive(Default)]
pub struct Seen(AtomicI64);

impl Seen {
    pub fn set(&self, n: i64) {
        self.0.fetch_max(n, Ordering::SeqCst);
    }
    fn get(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Đổi hình BGRX sang NV12 (BT.709, dải hẹp). Cỡ lẻ thì bỏ hàng, cột cuối.
pub fn nv12(f: &Frame, out: &mut Vec<u8>) {
    let (w, h) = ((f.w & !1) as usize, (f.h & !1) as usize);
    let line = f.w as usize * 4;
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    let bands = crate::scale::cores().clamp(1, 4);
    let rows = (h / 2).div_ceil(bands).max(1); // số cặp hàng mỗi luồng làm
    std::thread::scope(|sc| {
        for (i, (y, c)) in luma.chunks_mut(rows * 2 * w).zip(chroma.chunks_mut(rows * w)).enumerate() {
            let src = &f.pix[i * rows * 2 * line..];
            sc.spawn(move || band(src, line, w, y, c));
        }
    });
}

fn band(src: &[u8], line: usize, w: usize, y: &mut [u8], c: &mut [u8]) {
    for (n, row) in y.chunks_exact_mut(w).enumerate() {
        for (o, p) in row.iter_mut().zip(src[n * line..].chunks_exact(4)) {
            let (b, g, r) = (p[0] as u32, p[1] as u32, p[2] as u32);
            *o = ((47 * r + 157 * g + 16 * b + 128) / 256 + 16) as u8;
        }
    }
    for (n, row) in c.chunks_exact_mut(w).enumerate() {
        let (a, d) = (&src[2 * n * line..][..w * 4], &src[(2 * n + 1) * line..][..w * 4]);
        for ((o, p), q) in row.chunks_exact_mut(2).zip(a.chunks_exact(8)).zip(d.chunks_exact(8)) {
            let sum = |k: usize| p[k] as i32 + p[k + 4] as i32 + q[k] as i32 + q[k + 4] as i32;
            let (b, g, r) = (sum(0), sum(1), sum(2));
            o[0] = ((-26 * r - 86 * g + 112 * b + 512) / 1024 + 128).clamp(0, 255) as u8;
            o[1] = ((112 * r - 102 * g - 10 * b + 512) / 1024 + 128).clamp(0, 255) as u8;
        }
    }
}

pub fn record(h: &Head, data: &[u8]) -> Vec<u8> {
    let j = serde_json::to_vec(h).unwrap_or_default();
    let mut out = Vec::with_capacity(8 + j.len() + data.len());
    out.extend_from_slice(&(j.len() as u32).to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&j);
    out.extend_from_slice(data);
    out
}

fn millis(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e4).round() / 10.0
}

/// Phát cho tới khi bên xem ngắt. touch được gọi ở mỗi vòng để máy chủ biết còn người xem.
pub fn run(ctx: &Ctx, d: &dyn Desktop, mon: i32, seen: &Seen, mut touch: impl FnMut(), out: &mut dyn FnMut(&[u8]) -> io::Result<()>) -> Res<()> {
    let mut enc: Option<(Rect, Box<dyn Video>)> = None;
    let (mut now, mut sent, mut yuv) = (Frame::default(), Frame::default(), vec![]);
    let (mut seq, mut left, mut last, mut told) = (0, 0, (0, 0), Head::default());
    let (mut spoke, mut woke) = (long_ago(), long_ago());
    let mut waiting: Option<Instant> = None;
    loop {
        ctx.check()?;
        touch();
        // Bên xem chưa kịp nhận thì không chụp thêm: lúc nó kịp sẽ được hình mới nhất.
        if seq - seen.get() >= LATE {
            let from = *waiting.get_or_insert_with(Instant::now);
            if from.elapsed() > GIVE_UP {
                return Err(Error::of(Kind::Timeout, "bên xem không nhận hình"));
            }
            std::thread::sleep(ms(2));
            continue;
        }
        waiting = None;
        let turn = Instant::now();
        let mons = d.monitors();
        let at = if (0..mons.len() as i32).contains(&mon) { mon } else { 0 };
        let fresh = d.changed();
        let shot = Instant::now();
        let got = match mons.get(at as usize) {
            Some(&m) => d.capture(m, &mut now).map(|()| m),
            None => Err(crate::lock::locked(Kind::NoMonitor)),
        };
        let m = match got {
            Ok(m) => m,
            Err(e) => {
                let h = Head { seq, locked: true, note: e.text, mon: at, monitors: mons.len() as i32, ..Head::default() };
                if !told.locked || told.note != h.note || spoke.elapsed() > BEAT {
                    out(&record(&h, &[]))?;
                    (told, spoke) = (h, Instant::now());
                }
                drop(enc.take()); // lúc có hình lại thì bắt đầu bằng hình đủ
                if ctx.sleep(ms(200)) {
                    ctx.check()?;
                }
                continue;
            }
        };
        let took = millis(shot);
        if woke.elapsed() > secs(20) {
            woke = Instant::now();
            d.wake(false);
        }
        let begin = enc.as_ref().is_none_or(|(r, _)| *r != m);
        if begin {
            drop(enc.take()); // nhả bộ nén cũ trước, card chỉ cho mở vài bộ một lúc
            let v = d.video(m.w & !1, m.h & !1, FPS)?;
            log!("luồng video {}x{} bằng {}", m.w & !1, m.h & !1, v.name());
            enc = Some((m, v));
        }
        let moved = begin || now != sent;
        left = if moved { POLISH } else { left - 1 };
        let cursor = d.cursor();
        let mut head = Head {
            seq,
            w: m.w & !1,
            h: m.h & !1,
            cx: (cursor.0 - m.x) as f64 / m.w as f64,
            cy: (cursor.1 - m.y) as f64 / m.h as f64,
            mon: at,
            monitors: mons.len() as i32,
            area: format!("{},{},{},{}", m.x, m.y, m.w, m.h),
            ..Head::default()
        };
        if left >= 0 {
            let from = Instant::now();
            nv12(&now, &mut yuv);
            let paint = millis(from);
            let from = Instant::now();
            let (_, v) = enc.as_mut().expect("vừa mở ở trên");
            let packets = v.encode(&yuv, begin)?;
            head.cost = [took, paint, millis(from)];
            for p in packets {
                seq += 1;
                head.seq = seq;
                head.key = p.key;
                out(&record(&head, &p.data))?;
                spoke = Instant::now();
            }
            std::mem::swap(&mut now, &mut sent);
        } else if cursor != last || told.locked || spoke.elapsed() > BEAT {
            out(&record(&head, &[]))?;
            spoke = Instant::now();
        }
        told = head;
        last = cursor;
        let rest = STEP.saturating_sub(turn.elapsed());
        std::thread::sleep(rest);
        if left <= 0 {
            match &fresh {
                Some(f) => {
                    f.wait(STILL);
                }
                None => std::thread::sleep(STEP),
            }
        }
    }
}

/// Ghi một gói và đẩy đi ngay.
pub fn push(w: &mut crate::http::Resp, b: &[u8]) -> io::Result<()> {
    w.write_all(b)?;
    w.push()
}
