//! Chạy như phần phụ của HRemote 4 (thư mục v4/). Bản 4 có nhân riêng để truyền hình và
//! nhận thao tác; những việc nhân đó chưa có thì chuyển sang đây: điều khiển riêng một ứng
//! dụng, dán ảnh và tệp vào ứng dụng đang mở, quét giấy tờ, giọng nói, phím tắt nhanh.
//!
//! Phần phụ không có cửa sổ, không tự cập nhật, không đụng tới Tailscale. Nó chỉ nghe ở
//! 127.0.0.1 và chỉ nhận lệnh có mã suy ra từ khóa của nhân, là khóa chỉ tài khoản Windows
//! này đọc được. Nhân đã kiểm tra người gọi trước khi chuyển lệnh sang.

use crate::account::Options;
use crate::apps::APP_LINGER;
use crate::auth::{hash, same};
use crate::base::*;
use crate::http::{Req, Resp, Service};
use crate::server::{Server, POLL_MAX};
use crate::{journal, sys};
use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TOOLS_PORT: u16 = 17591;
const VIEW_STEP: Duration = Duration::from_millis(30);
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
            "/api/apps"
                | "/api/photo"
                | "/api/attach"
                | "/api/voice"
                | "/api/voice/setup"
                | "/api/shortcuts"
                | "/api/focus"
                | "/api/scroll"
                | "/api/tools"
                | "/api/view"
                | "/api/input"
                | "/api/display"
                | "/api/unlock"
                | "/api/share"
                | "/api/share/photo"
                | "/api/share/photos"
                | "/api/share/end"
        )
}

/// Cửa dành cho cửa sổ điều khiển trên máy Windows khác: cổng của Tailscale và cổng tại chỗ
/// nó chuyển tới. Đi riêng vì cửa sổ đó dùng bộ lệnh và cách ghép máy của HRemote từ trước
/// bản 4; người gọi được kiểm tra ở Server::outside.
pub const DOOR_PORT: u16 = 7545;
const DOOR_LOCAL: u16 = 17592;

fn through_door(path: &str) -> bool {
    matches!(
        path,
        "/api/info"
            | "/api/join"
            | "/api/pair"
            | "/api/screen"
            | "/api/input"
            | "/api/leave"
            | "/api/display"
            | "/api/unlock"
            | "/api/clipboard"
            | "/api/files"
            | "/api/files/start"
    )
}

impl Server {
    pub fn at_door(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        // Chỉ nhận yêu cầu có danh tính do Tailscale ghi; chương trình trên máy này không dùng cửa này.
        if r.header("Tailscale-User-Login").is_empty() || r.header("X-Forwarded-Proto") != "https" {
            return w.error(403, "Không được phép");
        }
        if !through_door(&r.path) {
            return w.error(404, "404 page not found");
        }
        self.outside(r, w);
    }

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

    /// Mọi thứ trang trên điện thoại cần biết ngoài hình: đang xem khung nào, con trỏ ở đâu,
    /// chỗ nhập chữ, ứng dụng nào che lên. Câu trả lời được giữ lại tới khi khác với bản trang
    /// đang có (tag), hoặc hết POLL_MAX.
    pub fn view(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        let mon: usize = r.q("mon").parse().unwrap_or(0);
        let app: u64 = r.q("app").parse().unwrap_or(0);
        let (caret, cursor) = (r.q("caret") == "1", r.q("cursor") == "1");
        let had = r.q("tag").to_string();
        self.ctl.touch();
        self.apps.touch(app);
        if self.viewer_for("core").1 {
            let me = self.clone();
            go("mở khóa", move || me.greet());
        }
        if had.is_empty() {
            let me = self.clone();
            go("hỏi ô nhập lần đầu", move || {
                me.desk.focus(); // Claude cần được hỏi trước một lần mới sẵn sàng trả lời
            });
        }
        let start = Instant::now();
        loop {
            let v = self.view_now(mon, app, caret, cursor);
            let tag = hash(&v.to_string())[..16].to_string();
            if tag != had || start.elapsed() > POLL_MAX {
                let mut v = v;
                v["tag"] = json!(tag);
                return w.json(&v);
            }
            if r.ctx.sleep(VIEW_STEP) && r.ctx.check().is_err() {
                return w.abort(); // trang đã đóng
            }
        }
    }

