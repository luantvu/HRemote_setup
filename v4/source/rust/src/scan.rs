//! Quét giấy tờ bằng điện thoại.
//!
//! Nhận diện, nắn phẳng, làm sạch và nhận dạng chữ đều chạy ngay trên điện thoại (thư mục
//! scan/); ảnh không đi đâu ngoài máy đích. Máy đích chỉ giữ nơi lưu, ghép các trang thành
//! PDF rồi ghi vào đó.

use crate::attach::win_name;
use crate::base::*;
use crate::files::{create_new, not_saved, partial};
use crate::http::{Limited, Multipart, Req, Resp};
use crate::pdf::{Pdf, ScanWord};
use crate::picture;
use crate::server::{Server, MAX_PHOTO, VERSION};
use chrono::{DateTime, FixedOffset, Local};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const SCAN_MAX_PAGES: usize = 300;
const SCAN_MAX_BODY: u64 = 600 << 20;
const SCAN_RECENT: usize = 6; // số nơi lưu gần đây còn nhớ
const SCAN_KEPT: usize = 500;

macro_rules! scan_files {
    ($($n:literal),* $(,)?) => { &[$(($n, include_bytes!(concat!("../../scan/", $n)) as &[u8])),*] };
}

static FILES: &[(&str, &[u8])] = scan_files![
    "LICENSES.md", "blank.ttf", "core.mjs", "corner.bin", "corner.wasm", "ort.mjs", "ort.wasm.gz", "page.onnx",
    "read-core.js.gz", "read-worker.js", "read.js", "scan.html", "scan.mjs", "vie.traineddata.gz", "worker.mjs",
];

/// Gửi trang quét và các tệp của nó. Tệp có ?v=phiên bản được trình duyệt giữ lại, vì phần
/// nhận diện nặng khoảng 12 MB.
pub fn scan_page(r: &mut Req, w: &mut Resp) {
    let name = match r.path.strip_prefix("/scan/").unwrap_or("") {
        "" => "scan.html",
        n => n,
    };
    let find = |n: &str| FILES.iter().find(|f| f.0 == n).map(|f| f.1);
    let data = match find(name) {
        Some(d) => d,
        None => {
            let Some(d) = find(&format!("{name}.gz")) else { return w.error(404, "404 page not found") };
            w.set("Content-Encoding", "gzip"); // mọi trình duyệt dùng được trang này đều nhận gzip
            d
        }
    };
    let kind = match ext_of(name) {
        ".html" => "text/html; charset=utf-8",
        ".js" | ".mjs" => "text/javascript; charset=utf-8",
        ".wasm" => "application/wasm",
        _ => "application/octet-stream",
    };
    w.set("Content-Security-Policy", "default-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; style-src 'unsafe-inline'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; worker-src 'self'; frame-ancestors 'none'");
    if r.q("v") == VERSION {
        w.set("Cache-Control", "private, max-age=31536000, immutable");
    }
    if name == "scan.html" {
        w.bytes(kind, String::from_utf8_lossy(data).replace("{{version}}", VERSION).as_bytes());
    } else {
        w.bytes(kind, data);
    }
}

/// Lựa chọn của phần quét, dùng chung cho mọi điện thoại đã ghép.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScanPrefs {
    pub folder: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub images: bool, // mỗi trang một ảnh JPEG thay cho một tệp PDF
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_text: bool, // không nhận dạng chữ
}

pub struct Scans {
    path: PathBuf,
    pub home: String, // nơi lưu khi chưa chọn
    pub m: Mutex<Book>,
}

pub struct Book {
    pub v: ScanPrefs,
    done: HashMap<String, String>, // lần lưu đã xong, để gửi lại không tạo tệp thứ hai
    last: VecDeque<String>,
    busy: HashSet<String>,
    kept: Vec<ScanSaved>, // cũ trước mới sau, giữ qua các lần chạy
}

/// Tệp mà một lần lưu tạo ra, để điện thoại lấy lại hay cập nhật đúng tệp đó.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSaved {
    pub id: String,
    pub files: Vec<ScanFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanFile {
    pub path: PathBuf,
    pub size: u64,
    #[serde(rename = "mod")]
    pub modified: DateTime<FixedOffset>,
}

