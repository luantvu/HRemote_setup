//! Một máy đích nhìn từ máy đang điều khiển. Nó nói chuyện với HRemote trên máy đó bằng
//! đúng các lệnh mà trang trên điện thoại dùng.

use crate::account::{no_hremote, no_name, Machine};
use crate::base::*;
use crate::clipboard::{parse_clip, Clip};
use crate::desktop::{rect, Frame, Rect};
use crate::files::{Bundle, FILES_KIND};
use crate::http::{read_json, unescape};
use crate::input::Event;
use crate::net::{Body, Client, Reply};
use crate::online::News;
use crate::picture::png_of;
use crate::screen::FrameHead;
use crate::server::{COOKIE, MAX_PHOTO};
use crate::update::newer;
use parking_lot::Mutex;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Link {
    pub host: String,
    pub name: String,
    pub ip: String,
    keys: Arc<Keyring>,
    http: Client,
    id: Mutex<String>, // máy kia nhận ra mỗi lần mở cửa sổ điều khiển bằng mã này
    pub base: String, // "https://máy"; kiểm thử thay bằng máy chủ tại chỗ
    m: Mutex<Queue>,
    wake: Signal,
}

#[derive(Default)]
struct Queue {
    events: Vec<Event>,
    mon: i32,
    news: News,                  // máy kia đang cập nhật tới đâu
    ver: String,                 // phiên bản máy kia gửi kèm hình
    upload: Option<Arc<Signal>>, // bật khi ảnh đang chép sang máy đích đã xong
    trip: f64,                   // ms một vòng đi về, đo từ các thao tác vừa gửi
    load: f64,                   // ms tải thân một hình
}

/// Một hình đã giải nén, chờ tới lượt vẽ.
pub struct Shot {
    pub head: FrameHead,
    imgs: Vec<Frame>,
}

impl Shot {
    /// Vẽ vào canvas. Vùng thay đổi được trả về để cửa sổ chỉ vẽ lại phần đó.
    pub fn paint(self, canvas: &Mutex<Frame>) -> Res<(FrameHead, Vec<Rect>)> {
        let head = self.head;
        if head.locked {
            return Ok((head, vec![]));
        }
        let mut c = canvas.lock();
        let mut changed = vec![];
        if c.w != head.w || c.h != head.h {
            *c = Frame::new(head.w, head.h);
            changed.push(rect(0, 0, head.w, head.h));
        }
        for (x, im) in head.rects.iter().zip(&self.imgs) {
            changed.push(rect(x[0], x[1], x[2], x[3]));
            paste(&mut c, im, x[0], x[1]);
        }
        Ok((head, changed))
    }
}

pub fn unpaired() -> Error {
    Error::of(Kind::Unpaired, "chưa được ghép")
}

pub fn old_peer() -> Error {
    Error::of(Kind::OldPeer, "Máy này đang chạy HRemote bản cũ. Hãy cập nhật HRemote trên máy đó.")
}

/// Chỉ dùng trong hàng đợi: chép chữ trong s sang máy đích.
pub const CLIP_EVENT: &str = "clip";

/// Thả ra thì lệnh dán đang chờ được đi tiếp.
pub struct Arrived(Arc<Signal>);

impl Drop for Arrived {
    fn drop(&mut self) {
        self.0.set();
    }
}

pub fn clip_seq(r: &Reply) -> u32 {
    r.headers.get("X-HRemote-Clip").parse().unwrap_or(0)
}

pub fn host_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Máy tính".into())
}

/// Những hình đang xin trước, theo thứ tự.
#[derive(Default)]
pub struct Ahead {
    cut: Ctx,
    asked: (i32, bool), // màn hình và độ nét đã xin
    wait: VecDeque<Receiver<Res<Shot>>>,
}

impl Ahead {
    /// Bỏ mọi hình đang chờ.
    fn drop_all(&mut self) {
        self.cut.cancel();
        self.wait.clear();
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.drop_all();
    }
}

