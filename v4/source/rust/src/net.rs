//! Máy khách HTTP/1.1, có HTTPS qua rustls và kho chứng chỉ của Windows.

use crate::base::*;
use crate::http::{headers_of, parse_query, read_head, Framing, Headers};
use crate::sock::Sock;
use parking_lot::Mutex;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

enum Wire {
    Plain(Sock),
    Tls(Box<StreamOwned<ClientConnection, Sock>>),
}

impl Wire {
    fn sock(&mut self) -> &mut Sock {
        match self {
            Wire::Plain(s) => s,
            Wire::Tls(t) => &mut t.sock,
        }
    }
}

impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Wire::Plain(s) => s.read(b),
            Wire::Tls(t) => match t.read(b) {
                // Nhiều máy chủ đóng thẳng mà không chào; độ dài thân đã được kiểm riêng.
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
                r => r,
            },
        }
    }
}

impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Wire::Plain(s) => s.write(b),
            Wire::Tls(t) => t.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Wire::Plain(_) => Ok(()),
            Wire::Tls(t) => t.flush(),
        }
    }
}

type Conn = BufReader<Wire>;

struct Idle {
    key: String,
    since: Instant,
    conn: Conn,
}

pub struct Client {
    ip: Option<IpAddr>, // gọi thẳng địa chỉ này, không hỏi DNS; chứng chỉ vẫn kiểm theo tên
    pub limit: Option<Duration>,
    pub handshake: Duration,
    pub follow: bool,
    idle: Arc<Mutex<Vec<Idle>>>,
}

pub enum Body<'a> {
    None,
    Bytes(&'a [u8]),
    Stream(&'a mut dyn Read),
}

pub struct Reply {
    pub status: u16,
    pub headers: Headers,
    body: Framing,
    conn: Option<Conn>,
    key: String,
    keep: bool,
    idle: Arc<Mutex<Vec<Idle>>>,
}

struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(u: &str) -> Res<Url> {
    let bad = || err(format!("địa chỉ không hợp lệ: {u}"));
    let (scheme, rest) = u.split_once("://").ok_or_else(bad)?;
    let tls = match scheme {
        "https" => true,
        "http" => false,
        _ => return Err(bad()),
    };
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (auth, path) = rest.split_at(cut);
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) if !p.ends_with(']') => (h, p.parse().map_err(|_| bad())?),
        _ => (auth, if tls { 443 } else { 80 }),
    };
    if host.is_empty() || path.bytes().any(|c| c <= 32 || c == 127) {
        return Err(bad());
    }
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Ok(Url { tls, host: host.trim_matches(['[', ']']).into(), port, path })
}

fn tls_config() -> Res<Arc<ClientConfig>> {
    static C: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    C.get_or_init(|| {
        #[allow(deprecated)] // ring dịch được bằng mingw; thuật toán mới chưa cần ở đây
        let p = Arc::new(rustls::crypto::ring::default_provider());
        let trust = crate::sys::cert_verifier(&p).map_err(|e| e.to_string())?;
        let c = ClientConfig::builder_with_provider(p).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
        // "dangerous" chỉ vì đặt bộ xét riêng: bộ này là của hệ điều hành.
        Ok(Arc::new(c.dangerous().with_custom_certificate_verifier(trust).with_no_client_auth()))
    })
    .clone()
    .map_err(|e| Error::of(Kind::Tls, e))
}

#[cfg(test)]
pub static TEST_TLS: Mutex<Option<Arc<ClientConfig>>> = Mutex::new(None);

fn tls_fault(e: &rustls::Error) -> Error {
    let kind = if matches!(e, rustls::Error::InvalidCertificate(_)) { Kind::Cert } else { Kind::Tls };
    Error::of(kind, format!("TLS: {e}"))
}

/// Lỗi rustls nằm bên trong io::Error khi đọc ghi.
fn unwrap_tls(e: io::Error) -> Error {
    match e.get_ref().and_then(|x| x.downcast_ref::<rustls::Error>()) {
        Some(t) => tls_fault(t),
        None => e.into(),
    }
}

