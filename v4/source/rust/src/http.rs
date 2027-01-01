//! Máy chủ HTTP/1.1 nhỏ: mỗi kết nối một luồng, chỉ dùng sau `tailscale serve` và
//! trên 127.0.0.1. Kèm các đồ dùng HTTP mà phần máy khách cũng cần.

use crate::base::*;
use crate::sock::Sock;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_HEAD: usize = 256 << 10;

/* ---- tiêu đề ---- */

#[derive(Clone, Default, Debug)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    pub fn get(&self, name: &str) -> &str {
        self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map_or("", |(_, v)| v)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn set(&mut self, name: &str, v: impl Into<String>) {
        self.0.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        self.0.push((name.into(), v.into()));
    }
    fn says(&self, name: &str, word: &str) -> bool {
        self.all(name).any(|v| v.split(',').any(|x| x.trim().eq_ignore_ascii_case(word)))
    }
    pub fn closes(&self) -> bool {
        self.says("Connection", "close")
    }
    /// Độ dài thân, None là không ghi. Hai giá trị khác nhau là yêu cầu xấu.
    fn length(&self) -> io::Result<Option<u64>> {
        let mut n = None;
        for v in self.all("Content-Length") {
            if v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let x: u64 = v.parse().map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
            if n.is_some_and(|o| o != x) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            n = Some(x);
        }
        Ok(n)
    }
    /// Thân của gói tin này dài tới đâu; None là không có gì nói rõ.
    pub fn framing(&self) -> io::Result<Option<Framing>> {
        let coded = self.all("Transfer-Encoding").collect::<Vec<_>>().join(",");
        if !coded.is_empty() {
            if !coded.trim().eq_ignore_ascii_case("chunked") || self.all("Content-Length").next().is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(Some(Framing::Chunked { left: 0, first: true, done: false }));
        }
        Ok(self.length()?.map(Framing::Len))
    }
}

/// Đọc phần đầu của gói tin, tới hết dòng trống. Ok(None) là bên kia đóng khi chưa gửi gì.
pub fn read_head(r: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut head = Vec::new();
    loop {
        let from = head.len();
        let n = r.by_ref().take((MAX_HEAD - from) as u64 + 1).read_until(b'\n', &mut head)?;
        if n == 0 {
            return if head.is_empty() { Ok(None) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
        }
        if head.len() > MAX_HEAD || !head.ends_with(b"\n") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let line = &head[from..];
        if line == b"\r\n" || line == b"\n" {
            if from == 0 {
                head.clear(); // vài bên gửi thừa một dòng trống trước yêu cầu
                continue;
            }
            return Ok(Some(head));
        }
    }
}

pub fn headers_of(list: &[httparse::Header]) -> Headers {
    Headers(list.iter().map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).trim().to_string())).collect())
}

pub enum Framing {
    Len(u64),
    Chunked { left: u64, first: bool, done: bool },
    Eof,
}

impl Framing {
    pub fn done(&self) -> bool {
        matches!(self, Framing::Len(0) | Framing::Chunked { done: true, .. })
    }

    /// Đọc một đoạn của thân; 0 là hết. Bên kia đóng giữa chừng là lỗi.
    pub fn read(&mut self, r: &mut impl BufRead, b: &mut [u8]) -> io::Result<usize> {
        if b.is_empty() || self.done() {
            return Ok(0);
        }
        let cut = || io::Error::from(io::ErrorKind::UnexpectedEof);
        match self {
            Framing::Eof => r.read(b),
            Framing::Len(left) => {
                let most = b.len().min(usize::try_from(*left).unwrap_or(usize::MAX));
                let n = r.read(&mut b[..most])?;
                if n == 0 {
                    return Err(cut());
                }
                *left -= n as u64;
                Ok(n)
            }
            Framing::Chunked { left, first, done } => {
                let line = |r: &mut dyn BufRead| -> io::Result<Vec<u8>> {
                    let mut l = Vec::new();
                    r.take(4096).read_until(b'\n', &mut l)?;
                    if !l.ends_with(b"\n") {
                        return Err(cut());
                    }
                    while matches!(l.last(), Some(b'\n' | b'\r')) {
                        l.pop();
                    }
                    Ok(l)
                };
                if *left == 0 {
                    if !std::mem::take(first) && !line(r)?.is_empty() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    let l = line(r)?;
                    let size = l.split(|&c| c == b';').next().unwrap_or(&[]).trim_ascii();
                    let size = std::str::from_utf8(size).ok().filter(|s| !s.is_empty() && s.len() <= 15 && s.bytes().all(|c| c.is_ascii_hexdigit()));
                    *left = size.and_then(|s| u64::from_str_radix(s, 16).ok()).ok_or(io::Error::from(io::ErrorKind::InvalidData))?;
                    if *left == 0 {
                        while !line(r)?.is_empty() {} // phần đuôi, không dùng
                        *done = true;
                        return Ok(0);
                    }
                }
                let most = b.len().min(*left as usize);
                let n = r.read(&mut b[..most])?;
                if n == 0 {
                    return Err(cut());
                }
                *left -= n as u64;
                Ok(n)
            }
        }
    }
}