impl ScanFile {
    fn of(path: &Path) -> Option<ScanFile> {
        let st = fs::metadata(path).ok().filter(|m| m.is_file())?;
        Some(ScanFile { path: path.into(), size: st.len(), modified: DateTime::<Local>::from(st.modified().ok()?).fixed_offset() })
    }
    /// Tệp trên máy vẫn đúng như lúc HRemote ghi ra.
    fn same(&self) -> bool {
        ScanFile::of(&self.path).is_some_and(|f| f.size == self.size && f.modified == self.modified)
    }
}

impl Scans {
    pub fn load(dir: &Path) -> Scans {
        let home = crate::sys::scan_home(dir).join("Quét HRemote").to_string_lossy().into_owned();
        let s = Scans {
            path: dir.join("scan.json"),
            home: home.clone(),
            m: Mutex::new(Book { v: ScanPrefs::default(), done: HashMap::new(), last: VecDeque::new(), busy: HashSet::new(), kept: vec![] }),
        };
        {
            let mut m = s.m.lock();
            if let Ok(b) = fs::read(&s.path) {
                match serde_json::from_slice(&b) {
                    Ok(v) => m.v = v,
                    Err(e) => log!("đọc cài đặt quét: {e}"),
                }
            }
            if m.v.folder.is_empty() {
                m.v.folder = home;
            }
            if let Ok(b) = fs::read(s.kept_path()) {
                match serde_json::from_slice::<Option<Vec<ScanSaved>>>(&b) {
                    Ok(v) => m.kept = v.unwrap_or_default(),
                    Err(e) => log!("đọc danh sách bản quét: {e}"),
                }
            }
        }
        s
    }

    fn kept_path(&self) -> PathBuf {
        self.path.with_file_name("scan-saved.json")
    }

    /// Ghi lại các tệp của một lần lưu, thay cho lần lưu old nếu có.
    fn remember(&self, id: &str, old: &str, files: &[PathBuf]) {
        let Some(files) = files.iter().map(|p| ScanFile::of(p)).collect::<Option<Vec<_>>>() else { return };
        let mut m = self.m.lock();
        m.kept.retain(|x| x.id != id && x.id != old);
        m.kept.push(ScanSaved { id: id.into(), files });
        let extra = m.kept.len().saturating_sub(SCAN_KEPT);
        m.kept.drain(..extra);
        if let Err(e) = write_whole(&self.kept_path(), &serde_json::to_vec(&m.kept).unwrap_or_default()) {
            log!("ghi danh sách bản quét: {e}");
        }
    }

    fn saved(&self, id: &str) -> Option<ScanSaved> {
        self.m.lock().kept.iter().find(|x| x.id == id).cloned()
    }

    pub fn get(&self) -> ScanPrefs {
        self.m.lock().v.clone()
    }

    pub fn set(&self, mut v: ScanPrefs) -> Res<()> {
        let mut m = self.m.lock();
        let mut all = vec![];
        if v.folder != m.v.folder {
            all.extend([v.folder.clone(), m.v.folder.clone()]);
        }
        all.extend(m.v.recent.iter().cloned());
        v.recent = vec![];
        for p in all {
            if v.recent.len() < SCAN_RECENT && !v.recent.iter().any(|x| x.to_lowercase() == p.to_lowercase()) {
                v.recent.push(p);
            }
        }
        write_whole(&self.path, &serde_json::to_vec_pretty(&v)?)?;
        m.v = v;
        Ok(())
    }

    /// Lần lưu này đã xong (có đường dẫn), còn đang chạy (chuỗi rỗng), hay mới (None).
    fn begin(&self, id: &str) -> Option<String> {
        let mut m = self.m.lock();
        if let Some(at) = m.done.get(id) {
            return Some(at.clone());
        }
        if !m.busy.insert(id.into()) {
            return Some(String::new());
        }
        None
    }

    fn finish(&self, id: &str, at: &str) {
        let mut m = self.m.lock();
        m.busy.remove(id);
        if at.is_empty() {
            return;
        }
        m.done.insert(id.into(), at.into());
        m.last.push_back(id.into());
        if m.last.len() > 50 {
            if let Some(old) = m.last.pop_front() {
                m.done.remove(&old);
            }
        }
    }
}

pub fn is_folder(dir: &Path) -> bool {
    fs::metadata(dir).is_ok_and(|m| m.is_dir())
}