fn proxy_for(u: &Url) -> Option<(String, u16)> {
    if u.host == "localhost" || u.host.parse::<IpAddr>().is_ok_and(|i| i.is_loopback()) {
        return None;
    }
    let env = |n: &str| std::env::var(n).or_else(|_| std::env::var(n.to_lowercase())).ok().filter(|v| !v.is_empty());
    if env("NO_PROXY").is_some_and(|l| l.split(',').any(|x| {
        let x = x.trim().trim_start_matches("*.").trim_start_matches('.');
        !x.is_empty() && (x == "*" || u.host == x || u.host.ends_with(&format!(".{x}")))
    })) {
        return None;
    }
    let p = env(if u.tls { "HTTPS_PROXY" } else { "HTTP_PROXY" })?;
    let p = parse_url(if p.contains("://") { p.clone() } else { format!("http://{p}") }.as_str()).ok()?;
    Some((p.host, p.port))
}

fn dial(host: &str, port: u16, ip: Option<IpAddr>, ctx: &Ctx) -> Res<Sock> {
    let mut list: Vec<SocketAddr> = match ip {
        Some(ip) => vec![SocketAddr::new(ip, port)],
        None => (host, port).to_socket_addrs()?.collect(),
    };
    // HRemote chỉ mở cổng ở 127.0.0.1, còn "localhost" thường ra ::1 trước.
    if list.iter().all(|a| a.ip().is_loopback()) {
        list.sort_by_key(|a| a.is_ipv6());
    }
    let c = ctx.clone();
    race(list, ctx, move |at| Sock::connect(at, secs(8), &c)).unwrap_or_else(|| Err(err(format!("không tìm thấy {host}"))))
}

/// Nối tới nhiều địa chỉ của một máy, địa chỉ sau chỉ chờ địa chỉ trước 250 ms. Windows mất
/// hai giây mới báo một cổng đóng, nên thử lần lượt thì các lệnh hai giây đều hết giờ.
pub fn race<T: Send + 'static>(list: Vec<SocketAddr>, ctx: &Ctx, connect: impl Fn(SocketAddr) -> Res<T> + Clone + Send + 'static) -> Option<Res<T>> {
    if let [at] = list[..] {
        return Some(connect(at));
    }
    let (say, heard) = channel();
    let (mut left, mut open, mut last) = (list.into_iter(), 0, None);
    loop {
        if let Some(at) = left.next() {
            let (say, connect) = (say.clone(), connect.clone());
            open += 1;
            go("nối", move || drop(say.send(connect(at))));
        }
        while open > 0 {
            match heard.recv_timeout(ms(250)) {
                Ok(Ok(s)) => return Some(Ok(s)),
                Ok(Err(e)) => {
                    (open, last) = (open - 1, Some(Err(e)));
                    if left.len() > 0 {
                        break;
                    }
                }
                Err(_) if left.len() > 0 => break,
                Err(_) => {
                    if let Err(e) = ctx.check() {
                        return Some(Err(e));
                    }
                }
            }
        }
        if open == 0 && left.len() == 0 {
            return last;
        }
    }
}

impl Client {
    pub fn new() -> Client {
        Client { ip: None, limit: None, handshake: secs(20), follow: true, idle: Arc::default() }
    }
    pub fn limit(d: Duration) -> Client {
        Client { limit: Some(d), ..Client::new() }
    }
    /// Gọi thẳng địa chỉ Tailscale của một máy, không phụ thuộc DNS.
    pub fn to(ip: &str) -> Client {
        Client { ip: ip.parse().ok(), follow: false, ..Client::new() }
    }