impl Link {
    pub fn new(m: &Machine, keys: Arc<Keyring>) -> Link {
        Link {
            host: m.host.clone(),
            name: m.name.clone(),
            ip: m.ip.clone(),
            keys,
            http: Client::to(&m.ip),
            id: Mutex::new(random_hex(8)),
            base: format!("https://{}", m.host),
            m: Mutex::default(),
            wake: Signal::default(),
        }
    }

    pub fn send(&self, ctx: &Ctx, method: &str, path: &str, kind: &str, body: Body) -> Res<Reply> {
        let cookie = format!("{COOKIE}={}", self.keys.get(&self.host));
        let mut head = vec![("Origin", self.base.as_str())];
        if !kind.is_empty() {
            head.push(("Content-Type", kind));
        }
        if cookie.len() > COOKIE.len() + 1 {
            head.push(("Cookie", &cookie));
        }
        self.http.send(ctx, method, &format!("{}{path}", self.base), &head, body).map_err(|e| match e.kind {
            Kind::Other => Error::of(Kind::Offline, e.text),
            _ => e,
        })
    }

    /// Mã mới để máy kia biết đây là một lần mở mới và nhường lại.
    pub fn renew(&self) {
        *self.id.lock() = random_hex(8);
    }

    /// Xin vào máy đích: bằng tài khoản Tailscale nếu code rỗng, không thì bằng mã ghép.
    pub fn enter(&self, ctx: &Ctx, code: &str) -> Res<()> {
        let path = if code.is_empty() { "/api/join" } else { "/api/pair" };
        let body = serde_json::json!({ "code": code, "name": host_name() }).to_string();
        let mut r = self.send(ctx, "POST", path, "application/json", Body::Bytes(body.as_bytes()))?;
        if code.is_empty() && matches!(r.status, 403 | 404 | 405) {
            return Err(Error::of(Kind::NeedCode, "cần mã ghép"));
        }
        if r.status != 204 {
            return Err(err(r.said()));
        }
        match r.cookie(COOKIE) {
            Some(k) => self.keys.set(&self.host, &k),
            None => Err(err("Máy đích trả lời không đúng.")),
        }
    }

    /// Nhận một lần cập nhật màn hình và vẽ vào canvas.
    pub fn frame(&self, ctx: &Ctx, canvas: &Mutex<Frame>, seq: i64, mon: i32, fast: bool) -> Res<(FrameHead, Vec<Rect>)> {
        self.fetch(ctx, seq, mon, fast)?.paint(canvas)
    }

    /// Như frame, nhưng luôn có sẵn vài hình đang trên đường. seq 0 là làm lại từ đầu.
    pub fn next(self: &Arc<Self>, ctx: &Ctx, a: &mut Ahead, canvas: &Mutex<Frame>, mut seq: i64, mon: i32, fast: bool) -> Res<(FrameHead, Vec<Rect>)> {
        if a.asked != (mon, fast) {
            seq = 0;
        }
        if seq == 0 {
            a.drop_all();
            (a.cut, a.asked) = (ctx.with_cancel(), (mon, fast));
        }
        // Chưa biết số của hình đầu thì chưa xin trước được.
        let want = if seq == 0 { 1 } else { self.depth() };
        while a.wait.len() < want {
            let (say, heard) = channel();
            let (me, ctx, seq) = (self.clone(), a.cut.clone(), if seq == 0 { 0 } else { seq + a.wait.len() as i64 });
            go("xin hình", move || drop(say.send(me.fetch(&ctx, seq, mon, fast))));
            a.wait.push_back(heard);
        }
        let got = a.wait.pop_front().and_then(|h| h.recv().ok());
        got.unwrap_or_else(|| Err(err("không nhận được hình")))?.paint(canvas)
    }