/* ---- yêu cầu ---- */

pub struct Req {
    pub method: String,
    pub path: String, // đã giải mã
    pub query: Vec<(String, String)>,
    pub headers: Headers,
    pub ctx: Ctx, // hủy khi thiết bị ngắt kết nối
    body: Framing,
    conn: BufReader<Sock>,
    expects: bool, // bên kia chờ "100 Continue" rồi mới gửi thân
}

impl Req {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name)
    }
    pub fn host(&self) -> &str {
        self.headers.get("Host")
    }
    pub fn q(&self, name: &str) -> &str {
        self.query.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v)
    }
    pub fn cookie(&self, name: &str) -> &str {
        cookie_in(self.headers.all("Cookie"), name)
    }
    /// Độ dài thân nếu bên gửi có ghi.
    pub fn length(&self) -> Option<u64> {
        match self.body {
            Framing::Len(n) => Some(n),
            _ => None,
        }
    }
    /// Đọc trọn thân, dài quá max là lỗi TooBig.
    pub fn read_all(&mut self, max: usize) -> Res<Vec<u8>> {
        let mut b = Vec::with_capacity(self.length().unwrap_or(0).min(max as u64) as usize);
        Limited::new(self, max as u64).read_to_end(&mut b)?;
        Ok(b)
    }
    /// Đọc JSON. Như Go: mục null coi như không có.
    pub fn json<T: serde::de::DeserializeOwned>(&mut self, w: &mut Resp) -> Option<T> {
        self.json_from(w, b'{')
    }
    pub fn json_list<T: serde::de::DeserializeOwned>(&mut self, w: &mut Resp) -> Option<Vec<T>> {
        self.json_from(w, b'[')
    }
    /// serde nhận cả danh sách thay cho đối tượng, nên phải xem ký tự mở đầu.
    fn json_from<T: serde::de::DeserializeOwned>(&mut self, w: &mut Resp, open: u8) -> Option<T> {
        let v = self.read_all(256 << 10).ok().filter(|b| b.trim_ascii_start().first() == Some(&open)).and_then(|b| read_json(&b).ok());
        if v.is_none() {
            w.error(400, "Dữ liệu không hợp lệ hoặc quá dài");
        }
        v
    }
}

impl Read for Req {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if std::mem::take(&mut self.expects) && !self.body.done() {
            self.conn.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        self.body.read(&mut self.conn, b)
    }
}

/// Bộ đọc báo lỗi TooBig khi vượt giới hạn, thay vì lặng lẽ cắt.
pub struct Limited<R> {
    r: R,
    left: u64,
}

impl<R: Read> Limited<R> {
    pub fn new(r: R, max: u64) -> Self {
        Limited { r, left: max }
    }
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        // Xin thêm một byte để biết có vượt hay chỉ vừa đủ.
        let most = b.len().min(usize::try_from(self.left + 1).unwrap_or(usize::MAX));
        let n = self.r.read(&mut b[..most])?;
        if n as u64 > self.left {
            return Err(Error::of(Kind::TooBig, "dữ liệu quá dài").into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

fn no_nulls(v: &mut serde_json::Value) {
    use serde_json::Value::*;
    match v {
        Object(m) => {
            m.retain(|_, x| !x.is_null());
            m.values_mut().for_each(no_nulls);
        }
        Array(a) => a.iter_mut().for_each(no_nulls),
        _ => {}
    }
}

/// Đọc JSON khoan dung như Go: mục null là bỏ trống.
pub fn read_json<T: serde::de::DeserializeOwned>(b: &[u8]) -> Res<T> {
    let mut v: serde_json::Value = serde_json::from_slice(b)?;
    no_nulls(&mut v);
    Ok(serde_json::from_value(v)?)
}

pub fn cookie_in<'a>(list: impl Iterator<Item = &'a str>, name: &str) -> &'a str {
    for line in list {
        for part in line.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k == name {
                    return v.trim_matches('"');
                }
            }
        }
    }
    ""
}

