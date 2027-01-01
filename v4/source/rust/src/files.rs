//! Tệp đã chép đi qua mạng dưới dạng một luồng tar: một yêu cầu cho cả bộ, nên thư
//! mục có nhiều tệp nhỏ vẫn nhanh và bộ tệp hoặc đủ, hoặc không có gì.

use crate::base::*;
use crate::client::Link;
use crate::http::{Req, Resp};
use crate::net::{Body, Reply};
use crate::server::{device_key, Server};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FILES_KIND: &str = "application/x-hremote-files"; // trong /api/clipboard: chỉ là mô tả, chưa có tệp
const MAX_ENTRIES: usize = 200_000;
const SPARE_DISK: i64 = 300 << 20;

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub name: String, // tên trong bộ, dùng dấu /
    pub dir: bool,
    pub size: u64,
    pub modified: SystemTime,
}

/// Các tệp và thư mục được chép cùng một lần.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bundle {
    pub label: String,
    pub count: i64, // số tệp, không tính thư mục
    pub size: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip)]
    pub items: Vec<Item>,
}

fn base_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Lỗi kèm theo phần đã gom được, để nơi gọi vẫn báo được tên và dung lượng.
pub fn gather(ctx: &Ctx, paths: &[PathBuf]) -> Result<Bundle, (Bundle, Error)> {
    let mut b = Bundle::default();
    match gather_into(ctx, paths, &mut b) {
        Ok(()) => Ok(b),
        Err(e) => Err((b, e)),
    }
}

fn gather_into(ctx: &Ctx, paths: &[PathBuf], b: &mut Bundle) -> Res<()> {
    let mut used = HashSet::new();
    for p in paths {
        let base = base_name(p);
        if base.is_empty() || p.parent().is_none() {
            return Err(err("Không chép được cả ổ đĩa. Hãy chọn thư mục bên trong."));
        }
        let mut name = base.clone();
        let mut i = 2;
        while !used.insert(name.to_lowercase()) {
            let ext = ext_of(&base);
            name = format!("{} ({i}){ext}", &base[..base.len() - ext.len()]);
            i += 1;
        }
        for d in walkdir::WalkDir::new(p).follow_root_links(false).sort_by_file_name() {
            let unread = |at: &Path| err(format!("Không đọc được {}", base_name(at)));
            let d = d.map_err(|e| unread(e.path().unwrap_or(p)))?;
            ctx.check()?;
            let kind = d.file_type();
            if !kind.is_dir() && !kind.is_file() {
                if d.depth() == 0 {
                    return Err(err(format!("{base} là lối tắt hệ thống, không chép được")));
                }
                continue; // không đi theo liên kết ra ngoài thư mục được chọn
            }
            let info = d.metadata().map_err(|_| unread(d.path()))?;
            if b.items.len() >= MAX_ENTRIES {
                return Err(err("Thư mục có quá nhiều tệp. Hãy nén lại rồi chép."));
            }
            let mut it = Item {
                path: d.path().into(),
                name: name.clone(),
                dir: kind.is_dir(),
                size: 0,
                modified: info.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            };
            for part in d.path().strip_prefix(p).unwrap_or(Path::new("")).components() {
                it.name.push('/');
                it.name.push_str(&part.as_os_str().to_string_lossy());
            }
            if !it.dir {
                it.size = info.len();
                b.size += it.size as i64;
                b.count += 1;
            }
            b.items.push(it);
        }
    }
    if b.items.is_empty() {
        return Err(err("Không có tệp nào để chép"));
    }
    b.label = if paths.len() > 1 { format!("{} mục", paths.len()) } else { base_name(&paths[0]) };
    Ok(())
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Bundle {
    /// Gửi cả bộ vào w. Tệp đổi kích thước giữa chừng là lỗi, để không giao một bản cụt.
    pub fn write(&self, ctx: &Ctx, w: impl Write) -> Res<()> {
        let mut t = tar::Builder::new(io::BufWriter::with_capacity(256 << 10, w));
        for it in &self.items {
            ctx.check()?;
            let mut h = tar::Header::new_gnu();
            h.set_mtime(unix(it.modified));
            h.set_size(it.size);
            if it.dir {
                h.set_entry_type(tar::EntryType::Directory);
                h.set_mode(0o755);
                t.append_data(&mut h, format!("{}/", it.name), io::empty())?;
                continue;
            }
            h.set_entry_type(tar::EntryType::Regular);
            h.set_mode(0o644);
            let base = base_name(&it.path);
            let f = File::open(&it.path).map_err(|_| err(format!("Không mở được {base}, có thể ứng dụng khác đang dùng")))?;
            t.append_data(&mut h, &it.name, Exact { f, left: it.size, ctx, base })?;
        }
        t.into_inner()?.flush()?;
        Ok(())
    }
}

/// Đọc đúng số byte đã báo; tệp ngắn đi là lỗi.
struct Exact<'a> {
    f: File,
    left: u64,
    ctx: &'a Ctx,
    base: String,
}

