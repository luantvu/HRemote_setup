//! Theo dõi kho phát hành công khai: version.txt ghi số bản mới nhất, cạnh đó là tệp
//! ZIP. Bản tải về vẫn phải có chữ ký của dự án, nên ai chiếm được kho này cũng không
//! cài được chương trình lạ.

use crate::base::*;
use crate::http::{escape, Req, Resp};
use crate::net::Client;
use crate::server::{Server, VERSION};
use crate::update::{newer, open_update, update_key, MAX_UPDATE};
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

pub const RELEASE_PAGE: &str = "https://raw.githubusercontent.com/luantvu/HRemote_setup/main";
pub const RELEASE_EVERY: Duration = Duration::from_secs(600);
const REST_AFTER: Duration = Duration::from_secs(120); // ngừng thao tác từng này thì mới thay bản

static RELEASE_VER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+(\.[0-9]+)+$").unwrap());

/// Nhớ lần thao tác gần nhất, để việc cập nhật không cắt ngang lúc người dùng đang gõ
/// hoặc đang chép tệp.
pub struct WorkMeter(Mutex<(u32, Instant)>);

pub struct Working<'a>(&'a WorkMeter);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        let mut m = self.0 .0.lock();
        *m = (m.0 - 1, Instant::now());
    }
}

impl Default for WorkMeter {
    fn default() -> Self {
        WorkMeter(Mutex::new((0, long_ago())))
    }
}

impl WorkMeter {
    pub fn begin(&self) -> Working<'_> {
        let mut m = self.0.lock();
        *m = (m.0 + 1, Instant::now());
        drop(m);
        Working(self)
    }
    pub fn resting(&self, d: Duration) -> bool {
        let m = self.0.lock();
        m.0 == 0 && m.1.elapsed() >= d
    }
    /// Mọi lệnh gửi đến và việc lấy tệp là thao tác. Xem hình, chờ bộ nhớ tạm là các
    /// lượt hỏi tự động nên không tính.
    pub fn measure(&self, r: &Req) -> Option<Working<'_>> {
        (r.method == "POST" || r.path == "/api/files").then(|| self.begin())
    }
}

/// Việc cập nhật đang tới đâu. Cửa sổ HRemote, điện thoại và máy đang điều khiển đều
/// hiện nó, để người dùng biết vì sao kết nối ngắt vài giây.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    pub stage: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub percent: i32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}

pub const NEWS_CHECK: &str = "check";
pub const NEWS_OFFER: &str = "offer"; // có bản mới nhưng người dùng đã tắt tự cập nhật
pub const NEWS_DOWNLOAD: &str = "download";
pub const NEWS_WAIT: &str = "wait"; // đã tải, chờ lúc rảnh
pub const NEWS_INSTALL: &str = "install";
pub const NEWS_FAIL: &str = "fail";

fn news(stage: &str, version: &str) -> News {
    News { stage: stage.into(), version: version.into(), ..News::default() }
}

impl News {
    pub fn text(&self) -> String {
        let v = &self.version;
        match self.stage.as_str() {
            NEWS_CHECK => "Đang hỏi bản mới".into(),
            NEWS_OFFER => format!("Có bản {v}"),
            NEWS_DOWNLOAD => format!("Đang tải bản {v}: {}%", self.percent),
            NEWS_WAIT => format!("Đã tải bản {v}, sẽ cài khi bạn ngừng dùng"),
            NEWS_INSTALL => format!("Đang cài bản {v}, sẽ tự nối lại sau vài giây"),
            _ => self.note.clone(),
        }
    }
    /// Có nên mời bấm Cập nhật ngay không.
    pub fn can_start(&self) -> bool {
        self.stage == NEWS_OFFER || self.stage == NEWS_WAIT
    }
}

/// Giữ tin cập nhật và yêu cầu "cập nhật ngay" của người dùng.
#[derive(Default)]
pub struct Updater {
    now: Mutex<News>,
    force: Mutex<bool>,
    wake: Signal,
    pub tell: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>, // báo cửa sổ HRemote vẽ lại
}

impl Updater {
    pub fn get(&self) -> News {
        self.now.lock().clone()
    }
    pub fn set(&self, n: News) {
        let same = {
            let mut now = self.now.lock();
            let same = *now == n;
            *now = n;
            same
        };
        let tell = self.tell.lock().clone();
        if let (false, Some(t)) = (same, tell) {
            t();
        }
    }
    pub fn forced(&self) -> bool {
        *self.force.lock()
    }
    pub fn set_force(&self, on: bool) {
        *self.force.lock() = on;
    }
    /// Tin gửi kèm mỗi hình; rỗng khi không có gì để báo.
    pub fn header(&self) -> String {
        let n = self.get();
        if n.stage.is_empty() || n.stage == NEWS_CHECK {
            return String::new();
        }
        escape(&serde_json::to_string(&n).unwrap_or_default())
    }
}

