//! Gửi hình màn hình: mỗi trang đang xem chỉ nhận phần vừa đổi.

use crate::apps::AppWindow;
use crate::base::*;
use crate::desktop::{rect, Desktop, Frame, Rect};
use crate::scale::{all_black, cores};
use crate::server::POLL_MAX;
use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const TILE: i32 = 64;
const BAND_ROWS: i32 = 4; // mỗi mảnh ảnh cao tối đa 4 ô, để nén song song
const POLL_STEP: Duration = Duration::from_millis(40);
const POLL_BUSY: Duration = Duration::from_millis(15); // khi màn hình vừa đổi, ví dụ đang cuộn
const SETTLE: Duration = Duration::from_millis(2500);

const MAX_AHEAD: i64 = 8; // số hình trang được xin trước, khớp với depth trong remote.html
const TURN_STEP: Duration = Duration::from_millis(3);
const TURN_WAIT: Duration = Duration::from_millis(300);

const STIR: Duration = Duration::from_millis(400); // hai lần đổi hình lớn cách nhau dưới mức này là đang cuộn
const CALM: Duration = Duration::from_millis(150); // không còn đổi hình lớn trong chừng này thì gửi lại bản nét

/// Nhớ ảnh đã gửi lần trước cho một trang đang xem, để lần sau chỉ gửi phần thay đổi.
#[derive(Default)]
pub struct Viewer {
    m: Mutex<View>,
}

#[derive(Default)]
struct View {
    seq: i64,
    mon: i32,
    app: u64,
    front: u64,
    area: Rect,
    fast: bool,
    sent: Frame,
    next: Frame,
    last: (i32, i32),
    awake: Option<Instant>, // lần gần nhất nhắc Windows đừng tắt màn hình
    dark: bool,
    lock: String,
    moved: Option<Instant>, // lần gần nhất hình thay đổi
    began: Option<Instant>, // lúc bắt đầu chụp hình vừa gửi
    busy: Option<Instant>,  // lần gần nhất một phần lớn của hình thay đổi
    rough: Vec<bool>,       // ô đã gửi bản giảm nét, còn nợ bản nét
}

/// Vị trí theo tỉ lệ màn hình, từ 0 đến 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameHead {
    pub seq: i64,
    pub w: i32,
    pub h: i32,
    pub cx: f64,
    pub cy: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<Point>,
    pub mon: i32,
    pub monitors: i32,
    pub area: String, // khung của hình trên máy đích, gửi lại kèm thao tác
    #[serde(skip_serializing_if = "none")]
    pub app: u64, // hình chỉ gồm cửa sổ này
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub held: bool, // cửa sổ đang được thu theo điện thoại
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool, // cửa sổ xin xem đã đóng
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front: Option<AppWindow>, // ứng dụng khác vừa lên trước
    pub locked: bool, // không lấy được hình, lý do ở note
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lock: String, // đang thấy màn hình khóa: LOCK_ASK, LOCK_SAVED hoặc LOCK_FAILED
    pub dark: bool,           // hình chụp toàn màu đen
    pub cost: [i64; 3],       // ms chụp, ms nén, và 1 nếu chụp qua card đồ họa
    pub rects: Vec<[i32; 5]>, // x, y, rộng, cao, số byte JPEG
}

fn none(n: &u64) -> bool {
    *n == 0
}

/// Các vùng khác nhau giữa hai ảnh cùng cỡ, theo lưới ô vuông.
pub fn dirty(a: &Frame, b: &Frame) -> Vec<Rect> {
    let full = a.w != b.w || a.h != b.h || a.pix.len() != b.pix.len();
    let cols = (b.w + TILE - 1) / TILE;
    let mut out: Vec<Rect> = vec![];
    let mut open: HashMap<(i32, i32), usize> = HashMap::new(); // khoảng cột của dải trên -> vị trí trong out
    let mut row = vec![false; cols as usize];
    let mut y = 0;
    while y < b.h {
        let h = TILE.min(b.h - y);
        changed_tiles(a, b, y, h, full, &mut row);
        let mut now = HashMap::new();
        let mut c = 0;
        while c < cols {
            if !row[c as usize] {
                c += 1;
                continue;
            }
            let from = c;
            while c < cols && row[c as usize] {
                c += 1;
            }
            if let Some(&i) = open.get(&(from, c)).filter(|&&i| out[i].h < BAND_ROWS * TILE) {
                out[i].h += h;
                now.insert((from, c), i);
                continue;
            }
            let x = from * TILE;
            now.insert((from, c), out.len());
            out.push(rect(x, y, (c * TILE).min(b.w) - x, h));
        }
        open = now;
        y += TILE;
    }
    out
}

