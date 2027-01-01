//! Các máy cùng tài khoản Tailscale, và lựa chọn của người dùng trên máy này.

use crate::auth::Devices;
use crate::base::*;
use crate::http::{Req, Resp};
use crate::net::Client;
use crate::server::Server;
use crate::tailscale::{Tailscale, TailPeer, TailStatus};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Một máy Windows đăng nhập cùng tài khoản Tailscale với máy này.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub name: String,
    pub host: String,
    pub ip: String,
    pub online: bool,
    pub version: String,    // phiên bản HRemote đang chạy ở đó; rỗng là không thấy
    pub err: Option<Error>, // vì sao không thấy
    pub door: bool,         // chạy HRemote 4: vào bằng cửa riêng, xem tools.rs
}

impl Machine {
    pub fn base(&self) -> String {
        if self.door {
            format!("https://{}:{}", self.host, crate::tools::DOOR_PORT)
        } else {
            format!("https://{}", self.host)
        }
    }

    pub fn status(&self) -> &'static str {
        if !self.online {
            "Đang tắt hoặc mất mạng"
        } else if self.version.is_empty() {
            why_not(self.err.as_ref()).0
        } else {
            "Sẵn sàng"
        }
    }
}

pub fn short_name(dns: &str) -> String {
    dns.split('.').next().unwrap_or("").to_string()
}

pub fn no_hremote() -> Error {
    Error::of(Kind::NoHRemote, "Tailscale trả lời nhưng HRemote không chạy")
}

pub fn no_name() -> Error {
    Error::of(Kind::NoName, "Tailscale không gửi tên tài khoản")
}

/// Đổi lỗi mạng thành điều người dùng làm được: một nhãn ngắn cho danh sách máy và
/// một câu hướng dẫn, đọc sau tên máy.
pub fn why_not(e: Option<&Error>) -> (&'static str, String) {
    let kind = e.map_or(Kind::Other, |e| e.kind);
    match kind {
        Kind::NoHRemote => ("HRemote chưa mở", "chưa mở HRemote. Hãy mở HRemote trên máy đó.".into()),
        Kind::NoName => ("Không nhận ra tài khoản", "không nhận ra tài khoản Tailscale của máy này. Kiểm tra hai máy đăng nhập cùng tài khoản.".into()),
        Kind::Cert => ("Chứng chỉ không hợp lệ", "có chứng chỉ không hợp lệ. Kiểm tra ngày giờ trên hai máy, hoặc phần mềm diệt vi-rút có chức năng quét HTTPS.".into()),
        Kind::Tls => ("Chưa có chứng chỉ HTTPS", "chưa lấy được chứng chỉ HTTPS. Trên máy đó, vào Ghép thiết bị, bấm Kiểm tra kết nối và chờ khoảng một phút.".into()),
        Kind::Refused => ("Chưa bật kết nối", "chưa bật kết nối. Trên máy đó, mở HRemote, vào Ghép thiết bị và bấm Bật kết nối.".into()),
        Kind::Timeout => ("Không trả lời", "không trả lời. Trên máy đó, bấm Bật kết nối trong HRemote, và bật Allow incoming connections trong Tailscale.".into()),
        _ => ("Chưa vào được", format!("chưa vào được: {}", e.map_or("", |e| &e.text))),
    }
}

impl Tailscale {
    /// Địa chỉ đăng nhập và các máy khác của cùng tài khoản.
    pub fn account(&self, ctx: &Ctx) -> Res<(String, Vec<TailPeer>)> {
        let s: TailStatus = self.json(ctx, &["status", "--json"])?;
        if s.backend_state != "Running" || s.me.user_id == 0 {
            return Err(err("Tailscale chưa kết nối"));
        }
        // Máy được gắn thẻ hoặc do người khác chia sẻ thuộc về người dùng khác.
        let me = s.me.user_id;
        let peers = s.peer.into_values().filter(|p| p.user_id == me && !p.ips.is_empty() && !p.dns_name.is_empty()).collect();
        let login = s.user.get(&me.to_string()).map(|u| u.login_name.clone()).unwrap_or_default();
        Ok((login, peers))
    }