    /// Nên xin trước mấy hình. Xin từng hình một thì mỗi hình mất trọn một vòng đi về, nên
    /// mạng 60 ms chỉ được chừng 15 hình mỗi giây. Mạng tải chậm thì xin từng hình, kẻo
    /// hình cũ dồn lại trên đường. Bản cũ hơn 2.41 chưa biết trả lời theo thứ tự.
    pub fn depth(&self) -> usize {
        let m = self.m.lock();
        if m.ver.is_empty() || newer("2.41", &m.ver) || m.load > 80.0 {
            return 1;
        }
        let trip = if m.trip == 0.0 { 40.0 } else { m.trip }; // chưa gửi thao tác nào thì chưa đo được
        (2 + (trip / 30.0).ceil() as usize).min(6)
    }

    /// Xin một hình và giải nén, chưa vẽ. seq là số của hình đứng ngay trước nó.
    pub fn fetch(&self, ctx: &Ctx, seq: i64, mon: i32, fast: bool) -> Res<Shot> {
        let q = format!("/api/screen?v={}&seq={seq}&mon={mon}&fast={}&soft=1", self.id.lock(), fast as u8);
        let mut r = self.send(&ctx.with_timeout(secs(15)), "GET", &q, "", Body::None)?;
        match r.status {
            200 => {}
            401 => return Err(unpaired()),
            502 => return Err(no_hremote()), // Tailscale trả lời thay vì HRemote không chạy
            403 => return Err(no_name()),
            _ => return Err(err(r.said())),
        }
        self.hear(&r);
        let from = Instant::now();
        let b = r.read_max(128 << 20)?;
        {
            let mut m = self.m.lock();
            m.load = m.load * 0.7 + from.elapsed().as_secs_f64() * 1e3 * 0.3;
        }
        let (head, parts) = unpack(&b)?;
        if head.locked {
            return Ok(Shot { head, imgs: vec![] });
        }
        let mut imgs: Vec<Res<Frame>> = vec![];
        std::thread::scope(|sc| {
            let n = crate::scale::cores();
            let lanes: Vec<_> = parts
                .chunks(parts.len().div_ceil(n).max(1))
                .map(|c| sc.spawn(move || c.iter().map(|p| open_jpeg(p)).collect::<Vec<_>>()))
                .collect();
            for l in lanes {
                imgs.extend(l.join().unwrap_or_default());
            }
        });
        let imgs = imgs.into_iter().collect::<Res<Vec<Frame>>>()?;
        if imgs.len() != head.rects.len() {
            return Err(err("dữ liệu hình không đúng"));
        }
        Ok(Shot { head, imgs })
    }

    /// Đọc tin cập nhật gửi kèm mỗi hình.
    fn hear(&self, r: &Reply) {
        let t = unescape(r.headers.get("X-HRemote-Update"), false).unwrap_or_default();
        let n = if t.is_empty() { News::default() } else { read_json(t.as_bytes()).unwrap_or_default() };
        let mut m = self.m.lock();
        m.news = n;
        m.ver = r.headers.get("X-HRemote-Version").into();
    }

    pub fn heard(&self) -> (News, String) {
        let m = self.m.lock();
        (m.news.clone(), m.ver.clone())
    }

    /// Bấm Cập nhật thay người đang ngồi ở máy kia.
    pub fn update(&self, ctx: &Ctx) -> Res<(String, bool)> {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Said {
            message: String,
            started: bool,
        }
        let mut r = self.send(&ctx.with_timeout(secs(20)), "POST", "/api/update/now", "", Body::None)?;
        if r.status != 200 {
            return Err(err(r.said()));
        }
        let v: Said = r.json(4096)?;
        Ok((v.message, v.started))
    }

    /// Xếp thao tác vào hàng đợi; pump gửi lần lượt nên máy đích nhận đúng thứ tự.
    pub fn push(&self, mon: i32, events: impl IntoIterator<Item = Event>) {
        {
            let mut m = self.m.lock();
            m.mon = mon;
            for e in events {
                match m.events.last_mut() {
                    Some(l) if e.t == "move" && l.t == "move" => *l = e,
                    Some(l) if e.t == "wheel" && l.t == "wheel" => {
                        l.dx += e.dx;
                        l.dy += e.dy;
                    }
                    _ => m.events.push(e),
                }
            }
        }
        self.wake.set();
    }