fn changed_tiles(a: &Frame, b: &Frame, y: i32, h: i32, full: bool, out: &mut [bool]) {
    out.fill(full);
    if full {
        return;
    }
    let line = b.w as usize * 4;
    let step = TILE as usize * 4;
    let from = y as usize * line;
    let to = from + h as usize * line;
    for (p, q) in a.pix[from..to].chunks_exact(line).zip(b.pix[from..to].chunks_exact(line)) {
        if p == q {
            continue; // phần lớn các dòng không đổi
        }
        for ((p, q), o) in p.chunks(step).zip(q.chunks(step)).zip(out.iter_mut()) {
            *o = *o || p != q;
        }
    }
}

/// Nén một vùng thành JPEG; step 2 thì thu nhỏ một nửa.
pub fn encode(f: &Frame, r: Rect, step: i32, quality: u8) -> Vec<u8> {
    use jpeg_encoder::{ColorType, Encoder};
    let (w, h) = ((r.w + step - 1) / step, (r.h + step - 1) / step);
    let line = f.w as usize * 4;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let y0 = (r.y + y * step) as usize;
        if step == 1 {
            let at = y0 * line + r.x as usize * 4;
            px.extend_from_slice(&f.pix[at..at + r.w as usize * 4]);
            continue;
        }
        let y1 = (y0 as i32 + step - 1).min(r.y + r.h - 1) as usize;
        for x in 0..w {
            let x0 = (r.x + x * step) as usize * 4;
            let x1 = (r.x + x * step + step - 1).min(r.x + r.w - 1) as usize * 4;
            let at = |y: usize, x: usize, c: usize| f.pix[y * line + x + c] as u32;
            for c in 0..3 {
                px.push(((at(y0, x0, c) + at(y0, x1, c) + at(y1, x0, c) + at(y1, x1, c)) / 4) as u8);
            }
            px.push(255);
        }
    }
    let mut out = Vec::with_capacity(px.len() / 12 + 700);
    if let Err(e) = Encoder::new(&mut out, quality).encode(&px, w as u16, h as u16, ColorType::Bgra) {
        log!("nén hình: {e}");
    }
    out
}

/// Nén nhiều vùng cùng lúc trên các nhân của máy.
fn encode_all(f: &Frame, rects: &[Rect], step: i32, quality: u8) -> Vec<Vec<u8>> {
    let n = cores().min(rects.len());
    if n <= 1 {
        return rects.iter().map(|&r| encode(f, r, step, quality)).collect();
    }
    let next = AtomicUsize::new(0);
    let parts: Vec<Mutex<Vec<u8>>> = rects.iter().map(|_| Mutex::default()).collect();
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(&r) = rects.get(i) else { return };
        *parts[i].lock() = encode(f, r, step, quality);
    };
    std::thread::scope(|sc| {
        for _ in 1..n {
            sc.spawn(work);
        }
        work();
    });
    parts.into_iter().map(Mutex::into_inner).collect()
}

fn pixels_in(rects: &[Rect]) -> i64 {
    rects.iter().map(|r| r.w as i64 * r.h as i64).sum()
}

fn since(t: Option<Instant>) -> Duration {
    t.map_or(Duration::MAX, |t| t.elapsed())
}

impl View {
    /// Ghi các ô vừa gửi bản giảm nét.
    fn owes(&mut self, rects: &[Rect]) {
        let (cols, rows) = ((self.next.w + TILE - 1) / TILE, (self.next.h + TILE - 1) / TILE);
        self.rough.resize((cols * rows) as usize, false);
        for r in rects {
            for y in r.y / TILE..(r.y + r.h + TILE - 1) / TILE {
                for x in r.x / TILE..(r.x + r.w + TILE - 1) / TILE {
                    self.rough[(y * cols + x) as usize] = true;
                }
            }
        }
    }

