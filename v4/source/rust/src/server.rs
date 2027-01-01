//! Máy chủ trên máy đích: chỉ nghe ở 127.0.0.1, thiết bị khác vào qua Tailscale Serve.

use crate::account::Settings;
use crate::apps::AppStage;
use crate::auth::Devices;
use crate::base::*;
use crate::borrow::SizeStage;
use crate::client::Keyring;
use crate::desktop::{rect, Desktop, Rect};
use crate::display::ModeTrials;
use crate::files::Stash;
use crate::http::{Req, Resp};
use crate::input::{spot, Controller, Event};
use crate::lock::Unlocker;
use crate::online::{Updater, WorkMeter};
use crate::picture;
use crate::present::Presenter;
use crate::scan::Scans;
use crate::screen::{Ask, Viewer};
use crate::share::{from_shortcut, Shares};
use crate::tailscale::Tailscale;
use crate::voice::Voice;
use parking_lot::Mutex;
use serde::Deserialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

pub const VERSION: &str = "3.4";
pub const MAX_PHOTO: usize = 30 << 20;
pub const POLL_MAX: Duration = Duration::from_secs(2);
pub const COOKIE: &str = "hremote";
const MAX_VIEWERS: usize = 6;
const VIEWER_GONE: Duration = Duration::from_secs(30);

const PAGE: &str = include_str!("../../remote.html");
const ICON: &[u8] = include_bytes!("../../icon.png");

/// Hình vẽ riêng cho cỡ gần nhất không nhỏ hơn size, vì Windows thu nhỏ hình lớn sẽ mất
/// nét.
pub fn app_icon(size: i32) -> &'static [u8] {
    match size {
        ..=16 => include_bytes!("../../icons/16.png"),
        17..=20 => include_bytes!("../../icons/20.png"),
        21..=24 => include_bytes!("../../icons/24.png"),
        25..=32 => include_bytes!("../../icons/32.png"),
        33..=48 => include_bytes!("../../icons/48.png"),
        _ => include_bytes!("../../icons/64.png"),
    }
}

/// Phần cửa sổ gắn vào sau khi máy chủ đã có.
#[derive(Clone)]
pub struct Hooks {
    pub show: Arc<dyn Fn() + Send + Sync>,         // hiện cửa sổ trên máy đích
    pub watched: Arc<dyn Fn(&str) + Send + Sync>,  // một thiết bị vừa bắt đầu xem máy này
    pub ask_update: Arc<dyn Fn() + Send + Sync>,   // nút Cập nhật ở menu cạnh đồng hồ
}

struct Watch {
    viewer: Arc<Viewer>,
    seen: Instant,
}

pub struct State {
    viewers: HashMap<String, Watch>,
    auto: Option<(bool, Instant)>,
    pub clip_by: String, // khóa của thiết bị vừa chép sang máy này, và số thứ tự khi đó
    pub clip_at: u32,
    pub last_seen: Instant, // lần gần nhất có người xem
    pub notice: String,     // tin về lần cập nhật gần nhất, hiện trên điện thoại
}