    pub fn pump(&self, ctx: &Ctx, report: &dyn Fn(Error)) {
        while !ctx.done() {
            if !self.wake.take(ms(200)) {
                continue;
            }
            while !ctx.done() {
                let (events, mon, upload) = {
                    let mut m = self.m.lock();
                    // Chữ vừa chép phải tới trước phím Ctrl+V bấm sau nó.
                    let cut = match m.events.iter().position(|e| e.t == CLIP_EVENT) {
                        Some(i) => i.max(1),
                        None => m.events.len(),
                    };
                    let rest = m.events.split_off(cut);
                    (std::mem::replace(&mut m.events, rest), m.mon, m.upload.clone())
                };
                if events.is_empty() {
                    break;
                }
                if events[0].t == CLIP_EVENT {
                    if let Err(e) = self.send_clip(ctx, &Clip::text(events[0].s.clone())) {
                        if !ctx.done() {
                            report(e);
                        }
                    }
                    continue;
                }
                if let Some(u) = upload.filter(|_| pastes(&events)) {
                    while !u.wait(ms(100)) {
                        if ctx.done() {
                            return;
                        }
                    }
                }
                let body = serde_json::json!({ "mon": mon, "events": events }).to_string();
                let from = Instant::now();
                let r = self.send(&ctx.with_timeout(secs(20)), "POST", "/api/input", "application/json", Body::Bytes(body.as_bytes()));
                let r = r.and_then(|mut r| if matches!(r.status, 204 | 401) { Ok(()) } else { Err(err(r.said())) });
                if r.is_ok() {
                    let mut m = self.m.lock();
                    let took = from.elapsed().as_secs_f64() * 1e3;
                    m.trip = if m.trip == 0.0 { took } else { m.trip * 0.8 + took * 0.2 };
                }
                if let Err(e) = r {
                    if !ctx.done() {
                        self.m.lock().events.clear(); // thao tác cũ không còn đúng chỗ khi nối lại
                        report(e);
                    }
                }
            }
        }
    }

    /// Bắt lệnh dán chờ tới khi giá trị trả về được thả.
    pub fn hold_pastes(&self) -> Arrived {
        let s = Signal::new();
        self.m.lock().upload = Some(s.clone());
        Arrived(s)
    }

    /// Chép ảnh ở luồng riêng để chuột không bị khựng; chỉ lệnh dán phải chờ.
    pub fn send_image(self: &Arc<Self>, ctx: &Ctx, f: Frame, report: impl Fn(Error) + Send + 'static) {
        let arrived = self.hold_pastes();
        let (me, ctx) = (self.clone(), ctx.clone());
        go("gửi ảnh", move || {
            let _arrived = arrived;
            if let Err(e) = me.send_clip(&ctx, &Clip::image(f)) {
                if !ctx.done() {
                    report(e);
                }
            }
        });
    }

    pub fn send_clip(&self, ctx: &Ctx, v: &Clip) -> Res<u32> {
        let png = v.image.as_ref().map(png_of);
        let (kind, body) = match &png {
            Some(b) => ("image/png", b.as_slice()),
            None => ("text/plain; charset=utf-8", v.text.as_bytes()),
        };
        let mut r = self.send(&ctx.with_timeout(secs(60)), "POST", "/api/clipboard", kind, Body::Bytes(body))?;
        match r.status {
            204 => Ok(clip_seq(&r)),
            404 | 405 => Err(old_peer()),
            _ => Err(err(r.said())),
        }
    }

