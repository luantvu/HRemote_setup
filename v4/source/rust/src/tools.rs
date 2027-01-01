//! Chạy như phần phụ của HRemote 4 (thư mục v4/). Bản 4 có nhân riêng để truyền hình và
//! nhận thao tác; những việc nhân đó chưa có thì chuyển sang đây: điều khiển riêng một ứng
//! dụng, dán ảnh và tệp vào ứng dụng đang mở, quét giấy tờ, giọng nói, phím tắt nhanh.
//!
//! Phần phụ không có cửa sổ, không tự cập nhật, không đụng tới Tailscale. Nó chỉ nghe ở
//! 127.0.0.1 và chỉ nhận lệnh có mã suy ra từ khóa của nhân, là khóa chỉ tài khoản Windows
//! này đọc được. Nhân đã kiểm tra người gọi trước khi chuyển lệnh sang.

use crate::apps::APP_LINGER;
use crate::auth::{hash, same};
use crate::base::*;
use crate::http::{Req, Resp, Service};
use crate::server::Server;
use crate::{journal, sys};
use serde_json::json;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const TOOLS_PORT: u16 = 17591;
pub const TOOLS_HEADER: &str = "X-HRemote4-Tools";

/// Mã đi kèm mỗi lệnh. Là mã băm nên chương trình khác có chiếm cổng cũng không lấy được
/// khóa của nhân.
pub fn token(key: &str) -> String {
    hash(&format!("tools:{}", key.trim()))
}

/// Những đường nhân được chuyển sang; đường khác coi như không có.
fn known(path: &str) -> bool {
    path.starts_with("/scan/")
        || path == "/api/scan"
        || path.starts_with("/api/scan/")
        || matches!(
            path,
            "/api/apps" | "/api/photo" | "/api/attach" | "/api/voice" | "/api/voice/setup" | "/api/shortcuts" | "/api/focus" | "/api/scroll" | "/api/tools"
        )
}

impl Server {
    /// Đọc lại khóa ở mỗi lệnh vì nhân tạo khóa mới mỗi lần khởi động.
    pub fn from_core(&self, r: &Req, w: &mut Resp, key_file: &Path) -> bool {
        let key = std::fs::read_to_string(key_file).unwrap_or_default();
        if key.trim().is_empty() || !same(r.header(TOOLS_HEADER), &token(&key)) {
            w.error(403, "Không được phép");
            return false;
        }
        if !known(&r.path) {
            w.error(404, "404 page not found");
            return false;
        }
        true
    }

    /// Trang hỏi đều đặn khi đang điều khiển riêng một ứng dụng: cửa sổ đang nằm ở đâu, còn
    /// mở không, có ứng dụng nào che lên không.
    pub fn tools_state(&self, r: &mut Req, w: &mut Resp) {
        let id: u64 = r.q("app").parse().unwrap_or(0);
        if id == 0 {
            return w.json(&json!({ "ok": true }));
        }
        self.apps.touch(id);
        if self.desk.locked() {
            return w.json(&json!({ "locked": true }));
        }
        let Some((a, front)) = self.desk.app_area(id) else { return w.json(&json!({ "gone": true })) };
        let (mx, my) = (a.x + a.w / 2, a.y + a.h / 2);
        let mons = self.desk.monitors();
        let on = mons.iter().find(|m| mx >= m.x && mx < m.x + m.w && my >= m.y && my < m.y + m.h).or(mons.first());
        w.json(&json!({
            "area": [a.x, a.y, a.w, a.h],
            "screen": on.map(|m| [m.x, m.y, m.w, m.h]),
            "held": self.apps.holds(id),
            "front": front,
        }));
    }
}

/// Lần đầu chạy bản 4: lấy nơi lưu bản quét, khóa giọng nói và phím tắt đã đặt ở HRemote cũ.
fn bring_settings(old: &Path, new: &Path) {
    let mark = new.join("settings-brought");
    if mark.exists() {
        return;
    }
    for name in ["scan.json", "voice.json", "shortcuts.json"] {
        let to = new.join(name);
        if !to.exists() && old.join(name).exists() {
            match std::fs::copy(old.join(name), &to) {
                Ok(_) => log!("lấy {name} từ HRemote cũ"),
                Err(e) => log!("lấy {name} từ HRemote cũ: {e}"),
            }
        }
    }
    let _ = std::fs::write(mark, "");
}

/// Chạy tới khi tiến trình parent (HRemote4.exe) kết thúc.
pub fn run_tools(key_file: PathBuf, port: u16, photos: &Path, data: &Path, old: &Path, parent: u32) -> Res<()> {
    std::fs::create_dir_all(data)?;
    bring_settings(old, data);
    let crash = journal::start(data);
    log!("phần phụ của HRemote 4 khởi động");
    let ln = TcpListener::bind(("127.0.0.1", port))?;
    let mut s = Server::new(sys::new_desktop()?, photos, data, port)?;
    s.crash = crash;
    s.core_key = Some(key_file);
    let s = Arc::new(s);
    let (me, quit) = (s.clone(), s.quit.clone());
    let srv = Service::start(ln, Arc::new(move |r, w| me.handle(r, w)), move |e| {
        log!("dừng vì lỗi: {e}");
        quit.set();
    });
    let me = s.clone();
    go("việc mỗi giây", move || loop {
        std::thread::sleep(secs(1));
        me.apps.expire(APP_LINGER);
    });
    let quit = s.quit.clone();
    let ward = sys::open_ward(parent)?;
    go("theo dõi tiến trình chính", move || {
        let _ = ward.done.recv();
        quit.set();
    });
    let me = s.clone();
    go("dọn tệp tạm", move || loop {
        me.stash().clean(secs(24 * 3600));
        std::thread::sleep(secs(3600));
    });
    s.quit.wait_forever();
    log!("thoát theo HRemote 4");
    s.apps.close();
    srv.stop();
    Ok(())
}
