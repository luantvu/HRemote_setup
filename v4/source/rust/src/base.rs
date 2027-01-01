//! Đồ dùng chung: lỗi, nhật ký, ngữ cảnh có thể hủy, tín hiệu, số ngẫu nhiên.

use chrono::Local;
use parking_lot::{Condvar, Mutex};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/* ---- lỗi ---- */

/// Loại lỗi, để nơi gọi phân biệt được mà không phải so chuỗi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Other,
    // không thấy màn hình, xem lock.rs
    AdminAsks,
    SignIn,
    Saver,
    Away,
    NoPicture,
    NoMonitor,
    NoService,
    LockHelper,
    // mạng
    Cancelled,
    Timeout,
    Refused,
    Offline, // đứt kết nối giữa chừng, không tới được máy kia
    Cert,
    Tls,
    // nghiệp vụ
    NeedCode,
    Unpaired,
    OldPeer,
    OldFiles,
    OldDisplay,
    NoHRemote,
    NoName,
    BadCode,
    Wait,
    Removed,
    Updating,
    NoneYet,
    NotFound,
    Partial,
    TooBig,
    AppGone,
    UnlockBusy,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: Kind,
    pub text: String,
}

pub type Res<T> = Result<T, Error>;

impl Error {
    pub fn of(kind: Kind, text: impl Into<String>) -> Error {
        Error { kind, text: text.into() }
    }
    /// Máy đích không cho thấy màn hình, vì bất kỳ lý do nào.
    pub fn locked(&self) -> bool {
        use Kind::*;
        matches!(self.kind, AdminAsks | SignIn | Saver | Away | NoPicture | NoMonitor | NoService | LockHelper)
    }
    /// Không nói chuyện được với máy kia, chứ không phải máy kia từ chối.
    pub fn offline(&self) -> bool {
        use Kind::*;
        matches!(self.kind, Timeout | Refused | Offline | Cert | Tls)
    }
}

pub fn err(text: impl Into<String>) -> Error {
    Error::of(Kind::Other, text)
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.text)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Error {
        use std::io::ErrorKind as K;
        if let Some(own) = e.get_ref().and_then(|x| x.downcast_ref::<Error>()) {
            return own.clone();
        }
        let kind = match e.kind() {
            K::NotFound => Kind::NotFound,
            K::TimedOut => Kind::Timeout,
            K::ConnectionRefused => Kind::Refused,
            K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::NotConnected | K::HostUnreachable | K::NetworkUnreachable => Kind::Offline,
            _ => Kind::Other,
        };
        Error::of(kind, e.to_string())
    }
}