impl Read for Exact<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.ctx.check()?;
        let most = b.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let n = self.f.read(&mut b[..most])?;
        if n == 0 {
            return Err(err(format!("{} thay đổi trong lúc chép, hãy chép lại", self.base)).into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// Tên thiết bị của Windows, kể cả khi có đuôi: mở tệp tên đó là mở thiết bị.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim().to_uppercase();
    DEVICES.contains(&stem.as_str()) || stem.chars().count() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
}

/// Chỉ nhận tên nằm gọn trong thư mục nhận.
pub fn safe_name(name: &str) -> Option<PathBuf> {
    let p = name.strip_suffix('/').unwrap_or(name);
    if p.is_empty() || p.contains([':', '\0', '\\']) || p.starts_with('/') {
        return None;
    }
    let mut out = PathBuf::new();
    for c in Path::new(p).components() {
        match c {
            Component::Normal(n) if !(cfg!(windows) && is_device(&n.to_string_lossy())) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn partial() -> Error {
    Error::of(Kind::Partial, "Tệp chưa sang đủ, hãy chép lại")
}

pub fn not_saved(e: impl std::fmt::Display) -> Error {
    log!("lưu tệp đã chép: {e}");
    err("Không lưu được tệp. Kiểm tra ổ đĩa còn chỗ, rồi chép lại.")
}

pub fn create_new(at: &Path) -> io::Result<File> {
    fs::OpenOptions::new().write(true).create_new(true).open(at)
}

/// Chép ra tệp, phân biệt lỗi của ổ đĩa với lỗi của bên gửi.
pub fn pour(from: &mut impl Read, f: &mut File) -> Res<u64> {
    let mut b = vec![0u8; 256 << 10];
    let mut all = 0;
    loop {
        let n = match from.read(&mut b) {
            Ok(0) => return Ok(all),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(partial()),
        };
        f.write_all(&b[..n]).map_err(not_saved)?;
        all += n as u64;
    }
}

fn set_time(at: &Path, t: SystemTime) {
    let mut o = fs::OpenOptions::new();
    o.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x02000000); // FILE_FLAG_BACKUP_SEMANTICS, để mở được thư mục
    }
    #[cfg(unix)]
    if at.is_dir() {
        o.write(false).read(true);
    }
    if let Ok(f) = o.open(at) {
        let _ = f.set_times(fs::FileTimes::new().set_accessed(t).set_modified(t));
    }
}

/// Ghi luồng tar vào dir và trả về các mục ở lớp ngoài cùng.
pub fn unpack_files(r: impl Read, dir: &Path) -> Res<Vec<PathBuf>> {
    let mut t = tar::Archive::new(io::BufReader::with_capacity(256 << 10, r));
    let mut seen = HashSet::new();
    let mut roots = vec![];
    let mut times: HashMap<PathBuf, SystemTime> = HashMap::new();
    for (n, h) in t.entries().map_err(|_| partial())?.enumerate() {
        let mut h = h.map_err(|_| partial())?;
        let raw = String::from_utf8(h.path_bytes().into_owned()).unwrap_or_default();
        let bad = || err(format!("Tên tệp không hợp lệ: {raw:?}"));
        let name = safe_name(&raw).filter(|_| n < MAX_ENTRIES).ok_or_else(bad)?;
        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(h.header().mtime().unwrap_or(0));
        let at = dir.join(&name);
        let top = PathBuf::from(name.components().next().ok_or_else(bad)?.as_os_str());
        if seen.insert(top.clone()) {
            roots.push(dir.join(top));
        }
        match h.header().entry_type() {
            tar::EntryType::Directory => {
                fs::create_dir_all(&at).map_err(not_saved)?;
                times.insert(at, when);
            }
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(up) = at.parent() {
                    fs::create_dir_all(up).map_err(not_saved)?;
                }
                let size = h.size();
                let mut f = create_new(&at).map_err(not_saved)?;
                if pour(&mut h, &mut f)? != size {
                    return Err(partial());
                }
                drop(f);
                set_time(&at, when);
            }
            _ => return Err(err(format!("Không nhận loại tệp này: {raw:?}"))),
        }
    }
    // Đọc nốt phần đệm cuối luồng, để kết nối dùng lại được và biết luồng có trọn không.
    io::copy(&mut t.into_inner(), &mut io::sink()).map_err(|_| partial())?;
    for (at, m) in times {
        set_time(&at, m);
    }
    if roots.is_empty() {
        return Err(err("Không nhận được tệp nào"));
    }
    Ok(roots)
}

/// Chỗ để tạm các tệp nhận từ máy kia, chờ người dùng dán.
#[derive(Clone)]
pub struct Stash {
    pub dir: PathBuf,
}

impl Stash {
    pub fn make(&self) -> Res<PathBuf> {
        self.clean(secs(3600));
        let at = self.dir.join(random_hex(4));
        fs::create_dir_all(&at).map_err(not_saved)?;
        Ok(at)
    }

    pub fn clean(&self, age: Duration) {
        for e in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > age);
            if old {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }

    /// Kiểm tra ổ đĩa còn đủ chỗ cho n byte.
    pub fn room(&self, n: i64) -> Res<()> {
        if n < 0 {
            return Err(err("Dung lượng không hợp lệ"));
        }
        let _ = fs::create_dir_all(&self.dir);
        if let Some(free) = crate::sys::free_space(&self.dir) {
            if free - SPARE_DISK < n {
                return Err(err(format!("Ổ đĩa của máy nhận chỉ còn trống {}", size_text(free.max(0)))));
            }
        }
        Ok(())
    }

    /// Nhận trọn một bộ tệp rồi giao cho put để đặt vào bộ nhớ tạm.
    pub fn receive(&self, r: impl Read, put: impl FnOnce(&[PathBuf]) -> Res<()>) -> Res<()> {
        let dir = self.make()?;
        let done = unpack_files(r, &dir).and_then(|roots| {
            set_time(&dir, SystemTime::now()); // tính tuổi từ lúc nhận xong
            put(&roots)
        });
        if done.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        done
    }
}

pub fn size_text(n: i64) -> String {
    let mut unit = "KB";
    let mut v = n as f64 / 1024.0;
    for u in ["MB", "GB", "TB"] {
        if v < 1000.0 {
            break;
        }
        unit = u;
        v /= 1024.0;
    }
    let digits = if v >= 100.0 || unit == "KB" { 0 } else { 1 };
    format!("{v:.digits$} {unit}").replacen('.', ",", 1)
}

/* ---- phía máy đích ---- */

impl Server {
    /// Xóa bộ nhớ tạm ngay khi máy kia chép tệp mới, để lệnh dán bấm sớm không dán
    /// nhầm nội dung cũ, và báo trước nếu không đủ chỗ.
    pub fn start_files(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            size: i64,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let cleared = {
            let _turn = self.clip_turn.lock();
            let done = self.desk.clear_clip();
            self.claim_clip(r);
            done
        };
        match cleared.and_then(|_| self.stash().room(i.size)) {
            Err(e) => w.conflict(&e),
            Ok(()) => w.no_content(),
        }
    }

    /// Ghi nhận nội dung hiện có là do thiết bị gửi r chép sang. Gọi khi đang giữ
    /// clip_turn.
    pub fn claim_clip(&self, r: &Req) -> u32 {
        let seq = self.desk.clip_seq();
        let mut m = self.m.lock();
        m.clip_by = device_key(r).to_string();
        m.clip_at = seq;
        seq
    }

    pub fn take_files(&self, r: &mut Req, w: &mut Resp) {
        let (seq, by) = {
            let m = self.m.lock();
            (m.clip_at, m.clip_by.clone())
        };
        if by != device_key(r) {
            return w.error(409, "Máy nhận vừa chép nội dung khác");
        }
        let mut now = seq;
        let dir = self.stash().make();
        let done = dir.and_then(|dir| {
            let done = unpack_files(&mut *r, &dir).and_then(|roots| {
                set_time(&dir, SystemTime::now());
                let _turn = self.clip_turn.lock();
                if self.desk.clip_seq() != seq {
                    return Err(err("máy nhận vừa chép nội dung khác"));
                }
                let done = self.desk.copy_files(&roots);
                now = self.claim_clip(r);
                done
            });
            if done.is_err() {
                let _ = fs::remove_dir_all(&dir);
            }
            done
        });
        match done {
            Err(e) => w.conflict(&e),
            Ok(()) => {
                w.set("X-HRemote-Clip", now.to_string());
                w.no_content();
            }
        }
    }

    /// Chỉ gửi những tệp đang nằm trong bộ nhớ tạm của máy này.
    pub fn give_files(&self, r: &mut Req, w: &mut Resp) {
        let seq: u32 = r.q("seq").parse().unwrap_or(0);
        let files = match self.desk.read_clip() {
            Ok(c) if !c.files.is_empty() && self.desk.clip_seq() == seq => c.files,
            _ => return w.error(409, "Máy kia vừa chép nội dung khác"),
        };
        let b = match gather(&r.ctx, &files) {
            Ok(b) => b,
            Err((_, e)) => return w.conflict(&e),
        };
        w.set("Content-Type", "application/x-tar");
        if let Err(e) = b.write(&r.ctx, &mut *w) {
            if !r.ctx.done() {
                log!("gửi tệp đã chép: {e}");
            }
            w.abort(); // cắt kết nối để máy nhận biết là chưa đủ
        }
    }
}

/* ---- phía máy điều khiển ---- */

fn files_reply(r: &mut Reply) -> Res<()> {
    match r.status {
        200 | 204 => Ok(()),
        404 | 405 => Err(Error::of(Kind::OldFiles, "Máy kia cần HRemote 2.15 trở lên để chép tệp")),
        _ => Err(err(r.said())),
    }
}

/// Biến việc ghi của Bundle thành luồng đọc, chạy ở luồng riêng.
struct Pipe {
    rx: std::sync::mpsc::Receiver<Res<Vec<u8>>>,
    buf: Vec<u8>,
    at: usize,
    over: bool,
}

struct PipeEnd<'a> {
    tx: std::sync::mpsc::SyncSender<Res<Vec<u8>>>,
    moved: &'a (dyn Fn(usize) + Sync),
}