/// Giải mã %XX; plus đổi dấu cộng thành dấu cách như trong chuỗi truy vấn.
pub fn unescape(s: &str, plus: bool) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = b.get(i + 1..i + 3).filter(|h| h.iter().all(|c| c.is_ascii_hexdigit()))?;
                out.push(u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()?);
                i += 3;
                continue;
            }
            b'+' if plus => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Mã hóa để đặt chữ tiếng Việt vào tiêu đề hay đường dẫn.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || b"-_.~$&+=:@".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

pub fn parse_query(s: &str) -> Vec<(String, String)> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            Some((unescape(k, true)?, unescape(v, true)?))
        })
        .collect()
}

/* ---- trả lời ---- */

const HOLD: usize = 64 << 10; // thân ngắn hơn thì gửi kèm độ dài, dài hơn thì gửi từng khúc

pub struct Resp {
    out: TcpStream,
    ctx: Ctx,
    pub headers: Headers,
    status: u16,
    buf: Vec<u8>,
    begun: bool,
    head_only: bool,
    old: bool, // HTTP/1.0: không gửi từng khúc được
    keep: bool,
    broken: bool,
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        204 => "No Content",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Request Entity Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Status",
    }
}

impl Resp {
    pub fn set(&mut self, name: &str, v: impl Into<String>) {
        self.headers.set(name, v);
    }
    pub fn status(&mut self, code: u16) {
        if !self.begun {
            self.status = code;
        }
    }
    pub fn no_content(&mut self) {
        self.status(204);
    }
    pub fn error(&mut self, code: u16, text: &str) {
        if self.begun {
            return;
        }
        self.buf.clear();
        self.set("Content-Type", "text/plain; charset=utf-8");
        self.set("X-Content-Type-Options", "nosniff");
        self.status(code);
        self.buf.extend_from_slice(text.as_bytes());
        self.buf.push(b'\n');
    }
    /// Lỗi của máy đích: ghi nhật ký và báo cho người dùng.
    pub fn fail(&mut self, what: &str, e: &Error) {
        log!("{what}: {e}");
        self.error(500, &format!("Không làm được: {e}"));
    }
    pub fn conflict(&mut self, e: &Error) {
        self.error(409, &e.text);
    }
    pub fn json(&mut self, v: &impl serde::Serialize) {
        self.set("Content-Type", "application/json; charset=utf-8");
        match serde_json::to_vec(v) {
            Ok(b) => {
                let _ = self.write_all(&b);
            }
            Err(e) => self.fail("tạo JSON", &e.into()),
        }
    }
    pub fn text(&mut self, s: &str) {
        self.set("Content-Type", "text/plain; charset=utf-8");
        let _ = self.write_all(s.as_bytes());
    }
    pub fn bytes(&mut self, kind: &str, b: &[u8]) {
        self.set("Content-Type", kind);
        let _ = self.write_all(b);
    }
    pub fn redirect(&mut self, to: &str) {
        self.set("Location", to);
        self.status(302);
    }
    /// Cắt kết nối, để bên nhận biết là chưa đủ.
    pub fn abort(&mut self) {
        self.broken = true;
        let _ = self.out.shutdown(std::net::Shutdown::Both);
    }

