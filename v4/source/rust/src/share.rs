//! Ảnh gửi từ ứng dụng Phím tắt của iPhone.
//!
//! Phím tắt không có khóa ghép của trang web, nên mỗi lần bấm nút Ảnh trang tạo một mã
//! dùng một lần, đăng ký ở đây rồi đưa cho phím tắt. Mã tự hết hạn và mất hiệu lực khi
//! thiết bị bị gỡ. Ảnh chỉ nằm chờ; trang lấy về, xoay, đổi sang JPEG rồi mới dán như khi
//! chọn ảnh ngay trong trang.

use crate::base::*;
use crate::files::{create_new, not_saved, partial, size_text};
use crate::http::{Limited, Req, Resp};
use crate::server::{device_key, Server, MAX_PHOTO};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SHARE_LIFE: Duration = Duration::from_secs(600);
pub const SHARE_MAX: usize = 50; // số ảnh trong một lần gửi
const SHARE_TOTAL: u64 = 500 << 20; // tổng dung lượng một lần gửi

fn is_ticket(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Wait,
    Receive,
    Ready,
}

pub struct Share {
    key: String, // khóa của thiết bị đã tạo mã
    pub born: Instant,
    state: State,
    fault: String, // lý do lần gửi trước không được
    dir: Option<PathBuf>,
    files: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Shares {
    pub list: HashMap<String, Share>,
}

impl Shares {
    /// Mã còn hạn.
    fn find(&mut self, ticket: &str) -> Option<&mut Share> {
        let old: Vec<String> =
            self.list.iter().filter(|(_, x)| x.state != State::Receive && x.born.elapsed() > SHARE_LIFE).map(|(t, _)| t.clone()).collect();
        for t in old {
            self.forget(&t);
        }
        self.list.get_mut(ticket)
    }

    fn forget(&mut self, ticket: &str) {
        if let Some(d) = self.list.remove(ticket).and_then(|x| x.dir) {
            let _ = fs::remove_dir_all(d);
        }
    }