impl From<Error> for std::io::Error {
    fn from(e: Error) -> std::io::Error {
        std::io::Error::other(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Error {
        err(e.to_string())
    }
}

/// Ghi kết quả vào nhật ký: "được" hoặc lý do hỏng.
pub fn how<T>(r: &Res<T>) -> String {
    match r {
        Ok(_) => "được".into(),
        Err(e) => e.to_string(),
    }
}

/* ---- nhật ký ---- */

static JOURNAL: Mutex<Option<File>> = Mutex::new(None);

pub fn journal_to(f: File) {
    *JOURNAL.lock() = Some(f);
}

pub fn journal_append(path: &Path) {
    if let Ok(f) = OpenOptions::new().append(true).create(true).open(path) {
        journal_to(f);
    }
}

pub fn write_log(text: fmt::Arguments) {
    let line = format!("{} {}\n", Local::now().format("%Y/%m/%d %H:%M:%S"), text);
    if let Some(f) = JOURNAL.lock().as_mut() {
        let _ = f.write_all(line.as_bytes());
    }
    let _ = std::io::stderr().write_all(line.as_bytes()); // không có cửa sổ dòng lệnh thì thôi
}

#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { $crate::base::write_log(format_args!($($a)*)) };
}

/* ---- ngữ cảnh ---- */

/// Việc có thể bị hủy: hết giờ, bên kia ngắt kết nối, hoặc nơi gọi cho dừng.
#[derive(Clone, Default)]
pub struct Ctx(Option<Arc<CtxIn>>);

struct CtxIn {
    parent: Ctx,
    until: Option<Instant>,
    off: AtomicBool,
    peer: Option<TcpStream>, // ở chế độ không chặn
}

impl Ctx {
    pub fn new() -> Ctx {
        Ctx::default()
    }
    fn child(&self, until: Option<Instant>, peer: Option<TcpStream>) -> Ctx {
        Ctx(Some(Arc::new(CtxIn { parent: self.clone(), until, off: AtomicBool::new(false), peer })))
    }
    pub fn with_cancel(&self) -> Ctx {
        self.child(None, None)
    }
    pub fn with_timeout(&self, d: Duration) -> Ctx {
        self.child(Some(Instant::now() + d), None)
    }
    /// Hủy khi thiết bị ở đầu kia ngắt kết nối.
    pub fn with_peer(&self, s: TcpStream) -> Ctx {
        self.child(None, Some(s))
    }
    pub fn cancel(&self) {
        if let Some(c) = &self.0 {
            c.off.store(true, Ordering::SeqCst);
        }
    }
    pub fn check(&self) -> Res<()> {
        let Some(c) = &self.0 else { return Ok(()) };
        if c.off.load(Ordering::SeqCst) {
            return Err(Error::of(Kind::Cancelled, "đã dừng"));
        }
        if c.until.is_some_and(|t| Instant::now() >= t) {
            return Err(Error::of(Kind::Timeout, "quá thời gian chờ"));
        }
        if let Some(s) = &c.peer {
            let mut b = [0u8; 1];
            let gone = match s.peek(&mut b) {
                Ok(n) => n == 0,
                Err(e) => e.kind() != std::io::ErrorKind::WouldBlock && e.kind() != std::io::ErrorKind::Interrupted,
            };
            if gone {
                c.off.store(true, Ordering::SeqCst);
                return Err(Error::of(Kind::Cancelled, "bên kia đã ngắt"));
            }
        }
        c.parent.check()
    }
    pub fn done(&self) -> bool {
        self.check().is_err()
    }
    /// Ngủ, dậy sớm khi bị hủy. Trả về true nếu bị hủy.
    pub fn sleep(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        loop {
            if self.done() {
                return true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
    }
}

/* ---- tín hiệu ---- */

/// Cờ chờ được. `set` đánh thức mọi nơi đang chờ và giữ nguyên tới khi `clear`.
#[derive(Default)]
pub struct Signal {
    on: Mutex<bool>,
    cv: Condvar,
}

impl Signal {
    pub fn new() -> Arc<Signal> {
        Arc::new(Signal::default())
    }
    pub fn set(&self) {
        *self.on.lock() = true;
        self.cv.notify_all();
    }
    pub fn is_set(&self) -> bool {
        *self.on.lock()
    }
    /// Chờ tối đa d; true nếu cờ đã bật.
    pub fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        let mut on = self.on.lock();
        while !*on {
            if self.cv.wait_until(&mut on, end).timed_out() {
                return *on;
            }
        }
        true
    }
    /// Như wait nhưng tắt cờ khi nhận, để mỗi lần bật chỉ đánh thức một lần.
    pub fn take(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        let mut on = self.on.lock();
        while !*on {
            if self.cv.wait_until(&mut on, end).timed_out() {
                break;
            }
        }
        std::mem::replace(&mut *on, false)
    }
    pub fn wait_forever(&self) {
        let mut on = self.on.lock();
        while !*on {
            self.cv.wait(&mut on);
        }
    }
}

/* ---- lặt vặt ---- */

pub fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    getrandom::fill(&mut b).expect("Windows không cho số ngẫu nhiên");
    b
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn random_hex(n: usize) -> String {
    hex(&random(n))
}

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Mở một luồng có tên, để nhật ký lỗi cho biết luồng nào hỏng.
pub fn go(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        log!("không mở được luồng {name}: {e}");
    }
}

/// Mốc đã qua lâu hơn mọi khoảng chờ trong chương trình, thay cho thời điểm rỗng.
pub fn long_ago() -> Instant {
    let now = Instant::now();
    // Windows đếm từ lúc mở máy, nên máy vừa bật không lùi được xa.
    [86400, 3600, 600, 60, 1].iter().find_map(|&s| now.checked_sub(secs(s))).unwrap_or(now)
}

/// Ghi qua tệp tạm rồi đổi tên, để mất điện giữa chừng không để lại tệp dở.
pub fn write_whole(path: &Path, b: &[u8]) -> Res<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// strings.Fields rồi nối lại bằng một dấu cách.
pub fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Đuôi tệp kể cả dấu chấm, như filepath.Ext của Go.
pub fn ext_of(name: &str) -> &str {
    match name.rfind(['.', '/', '\\']) {
        Some(i) if name.as_bytes()[i] == b'.' => &name[i..],
        _ => "",
    }
}
