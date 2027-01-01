//! Tệp kèm từ điện thoại: nhận cả bộ, đặt vào bộ nhớ tạm như khi chép trong File
//! Explorer, rồi dán vào ứng dụng đang mở trên máy đích.

use crate::base::*;
use crate::files::{create_new, is_device, not_saved, pour};
use crate::http::{Multipart, Req, Resp};
use crate::server::Server;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

pub const MAX_ATTACH: usize = 100; // số tệp trong một lần gửi

/// Đổi tên tệp của điện thoại thành tên Windows lưu được.
pub fn win_name(name: &str) -> String {
    let mut name: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*\u{FFFD}".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    if name.chars().count() > 150 {
        // giữ phần đuôi để còn đúng loại tệp
        let ext = Some(ext_of(&name)).filter(|e| e.chars().count() <= 20).unwrap_or("").to_string();
        name = name.chars().take(150 - ext.chars().count()).collect::<String>() + &ext;
    }
    let name = name.trim_end_matches(['.', ' ']).trim().to_string();
    if name.is_empty() {
        return "tep".into();
    }
    if is_device(&name) {
        return format!("_{name}");
    }
    name
}

impl Server {
    pub fn attach(&self, r: &mut Req, w: &mut Resp) {
        if let Err(e) = self.stash().room(r.length().unwrap_or(0) as i64) {
            return w.conflict(&e);
        }
        let kind = r.header("Content-Type").to_string();
        let done = {
            let Some(mut parts) = Multipart::new(&kind, &mut *r) else {
                return w.error(400, "Không đọc được tệp gửi sang");
            };
            self.stash().make().map(|dir| (take_parts(&mut parts, &dir), dir))
        };
        let (got, dir) = match done {
            Ok(x) => x,
            Err(e) => return w.conflict(&e),
        };
        let done = got.and_then(|paths| {
            let _turn = self.clip_turn.lock();
            let done = self.ctl.paste_files(&paths);
            self.claim_clip(r);
            done.map(|_| paths.len())
        });
        match done {
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                w.conflict(&e);
            }
            Ok(n) => {
                log!("nhận {n} tệp từ thiết bị");
                w.no_content();
            }
        }
    }
}

fn take_parts<R: Read>(parts: &mut Multipart<R>, dir: &Path) -> Res<Vec<PathBuf>> {
    let mut paths = vec![];
    while let Some(p) = parts.next_part().map_err(|_| crate::files::partial())? {
        if p.file.is_empty() {
            continue;
        }
        if paths.len() == MAX_ATTACH {
            return Err(err(format!("Mỗi lần gửi tối đa {MAX_ATTACH} tệp")));
        }
        paths.push(save_as(dir, &win_name(&p.file), parts)?);
    }
    if paths.is_empty() {
        return Err(err("Không nhận được tệp nào"));
    }
    Ok(paths)
}

/// Ghi một tệp vào dir, thêm số khi trùng tên.
pub fn save_as(dir: &Path, name: &str, from: &mut impl Read) -> Res<PathBuf> {
    let ext = ext_of(name);
    let mut at = dir.join(name);
    let mut f = create_new(&at);
    for i in 2..=MAX_ATTACH + 1 {
        if !matches!(&f, Err(e) if e.kind() == ErrorKind::AlreadyExists) {
            break;
        }
        at = dir.join(format!("{} ({i}){ext}", &name[..name.len() - ext.len()]));
        f = create_new(&at);
    }
    let mut f = f.map_err(not_saved)?;
    pour(from, &mut f)?;
    Ok(at)
}