    /// Hỏi từng máy Windows cùng tài khoản xem HRemote có đang chạy không.
    pub fn machines(&self, ctx: &Ctx) -> Res<(String, Vec<Machine>)> {
        let (login, peers) = self.account(ctx)?;
        let mut list: Vec<Machine> = peers
            .into_iter()
            .filter(|p| p.os == "windows")
            .map(|p| {
                let host = p.dns_name.trim_end_matches('.').to_string();
                Machine { name: short_name(&host), host, ip: p.ips[0].clone(), online: p.online, ..Machine::default() }
            })
            .collect();
        std::thread::scope(|sc| {
            for m in list.iter_mut().filter(|m| m.online) {
                sc.spawn(|| match (self.version)(ctx, m) {
                    Ok((v, door)) => (m.version, m.door) = (v, door),
                    Err(e) => m.err = Some(e),
                });
            }
        });
        list.sort_by(|a, b| (a.version.is_empty(), !a.online, &a.name).cmp(&(b.version.is_empty(), !b.online, &b.name)));
        Ok((login, list))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Info {
    pub app: String,
    pub version: String,
}

/// Phiên bản HRemote ở máy kia, và có phải vào bằng cửa riêng của HRemote 4 không. Hỏi hai cửa
/// cùng lúc, vì cổng bị tường lửa chặn thì phải chờ hết giờ mới biết.
pub fn peer_version(ctx: &Ctx, m: &Machine) -> Res<(String, bool)> {
    let ask = |door: bool| -> Res<String> {
        let ctx = ctx.with_timeout(secs(6));
        let at = Machine { door, ..m.clone() };
        let mut r = Client::to(&m.ip).get(&ctx, &format!("{}/api/info", at.base()))?;
        if r.status == 403 {
            return Err(no_name());
        }
        match r.json::<Info>(4096) {
            Ok(v) if v.app == "hremote" => Ok(v.version),
            _ => Err(no_hremote()),
        }
    };
    std::thread::scope(|sc| {
        let new = sc.spawn(|| ask(true));
        match ask(false) {
            Ok(v) => Ok((v, false)),
            Err(e) => match new.join() {
                Ok(Ok(v)) => Ok((v, true)),
                _ => Err(e),
            },
        }
    })
}

impl Server {
    /// Yêu cầu có đến từ một máy khác của chính chủ tài khoản không, và là máy nào.
    /// Tailscale tự ghi hai tiêu đề này và xóa giá trị do bên gọi gửi lên; HRemote còn
    /// đối chiếu địa chỉ với danh sách máy của tài khoản.
    pub fn same_account(&self, r: &Req) -> Option<String> {
        let (login, peers) = self.tail.account(&r.ctx.with_timeout(secs(8))).ok()?;
        if login.is_empty() || r.header("Tailscale-User-Login").to_lowercase() != login.to_lowercase() {
            return None;
        }
        let from = r.header("X-Forwarded-For");
        peers.iter().find(|p| p.ips.iter().any(|ip| ip == from)).map(|p| p.dns_name.trim_end_matches('.').to_string())
    }

    /// Cho máy cùng tài khoản vào mà không cần mã. Máy đã bị gỡ thì phải nhập mã.
    pub fn join(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            name: String,
        }
        let Some(i) = r.json::<In>(w) else { return };
        // Nhân HRemote 4 đã cho mọi máy cùng tài khoản vào, và không có chỗ nhập mã ghép.
        let node = if self.settings.get().code_only && self.core_key.is_none() { None } else { self.same_account(r) };
        let Some(node) = node else { return w.error(403, "Cần nhập mã ghép") };
        match Devices::join(&self.devices, &node, &i.name) {
            Err(e) if e.kind == Kind::Removed => w.error(403, &e.text),
            Err(e) => w.fail("cho máy cùng tài khoản vào", &e),
            Ok(key) => {
                log!("máy cùng tài khoản được vào: {}", short_name(&node));
                crate::server::give_key(w, &key);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub code_only: bool,      // máy cùng tài khoản cũng phải nhập mã
    pub no_clip: bool,        // không tự chép qua lại khi điều khiển máy khác
    pub auto_unlock: bool,    // mở khóa bằng mật khẩu đã lưu khi bắt đầu điều khiển
    pub no_relock: bool,      // không khóa lại máy sau khi HRemote đã mở
    pub fast: bool,
    pub no_auto_update: bool, // chỉ báo có bản mới, không tự cài
    pub may_sleep: bool,      // cho máy tự ngủ dù đang cắm điện
    pub served: bool,         // đã từng bật kết nối trên máy này
    pub full_start: bool,     // mở cửa sổ điều khiển là vào toàn màn hình
    pub keep_system: bool,    // giữ phím Windows, Alt+Tab và phím tắt của ứng dụng khác lại máy này
    pub corner: i32,          // góc đặt bộ điều khiển khi toàn màn hình
}

pub struct Settings {
    path: PathBuf,
    v: Mutex<Options>,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        let path = dir.join("settings.json");
        let v = match std::fs::read(&path) {
            // Không đọc được lựa chọn cũ thì chọn mức chặt hơn.
            Ok(b) => serde_json::from_slice(&b).unwrap_or(Options { code_only: true, ..Options::default() }),
            Err(_) => Options::default(),
        };
        Settings { path, v: Mutex::new(v) }
    }
    pub fn get(&self) -> Options {
        *self.v.lock()
    }
    pub fn change(&self, f: impl FnOnce(&mut Options)) -> Res<()> {
        let mut v = self.v.lock();
        f(&mut v);
        write_whole(&self.path, &serde_json::to_vec_pretty(&*v)?)
    }
}