    fn open(&self, u: &Url, ctx: &Ctx) -> Res<Conn> {
        let proxy = if self.ip.is_none() { proxy_for(u) } else { None };
        let mut s = match &proxy {
            Some((h, p)) => dial(h, *p, None, ctx)?,
            None => dial(&u.host, u.port, self.ip, ctx)?,
        };
        if !u.tls {
            return Ok(BufReader::with_capacity(64 << 10, Wire::Plain(s)));
        }
        if proxy.is_some() {
            write!(s, "CONNECT {0}:{1} HTTP/1.1\r\nHost: {0}:{1}\r\n\r\n", u.host, u.port)?;
            let mut head = vec![];
            let mut one = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
                if s.read(&mut one)? == 0 {
                    break;
                }
                head.push(one[0]);
            }
            if head.get(9..12) != Some(b"200") {
                return Err(err("máy trung gian từ chối kết nối"));
            }
        }
        #[cfg(test)]
        let conf = TEST_TLS.lock().clone().map_or_else(tls_config, Ok)?;
        #[cfg(not(test))]
        let conf = tls_config()?;
        let name = ServerName::try_from(u.host.clone()).map_err(|_| err("tên máy không hợp lệ"))?;
        let mut c = ClientConnection::new(conf, name).map_err(|e| tls_fault(&e))?;
        c.set_buffer_limit(Some(256 << 10));
        s.until = Some(Instant::now() + self.handshake);
        while c.is_handshaking() {
            c.complete_io(&mut s).map_err(|e| match unwrap_tls(e) {
                e if e.kind == Kind::Timeout && ctx.check().is_ok() => Error::of(Kind::Tls, "bắt tay TLS quá lâu"),
                e if matches!(e.kind, Kind::Other | Kind::Offline) => Error::of(Kind::Tls, format!("TLS: {e}")),
                e => e,
            })?;
        }
        s.until = None;
        Ok(BufReader::with_capacity(256 << 10, Wire::Tls(Box::new(StreamOwned::new(c, s)))))
    }

    fn reuse(&self, key: &str) -> Option<Conn> {
        let mut l = self.idle.lock();
        l.retain(|i| i.since.elapsed() < secs(60));
        while let Some(i) = l.iter().rposition(|i| i.key == key) {
            let mut c = l.remove(i).conn;
            if c.buffer().is_empty() && c.get_mut().sock().idle_ok() {
                return Some(c);
            }
        }
        None
    }

    pub fn close_idle(&self) {
        self.idle.lock().clear();
    }

    pub fn send(&self, ctx: &Ctx, method: &str, url: &str, headers: &[(&str, &str)], mut body: Body) -> Res<Reply> {
        let ctx = match self.limit {
            Some(d) => ctx.with_timeout(d),
            None => ctx.clone(),
        };
        let mut url = url.to_string();
        for _ in 0..6 {
            let r = self.once(&ctx, method, &url, headers, &mut body)?;
            if !(self.follow && method == "GET" && matches!(r.status, 301 | 302 | 303 | 307 | 308)) {
                return Ok(r);
            }
            let to = r.headers.get("Location").to_string();
            url = if to.starts_with('/') {
                let u = parse_url(&url)?;
                format!("{}://{}:{}{to}", if u.tls { "https" } else { "http" }, u.host, u.port)
            } else {
                to
            };
        }
        Err(err("chuyển hướng quá nhiều lần"))
    }

    fn once(&self, ctx: &Ctx, method: &str, url: &str, headers: &[(&str, &str)], body: &mut Body) -> Res<Reply> {
        let u = parse_url(url)?;
        let key = format!("{}|{}|{}", u.tls, u.host, u.port);
        let std_port = u.port == if u.tls { 443 } else { 80 };
        let host = if u.host.contains(':') { format!("[{}]", u.host) } else { u.host.clone() };
        let mut head = format!("{method} {} HTTP/1.1\r\nHost: {host}", u.path);
        if !std_port {
            head.push_str(&format!(":{}", u.port));
        }
        head.push_str("\r\nUser-Agent: HRemote\r\nAccept-Encoding: identity\r\n");
        for (k, v) in headers {
            if v.bytes().any(|c| c < 32 && c != 9) || k.is_empty() {
                return Err(err("tiêu đề không hợp lệ"));
            }
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        match body {
            Body::None if method == "POST" => head.push_str("Content-Length: 0\r\n"),
            Body::None => {}
            Body::Bytes(b) => head.push_str(&format!("Content-Length: {}\r\n", b.len())),
            Body::Stream(_) => head.push_str("Transfer-Encoding: chunked\r\n"),
        }
        head.push_str("\r\n");
        let mut reused = true;
        loop {
            let mut c = match if reused { self.reuse(&key) } else { None } {
                Some(c) => c,
                None => {
                    reused = false;
                    self.open(&u, ctx)?
                }
            };
            c.get_mut().sock().ctx = ctx.clone();
            match exchange(&mut c, head.as_bytes(), body) {
                Ok((status, h)) => {
                    let framing = if method == "HEAD" || status == 204 || status == 304 {
                        Framing::Len(0)
                    } else {
                        h.framing()?.unwrap_or(Framing::Eof)
                    };
                    let keep = !h.closes() && !matches!(framing, Framing::Eof) && !matches!(body, Body::Stream(_));
                    let mut r = Reply { status, headers: h, body: framing, conn: Some(c), key, keep, idle: self.idle.clone() };
                    r.settle();
                    return Ok(r);
                }
                // Kết nối cũ có thể vừa bị bên kia đóng; lệnh đọc thì gửi lại được.
                Err(Fail::Silent(_)) if reused && method == "GET" && !ctx.done() => reused = false,
                Err(Fail::Silent(e) | Fail::Hard(e)) => return Err(e),
            }
        }
    }

    pub fn get(&self, ctx: &Ctx, url: &str) -> Res<Reply> {
        self.send(ctx, "GET", url, &[], Body::None)
    }
}