pub fn latest_release(page: &str) -> Res<String> {
    let mut r = Client::limit(secs(15)).get(&Ctx::new(), &format!("{page}/version.txt"))?;
    match r.status {
        200 => {}
        404 => return Err(Error::of(Kind::NoneYet, "chưa có bản phát hành nào")),
        n => return Err(err(format!("GitHub trả lời mã {n}"))),
    }
    let ver = String::from_utf8_lossy(&r.read_max(64)?).trim().to_string();
    if !RELEASE_VER.is_match(&ver) {
        return Err(err("version.txt không ghi số phiên bản"));
    }
    Ok(ver)
}

pub fn fetch_release(page: &str, ver: &str, progress: &dyn Fn(i32)) -> Res<Vec<u8>> {
    let mut r = Client::limit(secs(600)).get(&Ctx::new(), &format!("{page}/HRemote-{ver}.zip"))?;
    if r.status != 200 {
        return Err(err(format!("GitHub trả lời mã {}", r.status)));
    }
    let all = r.length().unwrap_or(0);
    let (mut data, mut b) = (vec![], vec![0u8; 64 << 10]);
    loop {
        let n = r.read(&mut b)?;
        if n == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&b[..n]);
        if data.len() > MAX_UPDATE {
            return Err(err("tệp quá lớn"));
        }
        if all > 0 {
            progress((data.len() as u64 * 100 / all) as i32);
        }
    }
}

/// Trả về phiên bản của lần chạy trước nếu máy vừa lên bản mới hơn.
pub fn arrive(data: &Path) -> Option<String> {
    let path = data.join("last-version.txt");
    let from = std::fs::read_to_string(&path).unwrap_or_default().trim().to_string();
    if from == VERSION {
        return None;
    }
    let _ = std::fs::write(&path, VERSION);
    (RELEASE_VER.is_match(&from) && newer(VERSION, &from)).then_some(from)
}

/// Những gì followReleases nhớ giữa các vòng.
#[derive(Default)]
struct Follow {
    data: Option<(Vec<u8>, String)>, // bản đã tải và phiên bản của nó
    bad: String,                     // bản tải về không dùng được, chờ bản khác
    placed: String,                  // bản vừa giao cho tiến trình trông chừng
    last_error: String,
    next: Option<Instant>,
}

impl Follow {
    fn report(&mut self, e: &Error) {
        // mất mạng cả ngày cũng chỉ ghi một dòng
        if e.text != self.last_error {
            self.last_error = e.text.clone();
            log!("hỏi bản mới: {e}");
        }
    }
    fn give_up(&mut self, up: &Updater, ver: &str, why: String) {
        self.data = None;
        self.bad = ver.into();
        up.set_force(false);
        up.set(News { note: why, ..news(NEWS_FAIL, ver) });
    }
}

impl Server {
    /// Thay bản lúc này có làm phiền ai không. Máy đang mở cửa sổ điều khiển máy khác thì
    /// chờ đóng, vì cập nhật sẽ đóng cửa sổ đó. Máy do HRemote mở khóa thì chờ khóa lại
    /// xong. Đang trình chiếu thì chờ chiếu xong.
    pub fn good_moment(&self) -> bool {
        if self.must_relock() || self.present.holding() {
            return false;
        }
        !crate::sys::controlling() && (self.watching() == 0 || self.work.resting(REST_AFTER)) && self.work.resting(secs(10))
    }

    pub fn must_relock(&self) -> bool {
        self.unlocker.m.lock().ours && !self.settings.get().no_relock
    }

    /// Nút Cập nhật: hỏi bản mới nhất rồi tải và cài luôn, dù bản đang chạy cũ tới đâu.
    /// false là không có gì để cài.
    pub fn update_now(&self, page: &str) -> Res<(String, bool)> {
        let n = self.up.get();
        if n.stage.is_empty() || n.stage == NEWS_FAIL {
            self.up.set(news(NEWS_CHECK, ""));
        }
        let got = latest_release(page);
        match &got {
            Ok(ver) if newer(ver, VERSION) => {
                self.up.set_force(true);
                self.up.wake.set();
                return Ok((format!("Đang cập nhật lên bản {ver}"), true));
            }
            _ => {}
        }
        if self.up.get().stage == NEWS_CHECK {
            self.up.set(News::default());
        }
        match got {
            Err(e) => {
                log!("hỏi bản mới: {e}");
                Err(err("Chưa hỏi được bản mới trên GitHub. Kiểm tra mạng của máy này rồi thử lại."))
            }
            Ok(_) => Ok((format!("Bản {VERSION} đã là bản mới nhất."), false)),
        }
    }

