//! Hỏi và điều khiển Tailscale qua lệnh `tailscale`.

use crate::account::{peer_version, Machine};
use crate::base::*;
use crate::net::Client;
use parking_lot::Mutex;
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::net::IpAddr;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TailState {
    pub url: String,     // địa chỉ mở trên điện thoại
    pub serving: bool,   // đã bật chuyển tiếp tới HRemote
    pub problem: String,
    pub plain: bool,     // cổng 80 cũng tới HRemote, để gõ thiếu https:// vẫn vào được
    pub plain_taken: bool,
}

pub const TAIL_DOWN: &str = "Tailscale chưa kết nối. Mở Tailscale và đăng nhập.";

type Run = dyn Fn(&Ctx, &[&str]) -> (String, Res<()>) + Send + Sync;
type Probe = dyn Fn(&Ctx, &str, &str) -> Res<()> + Send + Sync;
type Version = dyn Fn(&Ctx, &Machine) -> Res<(String, bool)> + Send + Sync; // và có vào bằng cửa riêng không

pub struct Tailscale {
    port: u16,
    pub probe: Box<Probe>,
    pub run: Box<Run>,
    pub version: Box<Version>, // hỏi phiên bản HRemote trên một máy khác
    m: Mutex<(TailState, Option<Instant>)>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TailStatus {
    pub backend_state: String,
    pub health: Vec<String>,
    #[serde(rename = "Self")]
    pub me: TailPeer,
    pub peer: BTreeMap<String, TailPeer>,
    pub user: BTreeMap<String, TailUser>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct TailUser {
    pub login_name: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct TailPeer {
    #[serde(rename = "DNSName")]
    pub dns_name: String,
    #[serde(rename = "OS")]
    pub os: String,
    #[serde(rename = "TailscaleIPs")]
    pub ips: Vec<String>,
    #[serde(rename = "UserID")]
    pub user_id: i64,
    #[serde(rename = "Online")]
    pub online: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Serve {
    web: BTreeMap<String, Web>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Web {
    handlers: BTreeMap<String, Proxy>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Proxy {
    proxy: String,
}

/// Chạy một lệnh, gom cả hai luồng ra, giết khi hết giờ.
pub fn run_command(ctx: &Ctx, path: &str, args: &[&str]) -> (String, Res<()>) {
    let mut c = Command::new(path);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    crate::sys::hide_console(&mut c);
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return (String::new(), Err(e.into())),
    };
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    for r in [child.stdout.take().map(|r| Box::new(r) as Box<dyn Read + Send>), child.stderr.take().map(|r| Box::new(r) as _)].into_iter().flatten() {
        let tx = tx.clone();
        go("lệnh ngoài", move || {
            let mut r = r;
            let mut b = [0u8; 8192];
            while let Ok(n) = r.read(&mut b) {
                if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let mut out = vec![];
    let done = loop {
        while let Ok(b) = rx.try_recv() {
            out.extend(b);
        }
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break Ok(()),
            Ok(Some(s)) => break Err(err(s.to_string())),
            Err(e) => break Err(e.into()),
            Ok(None) => {}
        }
        if let Err(e) = ctx.check() {
            let _ = child.kill();
            let _ = child.wait();
            break Err(e);
        }
        std::thread::sleep(ms(15));
    };
    let end = Instant::now() + secs(1);
    while let Ok(b) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        out.extend(b);
    }
    (String::from_utf8_lossy(&out).into_owned(), done)
}

fn tail_state(problem: &str) -> TailState {
    TailState { problem: problem.into(), ..TailState::default() }
}

static ENABLE_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://login\.tailscale\.com/\S+").unwrap());
static PONG_VIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"via (\S+) in ([\d.]+)(ms|µs|us|s)").unwrap());

impl Tailscale {
    pub fn new(port: u16) -> Tailscale {
        Tailscale {
            port,
            probe: Box::new(probe_https),
            version: Box::new(peer_version),
            run: Box::new(|ctx, args| run_command(ctx, &crate::sys::tailscale_path(), args)),
            m: Mutex::new((TailState::default(), None)),
        }
    }

    pub fn state(&self) -> TailState {
        let mut m = self.m.lock();
        if m.1.is_none_or(|t| Instant::now() > t) {
            *m = (self.check(), Some(Instant::now() + secs(10)));
        }
        m.0.clone()
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, args: &[&str]) -> Res<T> {
        let (out, e) = (self.run)(ctx, args);
        if let Err(e) = e {
            if e.kind == Kind::NotFound {
                return Err(e);
            }
        }
        // Có thể có dòng cảnh báo đứng trước và sau.
        let from = &out[out.find('{').unwrap_or(0)..];
        let v = serde_json::Deserializer::from_str(from).into_iter::<serde_json::Value>().next();
        let v = v.ok_or_else(|| err("Tailscale không trả lời"))??;
        crate::http::read_json(v.to_string().as_bytes())
    }

    /// Địa chỉ của máy và cổng nào đã chuyển tiếp tới HRemote.
    pub fn check(&self) -> TailState {
        let ctx = Ctx::new().with_timeout(secs(8));
        let s: TailStatus = match self.json(&ctx, &["status", "--json"]) {
            Err(e) if e.kind == Kind::NotFound => return tail_state("Không tìm thấy Tailscale. Cài Tailscale rồi mở lại HRemote."),
            Err(_) => return tail_state(TAIL_DOWN),
            Ok(s) => s,
        };
        if s.backend_state != "Running" || s.me.dns_name.is_empty() {
            return tail_state(TAIL_DOWN);
        }
        let mut st = TailState { url: format!("https://{}", s.me.dns_name.trim_end_matches('.')), ..TailState::default() };
        let Ok(c) = self.json::<Serve>(&ctx, &["serve", "status", "--json"]) else { return st };
        let ours = format!("http://127.0.0.1:{}", self.port);
        for (host, web) in &c.web {
            let mine = web.handlers.get("/").is_some_and(|h| h.proxy == ours);
            if host.ends_with(":443") {
                st.serving = mine;
                if !mine {
                    st.problem = "Tailscale đang chia sẻ một dịch vụ khác. Hãy tắt dịch vụ đó trước.".into();
                }
            } else if host.ends_with(":80") {
                st.plain = mine;
                st.plain_taken = !mine;
            }
        }
        st
    }

    /// Thử đi đúng đường mà điện thoại sẽ đi, trừ đoạn mạng giữa hai máy. Lần đầu, bước
    /// này cũng khiến Tailscale xin chứng chỉ HTTPS, để điện thoại không phải chờ.
    pub fn diagnose(&self) -> String {
        #[derive(Default, Deserialize)]
        #[serde(default, rename_all = "PascalCase")]
        struct Prefs {
            shields_up: bool,
        }
        let st = self.check();
        if !st.problem.is_empty() {
            return st.problem;
        }
        if !st.serving {
            return "Chưa bật kết nối. Bấm Bật kết nối.".into();
        }
        let ctx = Ctx::new().with_timeout(secs(90));
        if self.json::<Prefs>(&ctx, &["debug", "prefs"]).is_ok_and(|p| p.shields_up) {
            return "Tailscale trên máy này đang chặn kết nối đến. Bấm chuột phải vào biểu tượng Tailscale, mở Preferences và bật Allow incoming connections.".into();
        }
        let s = match self.json::<TailStatus>(&ctx, &["status", "--json"]) {
            Ok(s) if !s.me.ips.is_empty() => s,
            _ => return "Không đọc được trạng thái Tailscale.".into(),
        };
        if !s.health.is_empty() {
            log!("Tailscale cảnh báo: {}", s.health.join("; "));
        }
        let start = Instant::now();
        if let Err(e) = (self.probe)(&ctx, &st.url, &s.me.ips[0]) {
            log!("tự kiểm tra HTTPS: {e}");
            return format!("Tailscale chưa mở được trang HTTPS: {e}");
        }
        log!("tự kiểm tra HTTPS: đạt sau {:.1} giây", start.elapsed().as_secs_f64());
        let phones: Vec<_> = s.peer.values().filter(|p| p.os == "iOS").collect();
        let online = phones.iter().filter(|p| p.online).count();
        log!("iPhone, iPad trong mạng: {}, đang nối: {online}", phones.len());
        if online == 0 {
            return "Máy này đã sẵn sàng, nhưng chưa thấy iPhone hay iPad nào đang nối. Mở Tailscale trên điện thoại và bật kết nối.".into();
        }
        "Máy này đã sẵn sàng. Quét mã QR bằng camera của điện thoại để mở.".into()
    }

    /// Bật chuyển tiếp HTTPS trong mạng riêng. Nếu tài khoản chưa bật tính năng này,
    /// Tailscale in ra một đường dẫn để chủ tài khoản đồng ý.
    pub fn serve(&self) -> Res<Option<String>> {
        let st = self.check();
        if !st.problem.is_empty() {
            return Err(err(st.problem));
        }
        let ctx = Ctx::new().with_timeout(secs(20));
        let (out, e) = (self.run)(&ctx, &["serve", "--bg", &self.port.to_string()]);
        self.m.lock().1 = None;
        if let Some(l) = ENABLE_LINK.find(&out) {
            return Ok(Some(l.as_str().into()));
        }
        if let Err(e) = e {
            return Err(err(format!("Tailscale báo lỗi: {}", format!("{out} {e}").trim())));
        }
        self.serve_plain();
        Ok(None)
    }

    /// Mở cổng HTTPS port trong mạng riêng, chuyển tới cổng to trên máy này. Cổng đã có chủ
    /// khác thì để yên.
    pub fn open_door(&self, port: u16, to: u16) -> Res<()> {
        let ctx = Ctx::new().with_timeout(secs(20));
        let c = self.json::<Serve>(&ctx, &["serve", "status", "--json"])?;
        let ours = format!("http://127.0.0.1:{to}");
        match c.web.iter().find(|(host, _)| host.ends_with(&format!(":{port}"))) {
            Some((_, web)) if web.handlers.get("/").is_some_and(|h| h.proxy == ours) => return Ok(()),
            Some(_) => return Err(err("một dịch vụ khác đang dùng cổng này")),
            None => {}
        }
        let (out, e) = (self.run)(&ctx, &["serve", "--bg", &format!("--https={port}"), &ours]);
        e.map_err(|e| err(format!("{out} {e}").trim()))
    }

    /// Mở thêm cổng 80 trong mạng riêng. Safari gõ thiếu "https://" sẽ vào cổng này; nếu
    /// không có gì trả lời thì trang tải mãi. HRemote chỉ dùng nó để chuyển sang HTTPS.
    pub fn serve_plain(&self) {
        let st = self.check();
        if !st.serving || st.plain || st.plain_taken {
            return;
        }
        let ctx = Ctx::new().with_timeout(secs(20));
        let (out, e) = (self.run)(&ctx, &["serve", "--bg", "--http=80", &self.port.to_string()]);
        if let Err(e) = e {
            log!("mở cổng 80: {} {e}", out.trim());
        }
    }

    /// Hỏi Tailscale hai máy đang nối theo đường nào. Lệnh ping cũng khiến Tailscale thử
    /// chuyển sang đường nối thẳng nếu đang đi vòng.
    pub fn route(&self, ctx: &Ctx, ip: &str) -> String {
        let (out, _) = (self.run)(&ctx.with_timeout(secs(10)), &["ping", "--c", "1", "--timeout", "4s", "--until-direct=false", ip]);
        route_text(&out)
    }
}

fn probe_https(ctx: &Ctx, url: &str, ip: &str) -> Res<()> {
    let mut c = Client::to(ip);
    c.handshake = Duration::from_secs(80); // chờ cấp chứng chỉ lần đầu
    let r = c.get(ctx, &format!("{url}/icon.png"))?;
    if r.status >= 500 {
        return Err(err(format!("mã lỗi {}", r.status)));
    }
    Ok(()) // 403 cũng đạt: Tailscale không gửi danh tính khi máy tự gọi mình
}

pub fn route_text(out: &str) -> String {
    let Some(m) = PONG_VIA.captures(out) else { return String::new() };
    let mut n: f64 = m[2].parse().unwrap_or(0.0);
    match &m[3] {
        "s" => n *= 1000.0,
        "us" | "µs" => n /= 1000.0,
        _ => {}
    }
    let wait = format!("{} ms", ((n + 0.5) as i64).max(1));
    let host = m[1].rsplit_once(':').map_or("", |x| x.0).trim_matches(['[', ']']);
    let ip: Option<IpAddr> = host.split('%').next().and_then(|h| h.parse().ok());
    let near = match ip {
        None => return format!("Đi vòng qua máy chủ trung gian, {wait}"), // DERP(hkg) hoặc peer-relay(...)
        Some(IpAddr::V4(a)) => a.is_private() || a.is_link_local(),
        Some(IpAddr::V6(a)) => a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80,
    };
    if near {
        format!("Nối thẳng trong LAN, {wait}")
    } else {
        format!("Nối thẳng, {wait}")
    }
}
