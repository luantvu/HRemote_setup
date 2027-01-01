//! Cài bản mới. Chỉ bản được ký bằng khóa của dự án mới được cài, nên một tệp lạ đặt
//! tên HRemote.zip trong thư mục Tải xuống không chạy được.

use crate::account::Info;
use crate::base::*;
use crate::http::{Req, Resp};
use crate::net::Client;
use crate::online::{News, NEWS_INSTALL};
use crate::server::{Server, POLL_MAX, VERSION};
use base64::prelude::*;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

const UPDATE_KEY: &str = "QYiNyVL0Vb01vLNzMoL2dd5Qj3sQ2YKbZ2pjwkcFNqg=";
pub const MAX_UPDATE: usize = 60 << 20;

pub fn update_key() -> VerifyingKey {
    let b = BASE64_STANDARD.decode(UPDATE_KEY).expect("khóa cập nhật");
    VerifyingKey::from_bytes(&b.try_into().expect("khóa cập nhật")).expect("khóa cập nhật")
}

/// So hai phiên bản dạng 2.10 theo từng số.
pub fn newer(a: &str, b: &str) -> bool {
    let nums = |s: &str| s.split('.').map(|x| x.parse::<i64>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut x, mut y) = (nums(a), nums(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Signed {
    pub version: String,
    pub sig: String, // base64
}

/// Nội dung được ký: tên, phiên bản và mã băm của tệp chạy.
pub fn signed_text(ver: &str, exe: &[u8]) -> String {
    format!("HRemote\n{ver}\n{}", hex(&Sha256::digest(exe)))
}

/// Lấy chương trình trong tệp ZIP và kiểm tra chữ ký.
pub fn open_update(data: &[u8], key: &VerifyingKey) -> Res<(Vec<u8>, String)> {
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| err("tệp không phải ZIP hoặc tải chưa xong"))?;
    let mut read = |name: &str| -> Option<Vec<u8>> {
        let f = z.by_name(name).ok().filter(|f| f.size() <= MAX_UPDATE as u64)?;
        let mut b = vec![];
        f.take(MAX_UPDATE as u64).read_to_end(&mut b).ok()?;
        Some(b)
    };
    let foreign = || err("đây không phải bản cập nhật HRemote");
    let exe = read("HRemote.exe").filter(|b| !b.is_empty()).ok_or_else(foreign)?;
    let s: Signed = read("HRemote.sig").and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(foreign)?;
    let good = BASE64_STANDARD
        .decode(&s.sig)
        .ok()
        .and_then(|b| Signature::from_slice(&b).ok())
        .is_some_and(|sig| key.verify_strict(signed_text(&s.version, &exe).as_bytes(), &sig).is_ok());
    if !good {
        return Err(err("chữ ký của bản cập nhật không đúng"));
    }
    Ok((exe, s.version))
}

/// Tên tệp cạnh tệp chạy: HRemote-new.exe, HRemote-old.exe.
pub fn sibling(exe: &Path, tag: &str) -> PathBuf {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy();
    let ext = exe.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    exe.with_file_name(format!("{stem}-{tag}{ext}"))
}

/// Các tham số người dùng đã đặt, giữ cho lần chạy sau.
pub static KEEP: OnceLock<Vec<String>> = OnceLock::new();

pub fn keep_flags() -> Vec<String> {
    KEEP.get().cloned().unwrap_or_default()
}

pub fn updating() -> Error {
    Error::of(Kind::Updating, "đang cập nhật, hãy chờ một phút")
}

fn healthy(base: &str, ver: &str) -> bool {
    Client::limit(secs(3))
        .get(&Ctx::new(), &format!("{base}/api/health"))
        .is_ok_and(|mut r| r.status == 200 && r.json::<Info>(4096).is_ok_and(|v| v.version == ver))
}

/// Phiên bản HRemote đang giữ cổng, nếu có.
pub fn running(base: &str) -> Option<String> {
    let mut r = Client::limit(secs(2)).get(&Ctx::new(), &format!("{base}/api/info")).ok()?;
    r.json::<Info>(4096).ok().filter(|v| v.app == "hremote").map(|v| v.version)
}

/// Chạy từ tệp của bản cũ: mở bản mới, theo dõi, và trả bản cũ về nếu bản mới không lên
/// hoặc hỏng trong những giây đầu.
pub fn watch(base: &str, ver: &str, exe: &str, data: &Path, shown: bool) -> Res<()> {
    let own = std::env::current_exe()?;
    journal_append(&data.join("hremote.log"));
    let mut args = keep_flags();
    if !shown {
        args.push("-hidden".into()); // cửa sổ đang mở thì bản mới mở lại, không để nó tự biến mất
    }
    let mut exe = PathBuf::from(exe);
    if let Ok(mut c) = Command::new(&exe).args(&args).spawn() {
        let (mut good, mut bad) = (0, 0);
        for _ in 0..40 {
            if good >= 12 || bad >= 8 {
                break;
            }
            std::thread::sleep(secs(1));
            if healthy(base, ver) {
                good += 1;
            } else if good > 0 {
                break; // đã lên rồi lại hỏng
            } else if running(base).as_deref() == Some(ver) {
                bad += 1; // đã mở nhưng không làm việc được
            }
        }
        if good >= 12 {
            log!("bản {ver} chạy tốt");
            let _ = std::fs::remove_file(data.join("update-skip.txt"));
            return Ok(());
        }
        let _ = c.kill();
        let _ = c.wait();
    }
    log!("bản {ver} không chạy được, quay về {VERSION}");
    let _ = std::fs::write(data.join("update-skip.txt"), ver);
    let _ = std::fs::write(
        data.join("update-note.txt"),
        format!("Bản {ver} không chạy được trên máy này. HRemote đã quay về bản {VERSION}."),
    );
    let mut back = Ok(());
    for _ in 0..20 {
        // Windows giữ tệp thêm một lúc sau khi tiến trình dừng.
        let _ = std::fs::remove_file(&exe);
        back = std::fs::rename(&own, &exe);
        if back.is_ok() {
            break;
        }
        std::thread::sleep(ms(250));
    }
    if let Err(e) = back {
        log!("trả lại bản cũ: {e}");
        exe = own;
    }
    if running(base).is_some() {
        return Ok(()); // bản cũ chưa hề dừng
    }
    Command::new(exe).args(&args).spawn()?;
    Ok(())
}

impl Server {
    pub fn skip_file(&self) -> PathBuf {
        self.data_dir.join("update-skip.txt")
    }

    /// Thay tệp đang chạy bằng bản mới rồi giao cho tiến trình trông chừng. Windows cho
    /// đổi tên tệp đang chạy, nên bản này vẫn phục vụ tới khi bản mới lên.
    pub fn install(&self, data: &[u8]) -> Res<()> {
        let (exe, ver) = open_update(data, &update_key())?;
        if !newer(&ver, VERSION) {
            return Err(err(format!("máy đích đang chạy bản {VERSION}, không cũ hơn bản {ver} này")));
        }
        let mut last = self.updating.lock();
        if last.is_some_and(|t: Instant| t.elapsed() < secs(90)) {
            return Err(updating());
        }
        let path = std::env::current_exe()?;
        self.up.set(News { stage: NEWS_INSTALL.into(), version: ver.clone(), ..News::default() });
        if self.watching() > 0 || self.open.load(Ordering::SeqCst) {
            std::thread::sleep(POLL_MAX + ms(500)); // để mọi nơi đang xem kịp hiện tin này
        }
        let (fresh, old) = (sibling(&path, "new"), sibling(&path, "old"));
        std::fs::write(&fresh, exe).map_err(|e| err(format!("không ghi được vào thư mục HRemote: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o700));
        }
        let _ = std::fs::remove_file(&old);
        if let Err(e) = std::fs::rename(&path, &old) {
            let _ = std::fs::remove_file(&fresh);
            return Err(err(format!("không thay được tệp đang chạy: {e}")));
        }
        if let Err(e) = std::fs::rename(&fresh, &path) {
            let _ = std::fs::rename(&old, &path);
            return Err(err(format!("không đặt được bản mới: {e}")));
        }
        let mut c = Command::new(&old);
        c.args(["-watch", &ver, "-exe"]).arg(&path).args(keep_flags());
        if self.open.load(Ordering::SeqCst) {
            c.arg("-shown");
        }
        if let Err(e) = c.spawn() {
            let _ = std::fs::rename(&path, &fresh);
            let _ = std::fs::rename(&old, &path);
            return Err(err(format!("không khởi động được bản mới: {e}")));
        }
        *last = Some(Instant::now());
        log!("đang cập nhật từ {VERSION} lên {ver}");
        Ok(())
    }

    /// Chờ bản mới xuất hiện trong thư mục Tải xuống của máy đích.
    pub fn look_for_updates(self: &Arc<Self>, dir: PathBuf) {
        let mut seen = HashSet::new();
        let note = self.data_dir.join("update-note.txt");
        loop {
            if let Ok(st) = std::fs::metadata(&note) {
                let young = st.modified().ok().is_some_and(|t| t.elapsed().unwrap_or_default() < secs(120));
                let text = std::fs::read_to_string(&note).unwrap_or_default();
                self.m.lock().notice = if young { text } else { String::new() };
            }
            let skip = std::fs::read_to_string(self.skip_file()).unwrap_or_default();
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                if !name.starts_with("hremote") || !name.ends_with(".zip") {
                    continue;
                }
                let Ok(st) = std::fs::metadata(e.path()) else { continue };
                if st.len() > MAX_UPDATE as u64 {
                    continue;
                }
                let id = (e.path(), st.len(), st.modified().ok());
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Ok(data) = std::fs::read(e.path()) else {
                    seen.remove(&id); // trình duyệt còn đang giữ tệp
                    continue;
                };
                match open_update(&data, &update_key()) {
                    Ok((_, ver)) if newer(&ver, VERSION) && ver != skip => {}
                    _ => continue,
                }
                if let Err(e) = self.install(&data) {
                    log!("cập nhật: {e}");
                    if e.kind == Kind::Updating {
                        seen.remove(&id);
                    }
                }
            }
            std::thread::sleep(secs(3));
        }
    }

    pub fn health(&self, _: &mut Req, w: &mut Resp) {
        if let Some(m) = self.desk.monitors().first() {
            let mut f = Default::default();
            if let Err(e) = self.desk.capture(*m, &mut f) {
                if !e.locked() {
                    return w.error(500, &e.text);
                }
            }
        }
        w.json(&serde_json::json!({ "version": VERSION }));
    }

    pub fn update(&self, r: &mut Req, w: &mut Resp) {
        let Ok(data) = r.read_all(MAX_UPDATE) else { return w.error(400, "Không nhận được đủ tệp, hãy gửi lại") };
        match self.install(&data) {
            Ok(()) => w.no_content(),
            Err(e) => {
                log!("cập nhật: {e}");
                w.error(409, &format!("Chưa cập nhật được: {e}"));
            }
        }
    }
}