    pub fn start_update(&self, _: &mut Req, w: &mut Resp) {
        match self.update_now(&self.release_page) {
            Err(e) => w.error(502, &e.text),
            Ok((message, started)) => w.json(&serde_json::json!({ "message": message, "started": started })),
        }
    }

    /// Bản ver đã từng không chạy được trên máy này.
    pub fn skipped(&self, ver: &str) -> bool {
        std::fs::read_to_string(self.skip_file()).unwrap_or_default().trim() == ver
    }

    fn check_release(&self, f: &mut Follow, page: &str, force: bool) {
        let ver = match latest_release(page) {
            Ok(v) => v,
            Err(e) => {
                f.report(&e);
                if force {
                    f.give_up(&self.up, "", "Chưa hỏi được bản mới trên GitHub. Hãy thử lại.".into());
                }
                return;
            }
        };
        f.last_error.clear();
        if !newer(&ver, VERSION) || f.data.as_ref().is_some_and(|d| d.1 == ver) || !force && (ver == f.bad || self.skipped(&ver)) {
            return;
        }
        if !force && self.settings.get().no_auto_update {
            self.up.set(news(NEWS_OFFER, &ver));
            return;
        }
        self.up.set(news(NEWS_DOWNLOAD, &ver));
        let got = fetch_release(page, &ver, &|n| self.up.set(News { percent: n, ..news(NEWS_DOWNLOAD, &ver) }));
        let b = match got {
            Ok(b) => b,
            Err(e) => {
                f.report(&err(format!("tải bản {ver}: {e}")));
                return f.give_up(&self.up, "", format!("Chưa tải được bản {ver}. Kiểm tra mạng của máy này rồi thử lại."));
            }
        };
        match open_update(&b, &update_key()) {
            Ok((_, signed)) if signed == ver => {}
            other => {
                log!("bỏ qua bản {ver} trên kho phát hành: {:?}", other.map(|x| x.1));
                return f.give_up(&self.up, &ver, format!("Tệp của bản {ver} trên GitHub không đúng nên HRemote không cài."));
            }
        }
        self.up.set(news(NEWS_WAIT, &ver));
        log!("đã tải bản {ver}, chờ lúc rảnh để cài");
        f.data = Some((b, ver));
    }

    /// Tải bản mới từ kho phát hành rồi chờ lúc rảnh để cài. Khi người dùng bấm Cập nhật
    /// thì hỏi lại ngay và cài không chờ.
    pub fn follow_releases(&self, page: &str, every: Duration, pause: Duration) {
        let mut f = Follow::default();
        loop {
            self.follow_once(&mut f, page, every);
            self.up.wake.take(pause);
        }
    }

    fn follow_once(&self, f: &mut Follow, page: &str, every: Duration) {
        let force = self.up.forced();
        if !f.placed.is_empty() && self.skipped(&f.placed) {
            let p = std::mem::take(&mut f.placed);
            f.give_up(&self.up, &p, format!("Bản {p} không chạy được trên máy này. HRemote đã quay về bản {VERSION}."));
        }
        if force || f.next.is_none_or(|t| Instant::now() >= t) {
            f.next = Some(Instant::now() + every);
            self.check_release(f, page, force);
        }
        let Some((data, have)) = &f.data else { return };
        // Chỉ còn chép tệp dở dang mới giữ được một lần cập nhật do người dùng bấm.
        if force && !self.work.resting(Duration::ZERO) || !force && (self.settings.get().no_auto_update || !self.good_moment()) {
            return;
        }
        if force {
            let _ = std::fs::remove_file(self.skip_file()); // người dùng muốn thử lại cả bản từng không chạy
        } else if self.skipped(have) {
            f.data = None;
            self.up.set(News::default());
            return;
        }
        let have = have.clone();
        match self.install(data) {
            Err(e) if e.kind == Kind::Updating => {}
            Err(e) => {
                log!("cập nhật: {e}");
                f.give_up(&self.up, &have, format!("Chưa cài được bản {have}: {e}"));
            }
            Ok(()) => {
                self.up.set_force(false);
                f.data = None;
                f.placed = have;
            }
        }
    }
}