    fn send(&mut self, b: &[u8]) -> io::Result<()> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut k = Sock { s: self.out.try_clone()?, ctx: self.ctx.clone(), until: None };
        k.write_all(b).inspect_err(|_| self.broken = true)
    }

    fn begin(&mut self, whole: bool) -> io::Result<()> {
        if self.begun {
            return Ok(());
        }
        self.begun = true;
        let bare = self.status == 204 || self.status == 304;
        let mut h = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        for (k, v) in &self.headers.0 {
            if v.bytes().all(|c| c >= 32 || c == 9) {
                h.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        h.push_str(&format!("Date: {}\r\n", chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S GMT")));
        if whole && !bare {
            h.push_str(&format!("Content-Length: {}\r\n", self.buf.len()));
        } else if !bare && !self.old {
            h.push_str("Transfer-Encoding: chunked\r\n");
        } else if !bare {
            self.keep = false;
        }
        if !self.keep {
            h.push_str("Connection: close\r\n");
        }
        h.push_str("\r\n");
        let mut b = h.into_bytes();
        if whole && !bare && !self.head_only {
            b.append(&mut self.buf);
        }
        self.send(&b)
    }

    fn chunk(&mut self) -> io::Result<()> {
        self.begin(false)?;
        let b = std::mem::take(&mut self.buf);
        if b.is_empty() || self.head_only {
            return Ok(());
        }
        if self.old {
            return self.send(&b);
        }
        let mut c = format!("{:x}\r\n", b.len()).into_bytes();
        c.extend_from_slice(&b);
        c.extend_from_slice(b"\r\n");
        self.send(&c)
    }

    /// Gửi ngay phần đã ghi, không chờ đủ khúc; dùng cho kết nối giữ mở.
    pub fn push(&mut self) -> io::Result<()> {
        self.chunk()
    }

    fn finish(&mut self) -> io::Result<()> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if !self.begun {
            return self.begin(true);
        }
        self.chunk()?;
        if !self.old && !self.head_only {
            self.send(b"0\r\n\r\n")?;
        }
        Ok(())
    }
}

impl Write for Resp {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.buf.extend_from_slice(b);
        // Thân đã có sẵn trong một lần ghi thì vẫn gửi kèm độ dài khi finish.
        if self.buf.len() > HOLD && (self.begun || self.buf.len() != b.len()) {
            self.chunk()?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/* ---- vòng phục vụ ---- */

pub type Handler = Arc<dyn Fn(&mut Req, &mut Resp) + Send + Sync>;

pub struct Service {
    off: Arc<AtomicBool>,
}

impl Service {
    /// Phục vụ cho tới khi stop. broken được gọi nếu không nhận được kết nối nữa.
    pub fn start(ln: TcpListener, h: Handler, broken: impl FnOnce(Error) + Send + 'static) -> Service {
        let off = Arc::new(AtomicBool::new(false));
        let stop = off.clone();
        let _ = ln.set_nonblocking(true);
        go("http", move || {
            let mut bad = 0;
            loop {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                match ln.accept() {
                    Ok((s, _)) => {
                        bad = 0;
                        let (h, stop) = (h.clone(), stop.clone());
                        go("kết nối", move || serve(s, h, stop));
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        let _ = listener_ready(&ln, 200);
                    }
                    Err(e) => {
                        // Kết nối vừa mở đã đứt là chuyện thường; hỏng mãi mới là lỗi.
                        bad += 1;
                        if bad > 50 {
                            broken(e.into());
                            return;
                        }
                        std::thread::sleep(ms(20));
                    }
                }
            }
        });
        Service { off }
    }
    pub fn stop(&self) {
        self.off.store(true, Ordering::SeqCst);
    }
}

#[cfg(windows)]
fn listener_ready(l: &TcpListener, wait: i32) -> bool {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::*;
    let mut p = WSAPOLLFD { fd: l.as_raw_socket() as _, events: POLLRDNORM as _, revents: 0 };
    let n = unsafe { WSAPoll(&mut p, 1, wait) };
    if n < 0 {
        std::thread::sleep(ms(5));
    }
    n > 0
}

#[cfg(unix)]
fn listener_ready(l: &TcpListener, wait: i32) -> bool {
    use std::os::fd::AsRawFd;
    let mut p = libc::pollfd { fd: l.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut p, 1, wait) > 0 }
}

fn serve(s: TcpStream, h: Handler, stop: Arc<AtomicBool>) {
    let Ok(sock) = Sock::new(s) else { return };
    let mut conn = BufReader::with_capacity(64 << 10, sock);
    loop {
        // Chờ yêu cầu kế tiếp; kết nối nghỉ thì chỉ kiểm tra xem chương trình còn chạy.
        while conn.buffer().is_empty() {
            conn.get_mut().until = Some(Instant::now() + secs(1));
            match conn.fill_buf() {
                Ok([]) => return,
                Ok(_) => break,
                Err(e) if e.kind() == io::ErrorKind::TimedOut && !stop.load(Ordering::SeqCst) => {}
                Err(_) => return,
            }
        }
        conn.get_mut().until = Some(Instant::now() + secs(10));
        let head = match read_head(&mut conn) {
            Ok(Some(h)) => h,
            _ => return,
        };
        conn.get_mut().until = None;
        let mut list = [httparse::EMPTY_HEADER; 128];
        let mut p = httparse::Request::new(&mut list);
        let good = matches!(p.parse(&head), Ok(httparse::Status::Complete(_)));
        let headers = headers_of(p.headers);
        let framing = headers.framing();
        let target = p.path.unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let path = unescape(path, false).filter(|p| p.starts_with('/') && !p.contains('\0'));
        let Ok(out) = conn.get_ref().s.try_clone() else { return };
        let Ok(peer) = conn.get_ref().s.try_clone() else { return };
        let ctx = Ctx::new().with_peer(peer);
        let old = p.version == Some(0);
        let mut w = Resp {
            out,
            ctx: Ctx::new(),
            headers: Headers::default(),
            status: 200,
            buf: vec![],
            begun: false,
            head_only: p.method == Some("HEAD"),
            old,
            keep: !old && !headers.closes(),
            broken: false,
        };
        let (Some(path), Ok(framing), true) = (path, framing, good) else {
            w.keep = false;
            w.error(400, "Yêu cầu không hợp lệ");
            let _ = w.finish();
            return;
        };
        let mut r = Req {
            method: p.method.unwrap_or("").to_string(),
            path,
            query: parse_query(query),
            expects: headers.get("Expect").eq_ignore_ascii_case("100-continue"),
            headers,
            ctx,
            body: framing.unwrap_or(Framing::Len(0)),
            conn,
        };
        crate::journal::SHIELDED.with(|x| x.set(true));
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h(&mut r, &mut w)));
        crate::journal::SHIELDED.with(|x| x.set(false));
        if done.is_err() {
            w.abort();
            return;
        }
        // Thân chưa đọc hết mà ngắn thì đọc nốt để dùng tiếp kết nối, dài thì đóng.
        let short = match r.body {
            Framing::Len(n) => n <= 256 << 10,
            _ => false,
        };
        if !r.body.done() && (!short || r.expects) {
            w.keep = false;
        }
        if w.finish().is_err() {
            return;
        }
        if !w.keep || stop.load(Ordering::SeqCst) {
            linger(&mut r);
            return;
        }
        if !r.body.done() {
            r.conn.get_mut().until = Some(Instant::now() + secs(10));
            if io::copy(&mut r, &mut io::sink()).is_err() {
                return;
            }
        }
        conn = r.conn;
    }
}

/// Đóng chiều gửi rồi đọc bỏ một lúc: đóng ngay khi bên kia còn đang gửi thì nó có
/// thể không đọc được câu trả lời.
fn linger(r: &mut Req) {
    let s = r.conn.get_mut();
    let _ = s.s.shutdown(std::net::Shutdown::Write);
    s.until = Some(Instant::now() + Duration::from_millis(500));
    let mut b = [0u8; 16 << 10];
    while matches!(s.read(&mut b), Ok(n) if n > 0) {}
}

/* ---- multipart ---- */

/// Đọc lần lượt các phần của multipart/form-data mà không giữ cả gói trong bộ nhớ.
pub struct Multipart<R> {
    r: R,
    mark: Vec<u8>, // "\r\n--ranh giới"
    buf: Vec<u8>,
    at: usize,
    eof: bool,
    state: Mp,
}

#[derive(PartialEq, Clone, Copy)]
enum Mp {
    Start,
    Body,
    Between, // đã gặp ranh giới, chưa đọc đầu phần kế
    End,
}

pub struct Part {
    pub name: String,
    pub file: String,
    pub kind: String,
}

/// Lấy một tham số trong tiêu đề, ví dụ boundary hay filename.
pub fn param(v: &str, name: &str) -> Option<String> {
    let mut rest = v.split_once(';')?.1;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ';']);
        let (k, after) = rest.split_once('=')?;
        let k = k.trim();
        let after = after.trim_start();
        let (val, next) = if let Some(q) = after.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = q.char_indices();
            let mut end = q.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        end = i + 1;
                        break;
                    }
                    // Trình duyệt cũ gửi đường dẫn Windows không thoát dấu \.
                    '\\' => match q[i + 1..].chars().next() {
                        Some(n @ ('"' | '\\')) => {
                            out.push(n);
                            chars.next();
                        }
                        _ => out.push('\\'),
                    },
                    c => out.push(c),
                }
            }
            (out, &q[end.min(q.len())..])
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim().to_string(), &after[end..])
        };
        if k.eq_ignore_ascii_case(name) {
            return Some(val);
        }
        rest = next;
    }
}