    /// Chờ tới khi máy đích có nội dung mới được chép. None là hết giờ chờ mà không có gì.
    pub fn wait_clip(&self, ctx: &Ctx, since: u32) -> Res<(Option<Clip>, u32)> {
        let mut r = self.send(&ctx.with_timeout(secs(90)), "GET", &format!("/api/clipboard?since={since}&files=1"), "", Body::None)?;
        match r.status {
            200 => {}
            204 => return Ok((None, clip_seq(&r))),
            404 => return Err(old_peer()),
            401 => return Err(unpaired()),
            _ => return Err(err(r.said())),
        }
        let seq = clip_seq(&r);
        let kind = r.headers.get("Content-Type").to_string();
        if kind == FILES_KIND {
            let offer: Bundle = r.json(1 << 16)?;
            return Ok((Some(Clip { offer: Some(offer), ..Clip::default() }), seq));
        }
        let b = r.read_max(MAX_PHOTO + 1)?;
        Ok((Some(parse_clip(&kind, b)?), seq))
    }
}

fn pastes(events: &[Event]) -> bool {
    events.iter().any(|e| e.t == "keydown" && (e.k == "v" || e.k == "insert"))
}

/// Tách gói do pack tạo ra và từ chối gói có kích thước vô lý.
pub fn unpack(b: &[u8]) -> Res<(FrameHead, Vec<&[u8]>)> {
    let bad = || err("dữ liệu hình không đúng");
    let n = u32::from_be_bytes(b.get(..4).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let rest = &b[4..];
    if n > rest.len() {
        return Err(bad());
    }
    let (j, mut rest) = rest.split_at(n);
    let h: FrameHead = read_json(j).map_err(|_| bad())?;
    if !(0..=16384).contains(&h.w) || !(0..=16384).contains(&h.h) || !h.locked && h.w * h.h == 0 {
        return Err(bad());
    }
    let mut parts = vec![];
    for r in &h.rects {
        let inside = r[0] >= 0 && r[1] >= 0 && r[2] >= 1 && r[3] >= 1 && r[0] as i64 + r[2] as i64 <= h.w as i64 && r[1] as i64 + r[3] as i64 <= h.h as i64;
        if !inside || r[4] < 0 || r[4] as usize > rest.len() {
            return Err(bad());
        }
        let (p, more) = rest.split_at(r[4] as usize);
        parts.push(p);
        rest = more;
    }
    Ok((h, parts))
}

fn open_jpeg(b: &[u8]) -> Res<Frame> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let opt = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA).set_max_width(16384).set_max_height(16384);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), opt);
    let pix = d.decode().map_err(|e| err(format!("ảnh không đúng dạng: {e}")))?;
    let (w, h) = d.dimensions().ok_or_else(|| err("ảnh không đúng dạng"))?;
    if pix.len() != w * h * 4 {
        return Err(err("ảnh không đúng dạng"));
    }
    Ok(Frame { w: w as i32, h: h as i32, pix })
}

/// Ảnh nhỏ hơn vùng của nó thì phần thiếu giữ nguyên, lớn hơn thì cắt.
fn paste(dst: &mut Frame, src: &Frame, x: i32, y: i32) {
    let w = src.w.min(dst.w - x).max(0) as usize * 4;
    let line = dst.w as usize * 4;
    for j in 0..src.h.min(dst.h - y).max(0) as usize {
        let at = (y as usize + j) * line + x as usize * 4;
        dst.pix[at..at + w].copy_from_slice(&src.pix[j * src.w as usize * 4..][..w]);
    }
}

/// Khóa của các máy đích đã vào được, trong thư mục dữ liệu của người dùng Windows hiện
/// tại.
pub struct Keyring {
    path: PathBuf,
    list: Mutex<BTreeMap<String, String>>,
}

impl Keyring {
    pub fn load(dir: &Path) -> Arc<Keyring> {
        let path = dir.join("machines.json");
        // Tệp hỏng: vào lại từ đầu.
        let list = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Keyring { path, list: Mutex::new(list) })
    }
    pub fn get(&self, host: &str) -> String {
        self.list.lock().get(host).cloned().unwrap_or_default()
    }
    pub fn set(&self, host: &str, key: &str) -> Res<()> {
        let mut l = self.list.lock();
        l.insert(host.into(), key.into());
        write_whole(&self.path, &serde_json::to_vec_pretty(&*l)?)
    }
}

pub const FRAME_WAIT: Duration = Duration::from_secs(15);