impl Write for PipeEnd<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.tx.send(Ok(b.to_vec())).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        (self.moved)(b.len());
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Pipe {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        while self.at == self.buf.len() {
            if self.over {
                return Ok(0);
            }
            match self.rx.recv() {
                Ok(Ok(v)) => {
                    self.buf = v;
                    self.at = 0;
                }
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => self.over = true,
            }
        }
        let n = b.len().min(self.buf.len() - self.at);
        b[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Link {
    pub fn start_files(&self, ctx: &Ctx, size: i64) -> Res<()> {
        let body = serde_json::json!({ "size": size }).to_string();
        let mut r = self.send(&ctx.with_timeout(secs(20)), "POST", "/api/files/start", "application/json", Body::Bytes(body.as_bytes()))?;
        files_reply(&mut r)
    }

    pub fn send_files(&self, ctx: &Ctx, b: &Bundle, moved: &(dyn Fn(usize) + Sync)) -> Res<()> {
        std::thread::scope(|sc| {
            let (tx, rx) = std::sync::mpsc::sync_channel(2);
            sc.spawn(move || {
                if let Err(e) = b.write(ctx, PipeEnd { tx: tx.clone(), moved }) {
                    let _ = tx.send(Err(e)); // không đọc được tệp trên máy này
                }
            });
            let mut from = Pipe { rx, buf: vec![], at: 0, over: false };
            let r = self.send(ctx, "POST", "/api/files", "application/x-tar", Body::Stream(&mut from));
            drop(from); // bên kia từ chối giữa chừng thì luồng ghi cũng dừng
            files_reply(&mut r?)
        })
    }

    pub fn fetch_files(&self, ctx: &Ctx, seq: u32, moved: &dyn Fn(usize), take: impl FnOnce(&mut dyn Read) -> Res<()>) -> Res<()> {
        let mut r = self.send(ctx, "GET", &format!("/api/files?seq={seq}"), "", Body::None)?;
        if r.status != 200 {
            files_reply(&mut r)?;
        }
        take(&mut Counted { r: &mut r, moved })
    }
}

pub struct Counted<'a> {
    pub r: &'a mut dyn Read,
    pub moved: &'a dyn Fn(usize),
}

impl Read for Counted<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.r.read(b)?;
        (self.moved)(n);
        Ok(n)
    }
}