fn temp_in(dir: &Path) -> io::Result<(File, PathBuf)> {
    for _ in 0..20 {
        let at = dir.join(format!(".hremote-{}.tmp", random_hex(6)));
        match create_new(&at) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            r => return r.map(|f| (f, at)),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Thử ghi thật, vì quyền trên ổ mạng và thư mục hệ thống không đoán được từ tên.
fn can_save(dir: &Path) -> Res<()> {
    if !dir.is_absolute() {
        return Err(err("Đường dẫn thư mục chưa đầy đủ"));
    }
    if !is_folder(dir) {
        return Err(err("Không mở được thư mục này. Ổ đĩa hoặc ổ mạng có thể đang ngắt."));
    }
    let (f, at) = temp_in(dir).map_err(|_| err("Windows không cho ghi vào thư mục này. Hãy chọn thư mục khác."))?;
    drop(f);
    let _ = fs::remove_file(at);
    Ok(())
}

/// Bỏ các mục "." và "..", đổi dấu ngăn cách theo hệ điều hành.
fn clean_path(p: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in Path::new(p).components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

#[derive(Serialize)]
pub struct FolderItem {
    pub name: String,
    pub path: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScanMeta {
    id: String,
    name: String,
    images: Option<bool>, // không có thì theo cài đặt
    replace: String,      // mã lần lưu cũ cần cập nhật
    pages: Vec<ScanPageMeta>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ScanPageMeta {
    paper: String,
    shot: String, // cách chụp, cỡ ảnh gốc và kiểu ảnh, để tìm lỗi khi trang kém nét
    words: Vec<WordMeta>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WordMeta {
    t: String,
    b: [f64; 4],
}

impl ScanMeta {
    /// Tả trang đầu, chỉ còn chữ thường, số và dấu cách để đặt thẳng vào PDF và nhật ký.
    fn shot(&self) -> String {
        let s = self.pages.first().map_or("", |p| &p.shot);
        s.chars().filter(|c| matches!(c, 'a'..='z' | '0'..='9' | ' ')).take(60).collect()
    }
}

fn scan_id(s: &str) -> bool {
    (16..=32).contains(&s.len()) && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

impl Server {
    /// Trả lại PDF vừa lưu để điện thoại cất vào ứng dụng Tệp. Chỉ gửi tệp do chính phần
    /// quét tạo ra và chưa ai sửa, không nhận đường dẫn từ điện thoại.
    pub fn scan_pdf(&self, r: &mut Req, w: &mut Resp) {
        let v = self.scans.saved(r.q("id")).filter(|v| v.files.len() == 1);
        let f = v.map(|mut v| v.files.remove(0)).filter(|f| f.path.extension().is_some_and(|e| e == "pdf") && f.same());
        let Some(f) = f else { return w.error(404, "Không còn tệp này trên máy đích") };
        match File::open(&f.path) {
            Err(_) => w.error(409, "Không mở được tệp trên máy đích"),
            Ok(mut f) => {
                w.set("Content-Type", "application/pdf");
                let _ = io::copy(&mut f, w);
            }
        }
    }

    pub fn scan_setup(&self, _: &mut Req, w: &mut Resp) {
        let v = self.scans.get();
        w.json(&serde_json::json!({
            "folder": v.folder, "recent": v.recent, "images": v.images, "text": !v.no_text,
            "ready": v.folder == self.scans.home || is_folder(Path::new(&v.folder)),
        }));
    }

    pub fn change_scan(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            folder: Option<String>,
            images: Option<bool>,
            text: Option<bool>,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let mut v = self.scans.get();
        if let Some(f) = i.folder {
            let dir = clean_path(&f);
            v.folder = dir.to_string_lossy().into_owned();
            if v.folder != self.scans.home {
                if let Err(e) = can_save(&dir) {
                    return w.conflict(&e);
                }
            }
        }
        v.images = i.images.unwrap_or(v.images);
        v.no_text = i.text.map_or(v.no_text, |t| !t);
        if let Err(e) = self.scans.set(v) {
            return w.fail("lưu cài đặt quét", &e);
        }
        self.scan_setup(r, w);
    }

    /// Liệt kê thư mục con để chọn nơi lưu từ điện thoại.
    pub fn scan_folders(&self, r: &mut Req, w: &mut Resp) {
        if r.q("path").is_empty() {
            return w.json(&serde_json::json!({ "path": "", "parent": "", "list": crate::sys::scan_roots() }));
        }
        let at = clean_path(r.q("path"));
        if !at.is_absolute() {
            return w.error(400, "Đường dẫn thư mục chưa đầy đủ");
        }
        let Ok(dir) = fs::read_dir(&at) else { return w.error(409, "Không mở được thư mục này") };
        let mut list: Vec<FolderItem> = dir
            .flatten()
            .filter(|e| !crate::sys::hidden_folder(e) && e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink() && is_folder(&e.path())))
            .map(|e| FolderItem { name: e.file_name().to_string_lossy().into_owned(), path: e.path().to_string_lossy().into_owned() })
            .collect();
        list.sort_by_key(|f| f.name.to_lowercase());
        let up = at.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        w.json(&serde_json::json!({ "path": at.to_string_lossy(), "parent": up, "list": list }));
    }

    pub fn new_scan_folder(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            path: String,
            name: String,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let up = clean_path(&i.path);
        if !up.is_absolute() || i.name.trim().is_empty() {
            return w.error(400, "Hãy đặt tên cho thư mục");
        }
        let name = win_name(&i.name);
        let dir = up.join(&name);
        if let Err(e) = fs::create_dir(&dir) {
            // có sẵn thì dùng luôn
            if e.kind() != ErrorKind::AlreadyExists || !is_folder(&dir) {
                return w.error(409, "Không tạo được thư mục ở đây");
            }
        }
        w.json(&FolderItem { name, path: dir.to_string_lossy().into_owned() });
    }

    /// Nhận phần "meta" rồi từng ảnh JPEG theo đúng thứ tự trang, ghi thẳng vào nơi lưu.
    /// Tệp chỉ mang tên thật khi đã đủ, và không bao giờ đè tệp cũ.
    pub fn save_scan(&self, r: &mut Req, w: &mut Resp) {
        let kind = r.header("Content-Type").to_string();
        let mut body = Limited::new(&mut *r, SCAN_MAX_BODY);
        let Some(mut parts) = Multipart::new(&kind, &mut body) else { return w.error(400, "Không đọc được trang gửi sang") };
        let mut meta = None;
        if let Ok(Some(p)) = parts.next_part() {
            let mut b = vec![];
            if p.name == "meta" && parts.by_ref().take(64 << 20).read_to_end(&mut b).is_ok() {
                meta = crate::http::read_json::<ScanMeta>(&b).ok();
            }
        }
        let Some(meta) = meta.filter(|m| scan_id(&m.id) && !m.pages.is_empty() && m.pages.len() <= SCAN_MAX_PAGES) else {
            return w.error(400, "Dữ liệu trang quét không hợp lệ");
        };
        match self.scans.begin(&meta.id) {
            None => {}
            Some(at) if at.is_empty() => return w.error(409, "Lần lưu trước còn đang chạy, hãy chờ một chút"),
            Some(at) => {
                let _ = io::copy(&mut body, &mut io::sink());
                return w.json(&serde_json::json!({ "path": at }));
            }
        }
        let made = self.write_scan(&meta, &mut parts);
        let at = made.as_ref().ok().and_then(|f| f.first()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if let Ok(files) = &made {
            self.scans.remember(&meta.id, &meta.replace, files);
        }
        self.scans.finish(&meta.id, &at);
        match made {
            Err(e) => {
                log!("lưu trang quét: {e}");
                w.conflict(&e);
            }
            Ok(_) => {
                log!("đã lưu {} trang quét ({})", meta.pages.len(), meta.shot());
                w.json(&serde_json::json!({ "path": at }));
            }
        }
    }

    fn write_scan<R: Read>(&self, meta: &ScanMeta, parts: &mut Multipart<R>) -> Res<Vec<PathBuf>> {
        let v = self.scans.get();
        let images = meta.images.unwrap_or(v.images);
        let mut folder = PathBuf::from(&v.folder);
        let mut old = ScanSaved::default();
        if !meta.replace.is_empty() {
            old = self
                .scans
                .saved(&meta.replace)
                .filter(|o| !o.files.is_empty() && o.files.iter().all(ScanFile::same))
                .ok_or_else(|| err("Tệp cũ trên máy đích đã bị sửa, dời hoặc xóa. Hãy chọn Lưu thành tệp mới."))?;
            folder = old.files[0].path.parent().unwrap_or(Path::new("")).into();
        }
        if folder == Path::new(&self.scans.home) {
            fs::create_dir_all(&folder).map_err(|_| err("Không tạo được thư mục lưu. Hãy chọn nơi lưu khác."))?;
        }
        can_save(&folder)?;
        let name = if meta.name.trim().is_empty() {
            Local::now().format("Quét %Y-%m-%d %H.%M.%S").to_string()
        } else {
            win_name(&meta.name)
        };
        // Ghi đủ vào tệp tạm rồi mới đụng tới tên thật và tệp cũ.
        let mut temps = Temps(vec![]);
        if images {
            for i in 0..meta.pages.len() {
                let (b, ..) = next_page(parts, i)?;
                let mut f = temps.open(&folder)?;
                f.write_all(&b).map_err(not_saved)?;
            }
        } else {
            let mut doc = Pdf::new(BufWriter::new(temps.open(&folder)?));
            doc.shot = meta.shot();
            for (i, p) in meta.pages.iter().enumerate() {
                let (b, w, h) = next_page(parts, i)?;
                let words: Vec<ScanWord> = p
                    .words
                    .iter()
                    .map(|x| ScanWord { t: x.t.clone(), x: x.b[0], y: x.b[1], w: x.b[2] - x.b[0], h: x.b[3] - x.b[1] })
                    .collect();
                doc.page(&b, w, h, picture::jpeg_parts(&b), &p.paper, &words);
            }
            doc.close().map_err(not_saved)?;
        }
        // Cất tệp cũ sang tên tạm: hỏng giữa chừng thì trả lại nguyên chỗ, xong hết mới xóa.
        let mut swap = Swap { aside: vec![], made: vec![], done: false };
        for f in &old.files {
            let base = f.path.file_name().unwrap_or_default().to_string_lossy();
            let hid = folder.join(format!(".hremote-old-{base}"));
            fs::rename(&f.path, &hid).map_err(|_| err("Tệp cũ đang mở trên máy đích. Hãy đóng nó, hoặc chọn Lưu thành tệp mới."))?;
            swap.aside.push((f.path.clone(), hid));
        }
        let ext = if images { ".jpg" } else { ".pdf" };
        for (i, p) in temps.0.iter().enumerate() {
            let n = if temps.0.len() > 1 { format!("{name} - trang {}", i + 1) } else { name.clone() };
            swap.made.push(claim_name(p, &folder, &n, ext)?);
        }
        swap.done = true;
        Ok(std::mem::take(&mut swap.made))
    }
}

fn next_page<R: Read>(parts: &mut Multipart<R>, i: usize) -> Res<(Vec<u8>, u32, u32)> {
    parts.next_part().ok().flatten().ok_or_else(partial)?;
    let mut b = vec![];
    parts.by_ref().take(MAX_PHOTO as u64 + 1).read_to_end(&mut b).map_err(|_| partial())?;
    match picture::look(&b) {
        Some((image::ImageFormat::Jpeg, w, h)) if b.len() <= MAX_PHOTO && w > 0 && h > 0 => Ok((b, w, h)),
        _ => Err(err(format!("Trang {} bị hỏng, hãy chụp lại", i + 1))),
    }
}

/// Các tệp tạm, tự xóa khi xong; tệp đã đổi tên thì không còn gì để xóa.
struct Temps(Vec<PathBuf>);

impl Temps {
    fn open(&mut self, dir: &Path) -> Res<File> {
        let (f, at) = temp_in(dir).map_err(|_| err("Không ghi được vào nơi lưu"))?;
        self.0.push(at);
        Ok(f)
    }
}

impl Drop for Temps {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

/// Thay tệp cũ bằng tệp mới, thiếu trang thì bỏ cả bộ và trả lại tệp cũ.
struct Swap {
    aside: Vec<(PathBuf, PathBuf)>,
    made: Vec<PathBuf>,
    done: bool,
}

impl Drop for Swap {
    fn drop(&mut self) {
        if !self.done {
            for p in &self.made {
                let _ = fs::remove_file(p);
            }
        }
        for (p, hid) in &self.aside {
            if self.done {
                let _ = fs::remove_file(hid);
            } else if let Err(e) = fs::rename(hid, p) {
                log!("trả lại bản quét cũ: {e}");
            }
        }
    }
}

/// Đặt tên thật cho tệp đã ghi xong, thêm số khi trùng tên.
fn claim_name(tmp: &Path, dir: &Path, name: &str, ext: &str) -> Res<PathBuf> {
    for i in 1..1000 {
        let at = dir.join(if i > 1 { format!("{name} ({i}){ext}") } else { format!("{name}{ext}") });
        // Giữ chỗ trước bằng create_new: đổi tên trên Windows và Linux đều đè tệp có sẵn.
        match create_new(&at) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(not_saved(e)),
            Ok(f) => drop(f),
        }
        if let Err(e) = fs::rename(tmp, &at) {
            let _ = fs::remove_file(&at);
            return Err(not_saved(e));
        }
        return Ok(at);
    }
    Err(err("Có quá nhiều tệp trùng tên"))
}