impl<R: Read> Multipart<R> {
    pub fn new(kind: &str, r: R) -> Option<Self> {
        if !kind.split(';').next()?.trim().eq_ignore_ascii_case("multipart/form-data") {
            return None;
        }
        let b = param(kind, "boundary").filter(|b| !b.is_empty() && b.len() <= 200)?;
        // Đặt sẵn "\r\n" để ranh giới đầu tiên cũng khớp cùng một mẫu.
        Some(Multipart { r, mark: format!("\r\n--{b}").into_bytes(), buf: b"\r\n".to_vec(), at: 0, eof: false, state: Mp::Start })
    }

    fn fill(&mut self) -> io::Result<()> {
        if self.at > 0 {
            self.buf.drain(..self.at);
            self.at = 0;
        }
        let from = self.buf.len();
        self.buf.resize(from + (64 << 10), 0);
        let n = self.r.read(&mut self.buf[from..]);
        self.buf.truncate(from + *n.as_ref().unwrap_or(&0));
        if n? == 0 {
            self.eof = true;
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    fn line(&mut self) -> io::Result<String> {
        loop {
            if let Some(i) = memchr::memchr(b'\n', &self.buf[self.at..]) {
                let l = String::from_utf8_lossy(&self.buf[self.at..self.at + i]).trim_end_matches('\r').to_string();
                self.at += i + 1;
                return Ok(l);
            }
            if self.buf.len() - self.at > 64 << 10 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.fill()?;
        }
    }

    /// Sang phần kế tiếp, bỏ phần chưa đọc của phần hiện tại. None là hết.
    pub fn next_part(&mut self) -> io::Result<Option<Part>> {
        if self.state == Mp::Start {
            self.state = Mp::Body;
        }
        if self.state == Mp::Body {
            io::copy(self, &mut io::sink())?;
        }
        if self.state == Mp::End {
            return Ok(None);
        }
        while self.buf.len() - self.at < 2 {
            self.fill()?;
        }
        if self.buf[self.at..].starts_with(b"--") {
            self.state = Mp::End;
            return Ok(None);
        }
        if !self.line()?.trim().is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut p = Part { name: String::new(), file: String::new(), kind: String::new() };
        for n in 0.. {
            let l = self.line()?;
            if l.is_empty() {
                break;
            }
            if n > 50 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let Some((k, v)) = l.split_once(':') else { continue };
            if k.trim().eq_ignore_ascii_case("Content-Disposition") {
                p.name = param(v, "name").unwrap_or_default();
                let f = param(v, "filename").unwrap_or_default();
                p.file = f.rsplit(['/', '\\']).next().unwrap_or("").to_string();
            } else if k.trim().eq_ignore_ascii_case("Content-Type") {
                p.kind = v.trim().to_string();
            }
        }
        self.state = Mp::Body;
        // Phần rỗng có ranh giới dính ngay sau dòng trống, thiếu "\r\n" phía trước.
        while !self.eof && self.buf.len() - self.at < self.mark.len() {
            if self.fill().is_err() {
                break;
            }
        }
        if self.buf[self.at..].starts_with(&self.mark[2..]) {
            self.at += self.mark.len() - 2;
            self.state = Mp::Between;
        }
        Ok(Some(p))
    }
}

/// Đọc thân của phần hiện tại; 0 là hết phần đó.
impl<R: Read> Read for Multipart<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if self.state != Mp::Body || b.is_empty() {
            return Ok(0);
        }
        loop {
            let have = &self.buf[self.at..];
            let safe = match memchr::memmem::find(have, &self.mark) {
                Some(0) => {
                    self.at += self.mark.len();
                    self.state = Mp::Between;
                    return Ok(0);
                }
                Some(i) => i,
                None => have.len().saturating_sub(self.mark.len() - 1),
            };
            if safe > 0 {
                let n = safe.min(b.len());
                b[..n].copy_from_slice(&have[..n]);
                self.at += n;
                return Ok(n);
            }
            self.fill()?;
        }
    }
}