    /// Lần gửi do chính thiết bị đang hỏi tạo ra.
    fn mine(&mut self, r: &Req, ticket: &str) -> Option<&mut Share> {
        self.find(ticket).filter(|x| x.key == device_key(r))
    }
}

/// Yêu cầu của ứng dụng Phím tắt: không có Origin như trang web, chỉ được vào đúng đường
/// này và phải có mã.
pub fn from_shortcut(r: &Req) -> bool {
    r.method == "POST" && r.path == "/api/share/photos" && r.header("Origin").is_empty()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Ticket {
    ticket: String,
}

impl Server {
    pub fn new_share(&self, r: &mut Req, w: &mut Resp) {
        let Some(i) = r.json::<Ticket>(w) else { return };
        if !is_ticket(&i.ticket) {
            return w.error(400, "Mã gửi không hợp lệ");
        }
        let key = device_key(r).to_string();
        let mut l = self.shares.lock();
        if l.find(&i.ticket).is_some() {
            return w.error(409, "Mã gửi đã dùng");
        }
        // Mỗi thiết bị chỉ có một lần gửi đang chờ.
        let mine: Vec<String> = l.list.iter().filter(|(_, x)| x.key == key && x.state != State::Receive).map(|(t, _)| t.clone()).collect();
        for t in mine {
            l.forget(&t);
        }
        if l.list.len() >= 8 {
            return w.error(429, "Đang có quá nhiều lần gửi");
        }
        l.list.insert(i.ticket, Share { key, born: Instant::now(), state: State::Wait, fault: String::new(), dir: None, files: vec![] });
        w.no_content();
    }

    pub fn take_share(&self, r: &mut Req, w: &mut Resp) {
        let ticket = r.q("t").to_string();
        let ok = match self.shares.lock().find(&ticket) {
            Some(x) if x.state == State::Wait && (self.core_key.is_some() || self.devices.valid(&x.key)) => {
                x.state = State::Receive;
                true
            }
            _ => false,
        };
        if !ok {
            return w.error(403, "Mã gửi đã hết hạn. Bấm lại nút Ảnh trong HRemote.");
        }
        let size = r.length().unwrap_or(0) as i64;
        let got = self.unpack_share(Limited::new(&mut *r, SHARE_TOTAL), size);
        let mut l = self.shares.lock();
        let Some(x) = l.list.get_mut(&ticket) else { return };
        match got {
            Err(e) => {
                x.state = State::Wait;
                x.fault = e.text.clone();
                log!("ảnh từ Phím tắt: {e}");
                w.error(400, &e.text);
            }
            Ok((dir, files)) => {
                let n = files.len();
                *x = Share { state: State::Ready, fault: String::new(), dir: Some(dir), files, born: Instant::now(), key: std::mem::take(&mut x.key) };
                log!("nhận {n} ảnh từ Phím tắt");
                w.text(&format!("Đã nhận {n} ảnh. Quay lại HRemote để dán."));
            }
        }
    }

    /// Nhận một ảnh trần hoặc một tệp ZIP chứa nhiều ảnh.
    fn unpack_share(&self, body: impl Read, size: i64) -> Res<(PathBuf, Vec<PathBuf>)> {
        self.stash().room(size.saturating_mul(2))?;
        let dir = self.stash().make()?;
        let r = photos_into(&dir, body);
        if r.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        r.map(|files| (dir, files))
    }

    pub fn share_state(&self, r: &mut Req, w: &mut Resp) {
        let ticket = r.q("t").to_string();
        let mut l = self.shares.lock();
        let mut out = serde_json::json!({ "state": "gone", "count": 0 });
        if let Some(x) = l.mine(r, &ticket) {
            out["state"] = match x.state {
                State::Wait => "wait",
                State::Receive => "receive",
                State::Ready => "ready",
            }
            .into();
            out["count"] = x.files.len().into();
            if !x.fault.is_empty() {
                out["fault"] = x.fault.clone().into();
            }
        }
        w.json(&out);
    }

    pub fn share_photo(&self, r: &mut Req, w: &mut Resp) {
        let n: Option<usize> = r.q("n").parse().ok();
        let ticket = r.q("t").to_string();
        let f = {
            let mut l = self.shares.lock();
            let x = l.mine(r, &ticket).filter(|x| x.state == State::Ready);
            x.and_then(|x| File::open(x.files.get(n?)?).ok())
        };
        let Some(f) = f else { return w.error(404, "Không còn ảnh này") };
        let mut f = BufReader::with_capacity(64 << 10, f);
        let kind = photo_kind(f.fill_buf().unwrap_or(&[]));
        w.set("Content-Type", kind);
        let _ = io::copy(&mut f, w);
    }

    pub fn end_share(&self, r: &mut Req, w: &mut Resp) {
        let Some(i) = r.json::<Ticket>(w) else { return };
        let mut l = self.shares.lock();
        if l.mine(r, &i.ticket).is_some_and(|x| x.state != State::Receive) {
            l.forget(&i.ticket);
        }
        w.no_content();
    }
}

fn photo_kind(b: &[u8]) -> &'static str {
    let at = |i: usize, s: &[u8]| b.get(i..i + s.len()) == Some(s);
    if at(4, b"ftyp") {
        "image/heic" // ảnh của iPhone
    } else if at(0, &[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if at(0, b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        "image/gif"
    } else if at(0, b"RIFF") && at(8, b"WEBPVP") {
        "image/webp"
    } else if at(0, b"BM") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

fn no_photo() -> Error {
    err("Phím tắt không gửi ảnh nào. Kiểm tra lại các bước trong phím tắt.")
}

fn photos_into(dir: &Path, body: impl Read) -> Res<Vec<PathBuf>> {
    let mut files = vec![];
    let mut total = 0;
    let mut put = |from: &mut dyn Read| -> Res<()> {
        if files.len() == SHARE_MAX {
            return Err(err(format!("Mỗi lần gửi tối đa {SHARE_MAX} ảnh")));
        }
        let at = dir.join(files.len().to_string());
        total += write_some(&at, from, MAX_PHOTO as u64)?;
        if total > SHARE_TOTAL {
            return Err(err("Các ảnh cộng lại quá lớn"));
        }
        files.push(at);
        Ok(())
    };
    let mut body = body;
    let mut head = vec![];
    if body.by_ref().take(4).read_to_end(&mut head).is_err() {
        return Err(partial());
    }
    if head.is_empty() {
        return Err(no_photo());
    }
    let zipped = head == b"PK\x03\x04";
    let mut body = io::Cursor::new(head).chain(body);
    if zipped {
        let at = dir.join("zip");
        write_some(&at, &mut body, SHARE_TOTAL)?;
        let mut z = zip::ZipArchive::new(BufReader::new(File::open(&at)?)).map_err(|_| partial())?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|_| partial())?;
            let name = f.name().to_string();
            // macOS và iOS kèm thêm tệp phụ có tên bắt đầu bằng dấu chấm.
            if f.is_dir() || name.starts_with("__MACOSX/") || name.rsplit(['/', '\\']).next().is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            put(&mut f)?;
        }
    } else {
        put(&mut body)?;
    }
    if files.is_empty() {
        return Err(no_photo());
    }
    Ok(files)
}

/// Ghi tối đa limit byte ra tệp mới, dài hơn thì báo lỗi.
fn write_some(at: &Path, from: &mut dyn Read, limit: u64) -> Res<u64> {
    let mut f = create_new(at).map_err(not_saved)?;
    let n = io::copy(&mut from.take(limit + 1), &mut f).map_err(|_| partial())?;
    f.flush().map_err(|_| partial())?;
    if n > limit {
        return Err(err(format!("Ảnh lớn hơn {}", size_text(limit as i64))));
    }
    Ok(n)
}