pub struct Server {
    pub desk: Arc<dyn Desktop>,
    pub ctl: Arc<Controller>,
    pub devices: Devices,
    pub settings: Settings,
    pub keys: Arc<Keyring>, // khóa của các máy mà máy này điều khiển
    pub tail: Tailscale,
    pub photo_dir: PathBuf,
    pub data_dir: PathBuf,
    pub stash_dir: PathBuf, // tệp nhận từ máy khác, chờ dán
    pub quit: Arc<Signal>,
    first_visit: Once,
    pub crash: Option<PathBuf>, // nhật ký lỗi của lần chạy trước
    pub from: Option<String>,   // phiên bản trước khi vừa cập nhật
    pub hooks: Mutex<Hooks>,
    pub m: Mutex<State>,
    pub shares: Mutex<Shares>, // ảnh gửi từ ứng dụng Phím tắt
    pub clip_turn: Mutex<()>,  // giữ khi vừa đổi bộ nhớ tạm vừa ghi clip_by, clip_at
    pub unlocker: Unlocker,
    pub present: Arc<Presenter>, // phân hệ trình chiếu, tắt sẵn
    pub trials: ModeTrials,      // độ phân giải vừa đổi, chờ người điều khiển bấm giữ
    pub apps: AppStage,
    pub streams: Mutex<HashMap<String, Arc<crate::stream::Seen>>>, // các luồng video đang phát
    pub sizes: Arc<SizeStage>, // 1920 × 1080 khi điều khiển từ điện thoại
    pub scans: Scans,
    pub voice: Voice,
    pub stuck_once: Once,
    pub updating: Mutex<Option<Instant>>,
    pub work: WorkMeter,
    pub up: Updater,
    pub open: AtomicBool, // cửa sổ HRemote đang mở
    pub release_page: String,
    pub core_key: Option<PathBuf>, // chạy làm phần phụ của HRemote 4: tệp khóa của nhân, xem tools.rs
}

pub fn host_only(h: &str) -> &str {
    h.rsplit_once(':').map_or(h, |x| x.0)
}

fn is_local(r: &Req) -> bool {
    matches!(host_only(r.host()), "localhost" | "127.0.0.1") && r.header("Tailscale-User-Login").is_empty()
}

pub fn device_key(r: &Req) -> &str {
    r.cookie(COOKIE)
}