    /// Làm các ô còn nợ khác đi trong ảnh đã gửi, để dirty tính chúng là vừa đổi.
    fn owe(&mut self) {
        let cols = (self.next.w + TILE - 1) / TILE;
        for (i, _) in self.rough.iter().enumerate().filter(|x| *x.1) {
            let i = i as i32;
            let o = ((i / cols * TILE * self.next.w + i % cols * TILE) * 4) as usize;
            self.sent.pix[o] = !self.next.pix[o];
        }
        self.rough.clear();
    }
}

/// Một lần xin hình.
#[derive(Default)]
pub struct Ask<'a> {
    pub seq: i64,
    pub mon: i32,
    pub app: u64,
    pub held: Option<&'a dyn Fn(u64) -> bool>,
    pub fast: bool,
    pub caret: bool,
    pub soft: bool,
}

impl Viewer {
    /// Giữ khóa khi tới lượt lần xin hình này. Trang xin trước vài hình để không mất một
    /// vòng đi về cho mỗi hình; seq là số của hình đứng ngay trước hình nó xin, nên lần xin
    /// tới sớm thì đợi các lần trước nó. Lần trước không tới thì thôi đợi, và poll gửi đủ
    /// ảnh.
    fn turn(&self, ctx: &Ctx, seq: i64) -> Res<MutexGuard<'_, View>> {
        let mut wait = TURN_WAIT;
        loop {
            let v = self.m.lock(); // lần trước đang chạy thì đợi ở đây, không tính vào wait
            ctx.check()?;
            if seq <= v.seq || seq > v.seq + MAX_AHEAD || wait.is_zero() {
                return Ok(v);
            }
            drop(v);
            std::thread::sleep(TURN_STEP);
            wait = wait.saturating_sub(TURN_STEP);
        }
    }

    /// Chờ tới khi màn hình hoặc con trỏ thay đổi rồi trả về gói dữ liệu cho trang xem: 4
    /// byte độ dài, phần đầu JSON, rồi các mảnh JPEG nối nhau.
    pub fn poll(&self, ctx: &Ctx, d: &dyn Desktop, ask: &Ask) -> Res<Vec<u8>> {
        let mut guard = self.turn(ctx, ask.seq)?;
        let v = &mut *guard;
        let rest = POLL_BUSY.saturating_sub(since(v.began));
        if !rest.is_zero() {
            std::thread::sleep(rest); // trang xin trước nhiều hình, nên phải tự giữ nhịp để máy đích không chạy hết sức
        }
        let (mut mon, app, fast) = (ask.mon, ask.app, ask.fast);
        let mut full = ask.seq != v.seq || ask.seq == 0 || mon != v.mon || app != v.app || fast != v.fast;
        let (step, quality) = if fast { (2, 55) } else { (1, 75) };
        let start = Instant::now();
        loop {
            let mons = d.monitors();
            if mons.is_empty() {
                return pack(&FrameHead { locked: true, note: crate::lock::locked(Kind::NoMonitor).text, ..FrameHead::default() }, &[]);
            }
            if mon < 0 || mon as usize >= mons.len() {
                mon = 0;
                full = true;
            }
            let mut m = mons[mon as usize];
            let (mut front, mut gone, mut single) = (None, false, false);
            if app != 0 && !d.locked() {
                match d.app_area(app) {
                    Some((area, f)) => {
                        m = area;
                        front = f;
                        single = true;
                    }
                    None => gone = true,
                }
            }
            let front_id = front.as_ref().map_or(0, |f: &AppWindow| f.id);
            let mut head = FrameHead {
                seq: v.seq,
                w: (m.w + step - 1) / step,
                h: (m.h + step - 1) / step,
                mon,
                monitors: mons.len() as i32,
                gone,
                front,
                area: format!("{},{},{},{}", m.x, m.y, m.w, m.h),
                ..FrameHead::default()
            };
            if single {
                head.app = app;
                head.held = ask.held.is_some_and(|f| f(app));
            }
            let fresh = d.changed(); // hỏi trước khi chụp, để không sót hình tới ngay sau đó
            let shot = Instant::now();
            if let Err(e) = d.capture(m, &mut v.next) {
                // Lúc khóa và mở khóa, Windows đổi màn hình trong một hai giây; chờ qua lúc
                // đó rồi mới báo, để không hiện thông báo thoáng qua.
                if matches!(e.kind, Kind::SignIn | Kind::NoPicture) && start.elapsed() < SETTLE {
                    if ctx.sleep(ms(100)) {
                        ctx.check()?;
                    }
                    continue;
                }
                // Trang sẽ hỏi lại sau; seq 0 buộc lần tới gửi đủ ảnh.
                v.seq += 1;
                head.seq = 0;
                head.locked = true;
                if e.locked() {
                    head.note = e.text;
                }
                return pack(&head, &[]);
            }
            head.cost[0] = shot.elapsed().as_millis() as i64;
            head.cost[2] = fresh.is_some() as i64;
            if d.locked() {
                head.lock = d.lock_state().shown().into();
            }
            let dark = !single && all_black(&v.next); // cửa sổ nền đen là chuyện thường
            if dark != v.dark || since(v.awake) > secs(20) || dark && since(v.awake) > secs(5) {
                if dark != v.dark {
                    log!("hình chụp toàn màu đen: {dark}, màn hình {}x{}, có {} màn hình", m.w, m.h, mons.len());
                }
                v.dark = dark;
                v.awake = Some(Instant::now());
                d.wake(dark);
            }
            head.dark = dark;
            let cursor = d.cursor();
            let share = |x: i32, y: i32| Point { x: (x - m.x) as f64 / m.w as f64, y: (y - m.y) as f64 / m.h as f64 };
            let c = share(cursor.0, cursor.1);
            head.cx = c.x;
            head.cy = c.y;
            if ask.caret {
                let p = d.caret().map(|c| share(c.x, c.y + c.h / 2));
                head.caret = p.filter(|p| (0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y));
            }
            if full || v.sent.w != v.next.w || v.sent.h != v.next.h {
                v.sent.w = 0;
                v.rough.clear();
            }
            let mut rects = dirty(&v.sent, &v.next);
            let mut shrink = step;
            if !fast && v.sent.w > 0 && pixels_in(&rects) * 6 > v.next.w as i64 * v.next.h as i64 {
                // Đang cuộn: gửi bản giảm nét cho kịp, hình yên rồi thì gửi lại bản nét.
                if ask.soft && since(v.busy) < STIR {
                    shrink = 2;
                    v.owes(&rects);
                }
                v.busy = Some(Instant::now());
            } else if !v.rough.is_empty() && since(v.busy) > CALM {
                v.owe();
                rects = dirty(&v.sent, &v.next);
            }
            if !rects.is_empty() || head.lock != v.lock || gone || front_id != v.front || m != v.area || cursor != v.last || start.elapsed() > POLL_MAX {
                let from = Instant::now();
                let parts = encode_all(&v.next, &rects, shrink, quality);
                head.cost[1] = from.elapsed().as_millis() as i64;
                head.rects = rects
                    .iter()
                    .zip(&parts)
                    .map(|(r, p)| [r.x / step, r.y / step, (r.w + step - 1) / step, (r.h + step - 1) / step, p.len() as i32])
                    .collect();
                if !rects.is_empty() {
                    v.moved = Some(Instant::now());
                    v.began = Some(shot);
                }
                v.seq += 1;
                v.lock = head.lock.clone();
                v.app = app;
                v.front = front_id;
                v.area = m;
                v.mon = mon;
                v.fast = fast;
                v.last = cursor;
                std::mem::swap(&mut v.sent, &mut v.next);
                head.seq = v.seq;
                return pack(&head, &parts);
            }
            let nap = if since(v.moved) < secs(1) || !v.rough.is_empty() { POLL_BUSY } else { POLL_STEP };
            match &fresh {
                Some(f) => {
                    f.wait(nap);
                }
                None => std::thread::sleep(nap),
            }
            ctx.check()?;
        }
    }
}

pub fn pack(h: &FrameHead, parts: &[Vec<u8>]) -> Res<Vec<u8>> {
    let j = serde_json::to_vec(h)?;
    let mut out = Vec::with_capacity(4 + j.len() + parts.iter().map(Vec::len).sum::<usize>());
    out.extend_from_slice(&(j.len() as u32).to_be_bytes());
    out.extend_from_slice(&j);
    for p in parts {
        out.extend_from_slice(p);
    }
    Ok(out)
}
