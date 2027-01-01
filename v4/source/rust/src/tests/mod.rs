//! Kiểm thử chung: máy đích giả, máy chủ thật trên cổng tạm, và trình gọi HTTP tối giản.

mod apps;
mod draw;
mod files;
mod guard;
mod ios;
mod keys;
mod link;
mod lock;
mod present;
mod scan;
mod screen;
mod server;
mod stream;
mod tools;
mod update;
mod voice;

use crate::account::Machine;
use crate::apps::{AppPlace, AppWindow};
use crate::auth::Devices;
use crate::base::*;
use crate::client::{Keyring, Link};
use crate::clipboard::Clip;
use crate::desktop::*;
use crate::display::{mode, pick_modes, ModeChange, ScreenMode, ScreenModes};
use crate::http::{Headers, Service};
use crate::lock::LockState;
use crate::server::{Server, COOKIE};
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
pub use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Thư mục tạm, tự xóa khi hết kiểm thử.
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new() -> Dir {
        let d = std::env::temp_dir().join(format!("hremote-test-{}", random_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for Dir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

#[derive(Default)]
pub struct Fake {
    pub screen: Frame,
    pub log: Vec<String>,
    pub locked: bool,
    pub asleep: bool,
    pub bad_secret: bool,
    pub lock: LockState,
    pub refuse: Option<Error>,
    pub slow: i32, // số lần mở khóa hỏng vì màn hình chưa dậy
    pub idle: Duration,
    pub scroll: &'static str,
    pub asked: (i32, i32),
    pub apps: Vec<AppWindow>,
    pub area: Rect,
    pub front: Option<AppWindow>,
    pub fit_err: Option<Error>,
    pub zoom: &'static str,
    pub image: Option<Frame>,
    pub changed: Option<Arc<Signal>>,
    pub woken: bool,
    pub caret: Option<Rect>,
    pub clip: Clip,
    pub clip_seq: u32,
    pub video: bool,
    pub film: Option<Arc<Vec<crate::stream::Packet>>>,
}

#[derive(Clone)]
pub struct Pc(pub Arc<Mutex<Fake>>);

impl Pc {
    pub fn new(w: i32, h: i32) -> Pc {
        Pc(Arc::new(Mutex::new(Fake { screen: Frame::new(w, h), ..Fake::default() })))
    }
    fn add(&self, s: String) -> Res<()> {
        self.0.lock().log.push(s);
        Ok(())
    }
    pub fn take(&self) -> String {
        std::mem::take(&mut self.0.lock().log).join(" ")
    }
    pub fn fill(&self, r: Rect, bgr: [u8; 3]) {
        let mut f = self.0.lock();
        let w = f.screen.w;
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let at = ((y * w + x) * 4) as usize;
                f.screen.pix[at..at + 3].copy_from_slice(&bgr);
            }
        }
    }
}

impl Desktop for Pc {
    fn monitors(&self) -> Vec<Rect> {
        let f = self.0.lock();
        vec![rect(0, 0, f.screen.w, f.screen.h), rect(f.screen.w, -50, f.screen.w, f.screen.h)]
    }
    fn modes(&self, _: i32) -> Res<ScreenModes> {
        Ok(pick_modes(&[mode(1920, 1080), mode(1280, 720)], mode(1920, 1080), mode(1920, 1080)))
    }
    fn set_mode(&self, _: i32, m: ScreenMode) -> Res<ModeChange> {
        self.add(format!("mode{m}"))?;
        let (a, b) = (self.clone(), self.clone());
        Ok(ModeChange { keep: Box::new(move || a.add("keep".into())), undo: Box::new(move || b.add("undo".into())) })
    }
    fn locked(&self) -> bool {
        self.0.lock().asleep
    }
    fn lock_state(&self) -> LockState {
        self.0.lock().lock.clone()
    }
    fn unlock(&self, retry: bool) -> Res<()> {
        let mut f = self.0.lock();
        if f.lock.failed && !retry {
            return Err(err("chờ lưu lại"));
        }
        f.log.push("unlock".into());
        if f.slow > 0 {
            f.slow -= 1;
            return Err(err("chưa thấy ô mật khẩu"));
        }
        if f.bad_secret {
            f.lock.failed = true;
            return Err(err("sai"));
        }
        f.asleep = false;
        f.lock.failed = false;
        Ok(())
    }
    fn lock_screen(&self) {
        let _ = self.add("lock".into());
        self.0.lock().asleep = true;
    }
    fn idle(&self) -> Duration {
        self.0.lock().idle
    }
    fn capture(&self, r: Rect, out: &mut Frame) -> Res<()> {
        let f = self.0.lock();
        if let Some(e) = &f.refuse {
            return Err(e.clone());
        }
        if f.locked {
            return Err(crate::lock::locked(Kind::LockHelper));
        }
        out.size(r.w, r.h);
        if (r.w, r.h) == (f.screen.w, f.screen.h) {
            out.pix.copy_from_slice(&f.screen.pix);
        } else {
            out.pix.fill(0);
        }
        Ok(())
    }
    fn video(&self, _: i32, _: i32, _: u32) -> Res<Box<dyn crate::stream::Video>> {
        let f = self.0.lock();
        if let Some(l) = &f.film {
            return Ok(ios::film(l.clone()));
        }
        if f.video { Ok(stream::echo()) } else { Err(err("không có bộ nén")) }
    }
    fn changed(&self) -> Option<Arc<Signal>> {
        self.0.lock().changed.clone()
    }
    fn cursor(&self) -> (i32, i32) {
        (5, 5)
    }
    fn caret(&self) -> Option<Rect> {
        self.0.lock().caret
    }
    fn focus(&self) -> &'static str {
        FOCUS_TEXT
    }
    fn scroll_at(&self, x: i32, y: i32) -> &'static str {
        let mut f = self.0.lock();
        f.asked = (x, y);
        f.scroll
    }
    fn apps(&self) -> Vec<AppWindow> {
        self.0.lock().apps.clone()
    }
    fn app_area(&self, _: u64) -> Option<(Rect, Option<AppWindow>)> {
        let f = self.0.lock();
        (f.area.w > 0).then(|| (f.area, f.front.clone()))
    }
    fn app_place(&self, id: u64) -> Res<AppPlace> {
        Ok(AppPlace { id, frame: rect(1, 2, 3, 4), ..AppPlace::default() })
    }
    fn fit_app(&self, id: u64, w: f64, h: f64, wide: f64) -> Res<Rect> {
        self.add(format!("fit{id}:{w}x{h}*{wide}"))?;
        self.0.lock().fit_err.clone().map_or(Ok(rect(5, 6, 7, 8)), Err)
    }
    fn restore_app(&self, p: &AppPlace) -> Res<()> {
        self.add(format!("restore{}", p.id))
    }
    fn app_zoom(&self, _: u64) -> Res<(&'static str, Rect)> {
        Ok((self.0.lock().zoom, rect(100, 100, 100, 100)))
    }
    fn move_to(&self, x: i32, y: i32) -> Res<()> {
        self.add(format!("m{x},{y}"))
    }
    fn button(&self, b: i32, down: bool) -> Res<()> {
        self.add(format!("b{b}{down}"))
    }
    fn wheel(&self, dx: i32, dy: i32) -> Res<()> {
        self.add(format!("w{dx},{dy}"))
    }
    fn key(&self, vk: u16, down: bool) -> Res<()> {
        self.add(format!("k{vk:x}{down}"))
    }
    fn type_text(&self, text: &str) -> Res<()> {
        self.add(format!("type:{text}"))
    }
    fn copy_text(&self, text: &str) -> Res<()> {
        self.add(format!("copy:{text:?}"))
    }
    fn copy_image(&self, f: &Frame) -> Res<()> {
        self.0.lock().image = Some(f.clone());
        self.add(format!("image{}x{}", f.w, f.h))
    }
    fn copy_files(&self, paths: &[PathBuf]) -> Res<()> {
        let mut f = self.0.lock();
        f.clip = Clip { files: paths.to_vec(), ..Clip::default() };
        f.clip_seq += 1;
        Ok(())
    }
    fn clear_clip(&self) -> Res<()> {
        let mut f = self.0.lock();
        f.clip = Clip::default();
        f.clip_seq += 1;
        Ok(())
    }
    fn wake(&self, force: bool) {
        self.0.lock().woken |= force;
    }
    fn clip_seq(&self) -> u32 {
        self.0.lock().clip_seq
    }
    fn read_clip(&self) -> Res<Clip> {
        Ok(self.0.lock().clip.clone())
    }
}