enum Fail {
    Silent(Error), // chưa nhận được byte trả lời nào
    Hard(Error),
}

fn exchange(c: &mut Conn, head: &[u8], body: &mut Body) -> Result<(u16, Headers), Fail> {
    let mut local = None;
    let w = c.get_mut();
    let sent = (|| -> io::Result<()> {
        match body {
            Body::Bytes(b) if b.len() < 16 << 10 => w.write_all(&[head, b].concat())?,
            Body::Bytes(b) => {
                w.write_all(head)?;
                w.write_all(b)?;
            }
            Body::None => w.write_all(head)?,
            Body::Stream(r) => {
                w.write_all(head)?;
                let mut b = vec![0u8; 256 << 10];
                loop {
                    let n = match r.read(&mut b) {
                        Ok(n) => n,
                        Err(e) => {
                            local = Some(Error::from(e)); // không đọc được trên máy này
                            return Err(io::ErrorKind::Other.into());
                        }
                    };
                    write!(w, "{n:x}\r\n")?;
                    w.write_all(&b[..n])?;
                    w.write_all(b"\r\n")?;
                    if n == 0 {
                        break;
                    }
                }
            }
        }
        w.flush()
    })();
    if let Some(e) = local {
        w.sock().close();
        return Err(Fail::Hard(e));
    }
    // Bên kia có thể từ chối giữa chừng rồi đóng: vẫn thử đọc câu trả lời.
    if let Err(e) = &sent {
        if w.sock().ctx.done() {
            return Err(Fail::Hard(w.sock().ctx.check().err().unwrap_or_else(|| err(e.to_string()))));
        }
    }
    loop {
        let h = match read_head(c) {
            Ok(Some(h)) => h,
            Ok(None) => return Err(Fail::Silent(sent.err().map_or_else(|| err("bên kia đóng kết nối"), unwrap_tls))),
            Err(e) => return Err(Fail::Silent(unwrap_tls(e))),
        };
        let mut list = [httparse::EMPTY_HEADER; 128];
        let mut p = httparse::Response::new(&mut list);
        if !matches!(p.parse(&h), Ok(httparse::Status::Complete(_))) {
            return Err(Fail::Hard(err("trả lời không đúng HTTP")));
        }
        let code = p.code.unwrap_or(0);
        if (100..200).contains(&code) {
            continue;
        }
        return Ok((code, headers_of(p.headers)));
    }
}

impl Reply {
    /// Thân đã hết thì trả kết nối về kho.
    fn settle(&mut self) {
        if !self.body.done() {
            return;
        }
        if let Some(mut c) = self.conn.take() {
            if self.keep {
                c.get_mut().sock().ctx = Ctx::new();
                let mut l = self.idle.lock();
                if l.len() < 8 {
                    l.push(Idle { key: self.key.clone(), since: Instant::now(), conn: c });
                }
            }
        }
    }
    pub fn length(&self) -> Option<u64> {
        match self.body {
            Framing::Len(n) => Some(n),
            _ => None,
        }
    }
    /// Đọc tối đa max byte, phần dài hơn bị bỏ.
    pub fn read_max(&mut self, max: usize) -> Res<Vec<u8>> {
        let mut b = vec![];
        self.by_ref().take(max as u64).read_to_end(&mut b)?;
        if b.len() < max {
            self.settle();
        }
        Ok(b)
    }
    /// Câu báo lỗi mà bên kia gửi.
    pub fn said(&mut self) -> String {
        String::from_utf8_lossy(&self.read_max(2048).unwrap_or_default()).trim().to_string()
    }
    pub fn json<T: serde::de::DeserializeOwned>(&mut self, max: usize) -> Res<T> {
        crate::http::read_json(&self.read_max(max)?)
    }
    /// Giá trị cookie mà máy đích vừa đặt.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers.all("Set-Cookie").find_map(|l| {
            let (k, v) = l.split(';').next()?.trim().split_once('=')?;
            (k == name).then(|| v.to_string())
        })
    }
}

impl Read for Reply {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let Some(c) = &mut self.conn else { return Ok(0) };
        let r = self.body.read(c, b);
        self.settle();
        r
    }
}

/// Dùng trong kiểm thử: tham số của một địa chỉ.
pub fn query_of(url: &str) -> Vec<(String, String)> {
    parse_query(url.split_once('?').map_or("", |x| x.1))
}