    fn view_now(&self, mon: usize, app: u64, caret: bool, cursor: bool) -> Value {
        if self.desk.locked() {
            let st = self.desk.lock_state(); // phần Mở khóa chưa cài thì để trống
            return json!({ "locked": true, "lock": if st.installed { st.shown() } else { "" } });
        }
        let mons = self.desk.monitors();
        let Some(&first) = mons.first() else { return json!({ "locked": true }) };
        let mut at = if mon < mons.len() { mon } else { 0 };
        let mut screen = mons.get(at).copied().unwrap_or(first);
        let mut area = screen;
        let mut v = json!({ "monitors": mons.len() });
        if app != 0 {
            match self.desk.app_area(app) {
                Some((a, front)) => {
                    // Hình là của màn đang chứa phần giữa cửa sổ.
                    let (mx, my) = (a.x + a.w / 2, a.y + a.h / 2);
                    if let Some(i) = mons.iter().position(|m| mx >= m.x && mx < m.x + m.w && my >= m.y && my < m.y + m.h) {
                        at = i;
                        screen = mons[i];
                    }
                    area = a;
                    v["app"] = json!(app);
                    v["held"] = json!(self.apps.holds(app));
                    v["front"] = json!(front);
                }
                None => v["gone"] = json!(true),
            }
        }
        let share = |x: i32, y: i32| ((x - area.x) as f64 / area.w.max(1) as f64, (y - area.y) as f64 / area.h.max(1) as f64);
        v["mon"] = json!(at);
        v["screen"] = json!([screen.x, screen.y, screen.w, screen.h]);
        v["area"] = json!([area.x, area.y, area.w, area.h]);
        if cursor {
            let (x, y) = self.desk.cursor();
            v["cursor"] = json!(share(x, y));
        }
        if caret {
            let p = self.desk.caret().map(|c| share(c.x, c.y + c.h / 2));
            v["caret"] = json!(p.filter(|p| (0.0..=1.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)));
        }
        v
    }
}

/// Lần đầu chạy bản 4: lấy nơi lưu bản quét, khóa giọng nói và phím tắt đã đặt ở HRemote cũ.
fn bring_settings(old: &Path, new: &Path) {
    for (mark, names) in [("settings-brought", &["scan.json", "voice.json", "shortcuts.json"][..]), ("settings-brought-2", &["settings.json", "present.json"][..])] {
        let mark = new.join(mark);
        if mark.exists() {
            continue;
        }
        for name in names {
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
    s.recall_ours();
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
        me.relock();
        me.ctl.release_idle(secs(5)); // mất kết nối khi đang giữ phím hay nút chuột
    });
    let quit = s.quit.clone();
    let (p, crashed) = (s.present.clone(), s.crash.is_some());
    go("trình chiếu", move || p.recall(crashed));
    let me = s.clone();
    go("giữ máy thức", move || sys::stay_awake(&|| Options { served: true, ..me.settings.get() }));
    sys::fine_timer();
    {
        let show = sys::start_panel(&s, false);
        let mut h = s.hooks.lock();
        h.show = show;
        h.watched = Arc::new(sys::yield_views);
    }
    let me = s.clone();
    let door = TcpListener::bind(("127.0.0.1", DOOR_LOCAL))
        .map(|ln| Service::start(ln, Arc::new(move |r, w| me.at_door(r, w)), |e| log!("cửa cho máy khác dừng: {e}")))
        .map_err(|e| log!("mở cửa cho máy khác: {e}"));
    if door.is_ok() {
        let me = s.clone();
        go("cửa cho máy khác", move || {
            let mut last = String::new();
            loop {
                let now = how(&me.tail.open_door(DOOR_PORT, DOOR_LOCAL));
                if now != last {
                    log!("cửa cho máy khác ở cổng {DOOR_PORT}: {now}");
                    last = now;
                }
                std::thread::sleep(secs(60));
            }
        });
    }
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
    if let Ok(d) = door {
        d.stop();
    }
    s.present.stop(); // trả lại chế độ màn hình
    Ok(())
}