pub fn give_key(w: &mut Resp, key: &str) {
    w.set("Set-Cookie", format!("{COOKIE}={key}; Path=/; Max-Age={}; HttpOnly; Secure; SameSite=Strict", 400 * 24 * 3600));
    w.no_content();
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Pairing {
    #[serde(alias = "Code")]
    code: String,
    #[serde(alias = "Name")]
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Input {
    mon: i32,
    area: String,
    events: Vec<Event>,
}

impl Server {
    pub fn new(desk: Arc<dyn Desktop>, photo_dir: &Path, data_dir: &Path, port: u16) -> Res<Server> {
        std::fs::create_dir_all(data_dir)?;
        // Windows có thể chặn ghi vào thư mục Pictures; khi đó chỉ mất bản sao ảnh.
        if let Err(e) = std::fs::create_dir_all(photo_dir) {
            log!("tạo thư mục ảnh: {e}");
        }
        let data = data_dir.to_path_buf();
        let launch = move |token: &str, key: &str, say| crate::sys::launch_stage(&data, token, key, say);
        let present = Arc::new(Presenter::new(data_dir, crate::sys::new_screens(), Box::new(launch)));
        let trials = ModeTrials::default();
        let busy = present.clone();
        Ok(Server {
            ctl: Controller::new(desk.clone()),
            devices: Devices::load(&data_dir.join("devices.json"))?,
            settings: Settings::load(data_dir),
            keys: Keyring::load(data_dir),
            tail: Tailscale::new(port),
            photo_dir: photo_dir.into(),
            data_dir: data_dir.into(),
            stash_dir: data_dir.join("Clip"),
            quit: Signal::new(),
            first_visit: Once::new(),
            crash: None,
            from: None,
            hooks: Mutex::new(Hooks { show: Arc::new(|| ()), watched: Arc::new(|_| ()), ask_update: Arc::new(|| ()) }),
            m: Mutex::new(State {
                viewers: HashMap::new(),
                auto: None,
                clip_by: String::new(),
                clip_at: 0,
                last_seen: long_ago(),
                notice: String::new(),
            }),
            shares: Mutex::default(),
            clip_turn: Mutex::new(()),
            unlocker: Unlocker::default(),
            present,
            apps: AppStage::new(desk.clone(), data_dir.join("app.json")),
            streams: Mutex::default(),
            sizes: SizeStage::new(desk.clone(), trials.clone(), data_dir.join("size.json"), move || busy.active()),
            trials,
            scans: Scans::load(data_dir),
            voice: Voice::load(data_dir),
            stuck_once: Once::new(),
            updating: Mutex::new(None),
            work: WorkMeter::default(),
            up: Updater::default(),
            open: AtomicBool::new(false),
            release_page: crate::online::RELEASE_PAGE.into(),
            core_key: None,
            desk,
        })
    }

    pub fn stash(&self) -> Stash {
        Stash { dir: self.stash_dir.clone() }
    }

    /// Chặn trang web lạ và Internet công cộng. Funnel không gửi kèm danh tính Tailscale,
    /// nên lỡ bật Funnel thì người ngoài vẫn không vào được.
    pub fn handle(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        if let Some(key) = &self.core_key {
            if self.from_core(r, w, key) {
                w.set("Cache-Control", "no-store");
                self.route(r, w, false, true);
            }
            return;
        }
        self.outside(r, w);
    }

    /// Yêu cầu đi thẳng từ Tailscale tới, không qua nhân HRemote 4.
    pub fn outside(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        let known = !r.header("Tailscale-User-Login").is_empty();
        let https = r.header("X-Forwarded-Proto") == "https";
        let local = is_local(r);
        if !local {
            self.first_visit.call_once(|| log!("có thiết bị khác truy cập lần đầu: https {https}, có danh tính {known}"));
        }
        if known && !https {
            // Tailscale chỉ ghi "https" khi kết nối đã mã hóa; còn lại là cổng 80.
            let u = self.tail.state().url;
            if !u.is_empty() && r.method == "GET" {
                return w.redirect(&format!("{u}/"));
            }
            return w.error(403, "Hãy mở địa chỉ bắt đầu bằng https://");
        }
        if !(local || known && host_only(r.host()).ends_with(".ts.net")) {
            return w.error(403, "Không được phép");
        }
        if !matches!(r.method.as_str(), "GET" | "HEAD") && !from_shortcut(r) {
            let from = r.header("Origin").split_once("://").map_or("", |x| x.1);
            if from.is_empty() || from.split('/').next() != Some(r.host()) {
                return w.error(403, "Không được phép");
            }
        }
        w.set("X-Content-Type-Options", "nosniff");
        w.set("Referrer-Policy", "no-referrer");
        w.set("Cache-Control", "no-store");
        w.set(
            "Content-Security-Policy",
            "default-src 'self'; img-src 'self' blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; frame-ancestors 'none'",
        );
        let _work = self.work.measure(r);
        self.route(r, w, local, false);
    }

    /// trusted: nhân HRemote 4 đã kiểm tra người gọi, không cần thiết bị đã ghép.
    fn route(self: &Arc<Self>, r: &mut Req, w: &mut Resp, local: bool, trusted: bool) {
        type Do = fn(&Arc<Server>, &mut Req, &mut Resp);
        enum Who {
            Any,
            Paired,
            Local,
        }
        use Who::*;
        let path = r.path.clone();
        let method = if r.method == "HEAD" { "GET" } else { r.method.as_str() };
        // Mỗi đường: lệnh GET và lệnh POST.
        let (get, post): (Option<(Who, Do)>, Option<(Who, Do)>) = match path.as_str() {
            "/" => (Some((Any, |_, r, w| home(r, w))), None),
            "/icon.png" => (Some((Any, |_, _, w| w.bytes("image/png", ICON))), None),
            "/api/info" => (Some((Any, |_, _, w| w.json(&serde_json::json!({ "app": "hremote", "version": VERSION })))), None),
            "/api/pair" => (None, Some((Any, |s, r, w| s.pair(r, w)))),
            "/api/join" => (None, Some((Any, |s, r, w| s.join(r, w)))),
            "/api/clipboard" => (Some((Paired, |s, r, w| s.wait_clipboard(r, w))), Some((Paired, |s, r, w| s.set_clipboard(r, w)))),
            "/api/files/start" => (None, Some((Paired, |s, r, w| s.start_files(r, w)))),
            "/api/files" => (Some((Paired, |s, r, w| s.give_files(r, w))), Some((Paired, |s, r, w| s.take_files(r, w)))),
            "/api/display" => (Some((Paired, |s, r, w| s.show_modes(r, w))), Some((Paired, |s, r, w| s.set_mode(r, w)))),
            "/api/apps" => (Some((Paired, |s, r, w| s.list_apps(r, w))), Some((Paired, |s, r, w| s.use_app(r, w)))),
            "/api/unlock" => (None, Some((Paired, |s, r, w| s.unlock_now(r, w)))),
            "/api/screen" => (Some((Paired, |s, r, w| s.screen(r, w))), None),
            "/api/stream" => (Some((Paired, |s, r, w| s.stream(r, w))), None),
            "/api/stream/seen" => (None, Some((Paired, |s, r, w| s.stream_seen(r, w)))),
            "/api/leave" => (None, Some((Paired, |s, r, w| s.leave(r, w)))),
            "/api/input" => (None, Some((Paired, |s, r, w| s.input(r, w)))),
            "/api/photo" => (None, Some((Paired, |s, r, w| s.photo(r, w)))),
            "/api/attach" => (None, Some((Paired, |s, r, w| s.attach(r, w)))),
            "/api/share" => (Some((Paired, |s, r, w| s.share_state(r, w))), Some((Paired, |s, r, w| s.new_share(r, w)))),
            "/api/share/photo" => (Some((Paired, |s, r, w| s.share_photo(r, w))), None),
            "/api/share/end" => (None, Some((Paired, |s, r, w| s.end_share(r, w)))),
            "/api/share/photos" => (None, Some((Any, |s, r, w| s.take_share(r, w)))), // không cần khóa ghép, xem share.rs
            "/api/scan" => (Some((Paired, |s, r, w| s.scan_setup(r, w))), None),
            "/api/scan/setup" => (None, Some((Paired, |s, r, w| s.change_scan(r, w)))),
            "/api/scan/folders" => (Some((Paired, |s, r, w| s.scan_folders(r, w))), Some((Paired, |s, r, w| s.new_scan_folder(r, w)))),
            "/api/scan/save" => (None, Some((Paired, |s, r, w| s.save_scan(r, w)))),
            "/api/scan/file" => (Some((Paired, |s, r, w| s.scan_pdf(r, w))), None),
            "/api/voice" => (Some((Paired, |s, r, w| s.voice_state(r, w))), Some((Paired, |s, r, w| s.hear(r, w)))),
            "/api/voice/setup" => (None, Some((Paired, |s, r, w| s.setup_voice(r, w)))),
            "/api/focus" => (Some((Paired, |s, _, w| w.json(&s.desk.focus()))), None),
            "/api/scroll" => (Some((Paired, |s, r, w| s.scroll_at(r, w))), None),
            "/api/shortcuts" => (Some((Paired, |s, r, w| s.shortcuts(r, w))), Some((Paired, |s, r, w| s.save_shortcuts(r, w)))),
            "/api/tools" if self.core_key.is_some() => (Some((Paired, |s, r, w| s.tools_state(r, w))), None),
            "/api/view" if self.core_key.is_some() => (Some((Paired, |s, r, w| s.view(r, w))), None),
            "/api/update" => (None, Some((Paired, |s, r, w| s.update(r, w)))),
            "/api/update/now" => (None, Some((Paired, |s, r, w| s.start_update(r, w)))),
            "/api/health" => (Some((Local, |s, r, w| s.health(r, w))), None),
            "/api/alive" => (Some((Local, |s, r, w| s.alive(r, w))), None),
            // Lần mở thứ hai của chương trình dùng hai lệnh này với bản đang chạy.
            "/api/show" => (
                None,
                Some((Local, |s, _, w| {
                    let show = s.hooks.lock().show.clone();
                    show();
                    w.no_content();
                })),
            ),
            "/api/quit" => (
                None,
                Some((Local, |s, _, w| {
                    w.no_content();
                    s.quit.set();
                })),
            ),
            p if p.starts_with("/scan/") => (Some((Any, |_, r, w| crate::scan::scan_page(r, w))), None),
            _ => return w.error(404, "404 page not found"),
        };
        let allow = if get.is_some() { if post.is_some() { "GET, HEAD, POST" } else { "GET, HEAD" } } else { "POST" };
        let Some((who, f)) = (match method {
            "GET" => get,
            "POST" => post,
            _ => None,
        }) else {
            w.set("Allow", allow);
            return w.error(405, "Method Not Allowed");
        };
        match who {
            Paired if !trusted && !self.devices.valid(device_key(r)) => w.error(401, "Thiết bị chưa được ghép"),
            Local if !local => w.error(403, "Chỉ làm được trên máy đích"),
            _ => f(self, r, w),
        }
    }

    fn pair(&self, r: &mut Req, w: &mut Resp) {
        let Some(i) = r.json::<Pairing>(w) else { return };
        match self.devices.pair(&i.code, &i.name) {
            Err(e) if matches!(e.kind, Kind::BadCode | Kind::Wait) => w.error(403, &e.text),
            Err(e) => w.fail("ghép thiết bị", &e),
            Ok(key) => {
                if let Some(node) = self.same_account(r) {
                    self.devices.allow(&node); // máy từng bị gỡ, nay có mã: lần sau vào thẳng được
                }
                give_key(w, &key);
            }
        }
    }

    /// Bộ nhớ ảnh của một trang đang xem; true khi nó vừa mở hoặc vừa quay lại. Dọn luôn
    /// các trang đã đóng.
    pub fn viewer_for(&self, id: &str) -> (Arc<Viewer>, bool) {
        let mut m = self.m.lock();
        m.last_seen = Instant::now();
        if let Some(v) = m.viewers.get_mut(id) {
            let fresh = v.seen.elapsed() > VIEWER_GONE;
            v.seen = Instant::now();
            return (v.viewer.clone(), fresh);
        }
        m.viewers.retain(|_, v| v.seen.elapsed() <= VIEWER_GONE);
        if m.viewers.len() >= MAX_VIEWERS {
            if let Some(k) = m.viewers.iter().min_by_key(|x| x.1.seen).map(|x| x.0.clone()) {
                m.viewers.remove(&k);
            }
        }
        let viewer = Arc::new(Viewer::default());
        m.viewers.insert(id.into(), Watch { viewer: viewer.clone(), seen: Instant::now() });
        (viewer, true)
    }

    /// Số trang đang xem.
    pub fn watching(&self) -> usize {
        self.m.lock().viewers.values().filter(|v| v.seen.elapsed() < secs(5)).count()
    }

    /// Trả lời điện thoại: chỗ dưới ngón tay có cuộn dọc được không.
    fn scroll_at(&self, r: &mut Req, w: &mut Resp) {
        let at = |name: &str| r.q(name).parse::<f64>().ok().filter(|v| (0.0..=1.0).contains(v));
        match (self.frame_area(r.q("mon"), r.q("area")), at("x"), at("y")) {
            (Some(m), Some(x), Some(y)) => {
                let (x, y) = spot(m, x, y);
                w.json(&self.desk.scroll_at(x, y));
            }
            _ => w.error(400, "Vị trí không hợp lệ"),
        }
    }

    /// Vùng màn hình ứng với hình mà điện thoại đang thấy. Trang gửi lại đúng khung đi kèm
    /// hình, vì khung của một cửa sổ có thể vừa đổi; trang và cửa sổ điều khiển đời cũ chỉ
    /// gửi số thứ tự màn hình.
    pub fn frame_area(&self, mon: &str, area: &str) -> Option<Rect> {
        if area.is_empty() {
            return self.desk.monitors().get(mon.parse::<usize>().ok()?).copied();
        }
        const FAR: i32 = 1 << 16;
        let n: Vec<i32> = area.split(',').map(|x| x.parse().ok()).collect::<Option<_>>()?;
        let &[x, y, w, h] = n.as_slice() else { return None };
        let near = |v: i32| v > -FAR && v < FAR;
        (w > 0 && h > 0 && w < FAR && h < FAR && near(x) && near(y)).then_some(rect(x, y, w, h))
    }

    /// Trang trên điện thoại báo vừa đóng (gone) hoặc vừa bị che đi.
    fn leave(&self, r: &mut Req, w: &mut Resp) {
        // Đóng trang thì trả ngay. Bị che thì chờ một giây, phòng khi chỉ lướt qua; đang điều
        // khiển riêng một ứng dụng thì chờ lâu hơn, vì quay lại sẽ phải chọn lại cửa sổ đó.
        self.sizes.leave(secs(match (r.q("gone") == "1", self.apps.busy()) {
            (true, _) => 0,
            (false, false) => 1,
            (false, true) => 10,
        }));
        w.no_content();
    }

    fn screen(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        let id = r.q("v").to_string();
        if id.len() != 16 || !id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return w.error(400, "Thiếu mã trang");
        }
        let mon = r.q("mon").parse().unwrap_or(0);
        let app = r.q("app").parse().unwrap_or(0);
        self.ctl.touch();
        self.apps.touch(app);
        self.sizes.touch(mon, r.q("size"));
        let (v, fresh) = self.viewer_for(&id);
        if fresh {
            let me = self.clone();
            let phone = !r.q("size").is_empty();
            go("mở khóa", move || {
                me.greet();
                if phone {
                    me.desk.focus(); // Claude cần được hỏi trước một lần mới sẵn sàng trả lời
                }
            });
            if let Some(ip) = r.header("X-Forwarded-For").parse::<IpAddr>().ok().filter(|_| !is_local(r)) {
                let watched = self.hooks.lock().watched.clone();
                watched(&ip.to_string());
            }
        }
        let ask = Ask {
            seq: r.q("seq").parse().unwrap_or(0),
            mon,
            app,
            held: Some(&|id| self.apps.holds(id)),
            fast: r.q("fast") == "1",
            caret: r.q("caret") == "1",
            soft: r.q("soft") == "1",
        };
        let Ok(b) = v.poll(&r.ctx, &*self.desk, &ask) else { return w.abort() }; // trang đã đóng
        let notice = self.m.lock().notice.clone();
        w.set("X-HRemote-Version", VERSION);
        w.set("X-HRemote-Notice", crate::http::escape(&notice));
        w.set("X-HRemote-Update", self.up.header());
        w.bytes("application/octet-stream", &b);
    }

    /// Luồng video cho ứng dụng iPad, mở cho tới khi bên xem ngắt; xem stream.rs.
    fn stream(self: &Arc<Self>, r: &mut Req, w: &mut Resp) {
        let id = r.q("v").to_string();
        if id.len() != 16 || !id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return w.error(400, "Thiếu mã trang");
        }
        let mon = r.q("mon").parse().unwrap_or(0);
        let size = r.q("size").to_string();
        let (_, fresh) = self.viewer_for(&id);
        if fresh {
            let me = self.clone();
            go("mở khóa", move || {
                me.greet();
                me.desk.focus();
            });
        }
        let seen = Arc::new(crate::stream::Seen::default());
        self.streams.lock().insert(id.clone(), seen.clone());
        w.set("Content-Type", "application/octet-stream");
        w.set("X-HRemote-Version", VERSION);
        let touch = || {
            self.ctl.touch();
            self.sizes.touch(mon, &size);
            self.viewer_for(&id);
        };
        let mut begun = false;
        let end = crate::stream::run(&r.ctx, &*self.desk, mon, &seen, touch, &mut |b| {
            begun = true;
            crate::stream::push(w, b)
        });
        let mut m = self.streams.lock();
        if m.get(&id).is_some_and(|x| Arc::ptr_eq(x, &seen)) {
            m.remove(&id); // trang nối lại thì chỗ này đã là của luồng mới
        }
        drop(m);
        if let Err(e) = end {
            if e.kind != Kind::Cancelled {
                log!("luồng video dừng: {e}");
            }
            if begun {
                w.abort();
            } else {
                w.conflict(&e);
            }
        }
    }

    fn stream_seen(&self, r: &mut Req, w: &mut Resp) {
        if let (Some(s), Ok(n)) = (self.streams.lock().get(r.q("v")), r.q("seq").parse()) {
            s.set(n);
        }
        w.no_content();
    }

    fn input(&self, r: &mut Req, w: &mut Resp) {
        let Some(i) = r.json::<Input>(w) else { return };
        let mut area = Rect::default();
        if i.events.iter().any(|e| e.t == "move") {
            // gõ phím không cần biết khung
            match self.frame_area(&i.mon.to_string(), &i.area) {
                Some(a) => area = a,
                None => return w.error(409, "không còn màn hình này"),
            }
        }
        match self.ctl.apply(area, &i.events) {
            Ok(()) => w.no_content(),
            Err(e) => w.conflict(&e),
        }
    }

    /// Nhận một ảnh, lưu một bản trong thư mục ảnh rồi dán vào ứng dụng đang mở trên máy
    /// đích.
    fn photo(&self, r: &mut Req, w: &mut Resp) {
        let body = match r.read_all(MAX_PHOTO) {
            Ok(b) => b,
            Err(e) if e.kind == Kind::TooBig => return w.error(413, "Ảnh lớn hơn 30 MB"),
            Err(_) => return w.error(400, "Không nhận được đủ ảnh, hãy gửi lại"),
        };
        let Some((format, iw, ih)) = picture::look(&body) else { return w.error(415, "Chỉ nhận ảnh JPEG hoặc PNG") };
        if !picture::fits(iw, ih, picture::MAX_PIXELS) {
            return w.error(413, "Ảnh có quá nhiều điểm ảnh");
        }
        let Ok(im) = picture::open(&body) else { return w.error(415, "Ảnh bị hỏng") };
        let ext = if format == image::ImageFormat::Png { "png" } else { "jpg" };
        let name = format!("{}-{}.{ext}", chrono::Local::now().format("%Y%m%d-%H%M%S"), random_hex(3));
        if let Err(e) = std::fs::write(self.photo_dir.join(name), &body) {
            log!("lưu bản sao ảnh: {e}"); // vẫn dán được dù không lưu được
        }
        match self.ctl.paste_image(&picture::to_frame(im)) {
            Ok(()) => w.no_content(),
            Err(e) => w.conflict(&e),
        }
    }

    /// Hỏi registry tối đa 10 giây một lần, vì cửa sổ tự làm mới liên tục.
    pub fn autostart(&self) -> bool {
        let mut m = self.m.lock();
        match m.auto {
            Some((on, at)) if at.elapsed() < secs(10) => on,
            _ => {
                let on = crate::sys::autostart();
                m.auto = Some((on, Instant::now()));
                on
            }
        }
    }

    pub fn change_autostart(&self, on: bool) -> Res<()> {
        self.m.lock().auto = None;
        crate::sys::set_autostart(on)
    }

    /// Nội dung hiện từ menu cạnh đồng hồ.
    pub fn summary(&self) -> String {
        let (code, _) = self.devices.snapshot();
        let t = self.tail.state();
        if !t.problem.is_empty() {
            return t.problem;
        }
        if !t.serving {
            return "Chưa bật kết nối. Bấm biểu tượng HRemote cạnh đồng hồ, rồi bấm nút Bật kết nối.".into();
        }
        format!("Địa chỉ mở trên điện thoại:\n{}\n\nMã ghép: {} {}", t.url, &code[..4], &code[4..])
    }
}

fn home(r: &mut Req, w: &mut Resp) {
    if is_local(r) {
        return w.text("HRemote đang chạy. Mở cửa sổ của nó từ biểu tượng cạnh đồng hồ.");
    }
    w.bytes("text/html; charset=utf-8", PAGE.replace("{{version}}", VERSION).as_bytes());
}

#[cfg(test)]
impl Server {
    pub fn forget_viewers(&self) {
        self.m.lock().viewers.clear();
    }
}