pub const HOST: &str = "pc.tail1.ts.net";

/// Một máy chủ HRemote thật trên cổng tạm.
pub struct Rig {
    pub s: Arc<Server>,
    pub pc: Pc,
    pub at: SocketAddr,
    pub dir: Dir,
    srv: Service,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.srv.stop();
    }
}

pub fn listen() -> (TcpListener, SocketAddr) {
    let ln = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = ln.local_addr().unwrap();
    (ln, at)
}

pub fn start_with(pc: Pc, set: impl FnOnce(&mut Server)) -> Rig {
    let dir = Dir::new();
    let mut s = Server::new(Arc::new(pc.clone()), &dir.join("p"), &dir.join("d"), 8787).unwrap();
    s.tail.run = Box::new(|_, _| (String::new(), Err(err("x"))));
    s.unlocker.again = ms(1);
    set(&mut s);
    let s = Arc::new(s);
    let me = s.clone();
    let (ln, at) = listen();
    let srv = Service::start(ln, Arc::new(move |r, w| me.handle(r, w)), |_| ());
    Rig { s, pc, at, dir, srv }
}

pub fn start() -> Rig {
    start_with(Pc::new(300, 200), |_| ())
}

pub type Head = Vec<(String, String)>;

pub fn local() -> Head {
    head(&[("Host", "localhost:8787"), ("Origin", "http://localhost:8787")])
}

pub fn head(l: &[(&str, &str)]) -> Head {
    l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

pub fn remote() -> Head {
    head(&[
        ("Host", HOST),
        ("Tailscale-User-Login", "a@example.com"),
        ("X-Forwarded-Proto", "https"),
        ("Origin", &format!("https://{HOST}")),
    ])
}

pub fn with_key(k: &str) -> Head {
    with(remote(), "Cookie", &format!("{COOKIE}={k}"))
}

/// Đổi một mục; để trống là bỏ mục đó.
pub fn with(mut h: Head, name: &str, v: &str) -> Head {
    h.retain(|x| x.0 != name);
    if !v.is_empty() {
        h.push((name.into(), v.into()));
    }
    h
}

pub struct Got {
    pub code: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Got {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub fn call_at(at: SocketAddr, method: &str, path: &str, body: &[u8], h: &Head) -> Got {
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(secs(20))).unwrap();
    let mut out = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    for (k, v) in h {
        out += &format!("{k}: {v}\r\n");
    }
    if method != "GET" {
        out += &format!("Content-Length: {}\r\n", body.len());
    }
    out += "\r\n";
    s.write_all(out.as_bytes()).unwrap();
    let _ = s.write_all(body); // máy chủ có thể từ chối trước khi nhận hết
    let mut r = std::io::BufReader::new(s);
    let raw = crate::http::read_head(&mut r).unwrap().expect("không có câu trả lời");
    let mut list = [httparse::EMPTY_HEADER; 64];
    let mut p = httparse::Response::new(&mut list);
    p.parse(&raw).unwrap();
    let headers = crate::http::headers_of(p.headers);
    let mut f = headers.framing().unwrap().unwrap_or(crate::http::Framing::Len(0));
    let mut body = vec![];
    let mut b = vec![0u8; 64 << 10];
    while !f.done() {
        match f.read(&mut r, &mut b).unwrap() {
            0 => break,
            n => body.extend_from_slice(&b[..n]),
        }
    }
    Got { code: p.code.unwrap(), headers, body }
}

impl Rig {
    pub fn call(&self, method: &str, path: &str, body: impl AsRef<[u8]>, h: &Head) -> Got {
        call_at(self.at, method, path, body.as_ref(), h)
    }
    /// Ghép một thiết bị và trả về khóa của nó.
    pub fn pair(&self, name: &str) -> String {
        self.s.devices.pair(&self.code(), name).unwrap()
    }
    pub fn code(&self) -> String {
        self.s.devices.snapshot().0
    }
    /// Link từ máy có địa chỉ from, tài khoản login, qua một lớp giả làm Tailscale.
    pub fn connect(&self, from: &str, login: &str) -> Arc<Link> {
        self.connect_far(from, login, 0)
    }
    /// Như connect, nhưng mỗi vòng đi về mất thêm far ms.
    pub fn connect_far(&self, from: &str, login: &str, far: u64) -> Arc<Link> {
        let (ln, at) = listen();
        let (me, from, login) = (self.s.clone(), from.to_string(), login.to_string());
        std::mem::forget(Service::start(
            ln,
            Arc::new(move |r, w| {
                r.headers.set("Host", HOST);
                r.headers.set("Origin", format!("https://{HOST}"));
                r.headers.set("Tailscale-User-Login", login.clone());
                r.headers.set("X-Forwarded-For", from.clone());
                r.headers.set("X-Forwarded-Proto", "https");
                sleep(far / 2);
                if me.core_key.is_some() { me.at_door(r, w) } else { me.handle(r, w) }
                sleep(far / 2);
            }),
            |_| (),
        ));
        let m = Machine { host: HOST.into(), name: "pc".into(), ip: "127.0.0.1".into(), ..Machine::default() };
        let keys = self.dir.join(random_hex(3));
        std::fs::create_dir_all(&keys).unwrap();
        let mut c = Link::new(&m, Keyring::load(&keys));
        c.base = format!("http://{at}");
        Arc::new(c)
    }
}

pub fn sleep(n: u64) {
    std::thread::sleep(ms(n));
}

/// Chờ rộng tay: Wine có lúc mất hơn hai giây mới hủy xong một cửa sổ.
pub fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + secs(10);
    while !ok() {
        assert!(Instant::now() < end, "chờ mãi không thấy: {what}");
        sleep(1);
    }
}

pub fn ago(n: u64) -> Instant {
    Instant::now().checked_sub(secs(n)).expect("máy vừa bật chưa đủ lâu")
}

/// Gói multipart: (tên mục, tên tệp, loại, nội dung).
pub fn multipart(parts: &[(&str, &str, &str, &[u8])]) -> (String, Vec<u8>) {
    let mark = "xXmarkXx";
    let mut b = vec![];
    for (name, file, kind, data) in parts {
        write!(b, "--{mark}\r\nContent-Disposition: form-data; name=\"{name}\"").unwrap();
        if !file.is_empty() {
            write!(b, "; filename=\"{file}\"").unwrap();
        }
        if !kind.is_empty() {
            write!(b, "\r\nContent-Type: {kind}").unwrap();
        }
        b.extend_from_slice(b"\r\n\r\n");
        b.extend_from_slice(data);
        b.extend_from_slice(b"\r\n");
    }
    write!(b, "--{mark}--\r\n").unwrap();
    (format!("multipart/form-data; boundary={mark}"), b)
}

/// Máy chủ HTTP giả cho các dịch vụ bên ngoài.
pub fn web(f: impl Fn(&mut crate::http::Req, &mut crate::http::Resp) + Send + Sync + 'static) -> (String, Service) {
    let (ln, at) = listen();
    (format!("http://{at}"), Service::start(ln, Arc::new(f), |_| ()))
}

pub fn devices(path: &Path) -> Devices {
    Devices::load(path).unwrap()
}

pub fn read_file(p: &Path) -> Vec<u8> {
    let mut b = vec![];
    std::fs::File::open(p).unwrap().read_to_end(&mut b).unwrap();
    b
}
