//! Khởi động HRemote: đọc tham số, giành cổng, rồi chạy các phần nền.

use crate::apps::APP_LINGER;
use crate::base::*;
use crate::borrow::SIZE_LINGER;
use crate::desktop::{TAP_AFTER, TAP_REST};
use crate::guard::{guard, keep_guard, EXIT_ASKED, GUARD_AFTER, QUIET};
use crate::http::Service;
use crate::net::{Body, Client};
use crate::online::{arrive, RELEASE_EVERY};
use crate::server::{Server, VERSION};
use crate::update::{running, watch, KEEP};
use crate::{journal, sys};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

#[derive(Default)]
struct Flags {
    port: Option<u16>,
    photos: Option<PathBuf>,
    data: Option<PathBuf>,
    hidden: bool,
    watch: String,
    exe: String,
    shown: bool,
    guard: u32,
    guarded: u32,
    tools: Option<PathBuf>, // tệp khóa của nhân HRemote 4: chạy làm phần phụ của nó
    parent: u32,
}

/// Đọc tham số viết kiểu "-port 8787" hoặc "-port=8787", như bản viết bằng Go, vì hai bản
/// mở lẫn nhau khi cập nhật.
fn read_flags(args: &[String]) -> Res<Flags> {
    let mut f = Flags::default();
    let mut it = args.iter();
    let mut keep = vec![];
    while let Some(a) = it.next() {
        let bad = || err(format!("tham số không đúng: {a}"));
        let name = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).ok_or_else(bad)?;
        let (name, mut value) = match name.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (name, None),
        };
        if let "hidden" | "shown" = name {
            let on = !matches!(value.as_deref(), Some("false" | "0" | "f" | "F" | "FALSE" | "False"));
            *(if name == "hidden" { &mut f.hidden } else { &mut f.shown }) = on;
            continue;
        }
        if value.is_none() {
            value = it.next().cloned();
        }
        let v = value.ok_or_else(bad)?;
        match name {
            "port" => f.port = Some(v.parse().map_err(|_| bad())?),
            "photos" => f.photos = Some(v.clone().into()),
            "data" => f.data = Some(v.clone().into()),
            "watch" => f.watch = v.clone(),
            "exe" => f.exe = v.clone(),
            "guard" => f.guard = v.parse().map_err(|_| bad())?,
            "tools" => f.tools = Some(v.clone().into()),
            "parent" => f.parent = v.parse().map_err(|_| bad())?,
            "guarded" => f.guarded = v.parse().map_err(|_| bad())?,
            _ => return Err(bad()),
        }
        if matches!(name, "port" | "photos" | "data") {
            keep.extend([format!("-{name}"), v]);
        }
    }
    let _ = KEEP.set(keep);
    Ok(f)
}

fn folder(var: &str, or: &str) -> Res<PathBuf> {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(v) => Ok(v.into()),
        None if cfg!(windows) => Err(err(format!("không thấy thư mục {var}"))),
        None => Ok(PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(or)),
    }
}

pub fn home_dir() -> Res<PathBuf> {
    folder(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, "")
}

/// Gửi lệnh cho bản HRemote đang chạy.
fn tell(base: &str, command: &str) {
    let _ = Client::limit(secs(2)).send(&Ctx::new(), "POST", &format!("{base}/api/{command}"), &[("Origin", base)], Body::None);
}

fn listen(base: &str, port: u16) -> Res<Option<TcpListener>> {
    let first = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => return Ok(Some(l)),
        Err(e) => e,
    };
    // Bản đang chạy có thể đang bận, nên hỏi vài lần rồi mới chịu thua.
    if let Some(ver) = (0..3).find_map(|_| running(base)) {
        if ver == VERSION {
            log!("đã có bản đang chạy, chỉ mở cửa sổ");
            tell(base, "show");
            return Ok(None);
        }
        // Bản khác đang chạy: thay bằng bản này.
        log!("thay bản đang chạy: {ver}");
        tell(base, "quit");
        if sys::autostart() {
            let _ = sys::set_autostart(true); // lần đăng nhập sau phải mở bản này, không phải bản cũ
        }
        for _ in 0..20 {
            if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
                return Ok(Some(l));
            }
            std::thread::sleep(ms(250));
        }
    }
    Err(err(format!("cổng {port} đang bị chương trình khác dùng: {first}")))
}

/// Trả về true khi người dùng cho thoát.
fn run(args: &[String]) -> Res<bool> {
    let f = read_flags(args)?;
    let conf = folder(if cfg!(windows) { "APPDATA" } else { "XDG_CONFIG_HOME" }, ".config")?;
    let port = f.port.unwrap_or(8787);
    let photos = match f.photos {
        Some(p) => p,
        None => home_dir()?.join("Pictures").join("HRemote"),
    };
    let data = f.data.unwrap_or_else(|| conf.join("HRemote"));
    if let Some(key) = f.tools {
        QUIET.store(true, Ordering::SeqCst); // không hiện hộp thoại lỗi: HRemote 4 sẽ tự mở lại
        let port = f.port.unwrap_or(crate::tools::TOOLS_PORT);
        return crate::tools::run_tools(key, port, &photos, &data, &conf.join("HRemote"), f.parent).map(|_| false);
    }
    let base = format!("http://localhost:{port}");
    if !f.watch.is_empty() {
        return watch(&base, &f.watch, &f.exe, &data, f.shown).map(|_| false);
    }
    if f.guard != 0 {
        return guard(&base, &data, f.guard).map(|_| false);
    }
    let crash = journal::start(&data);
    log!("HRemote {VERSION} khởi động");
    let Some(ln) = listen(&base, port)? else { return Ok(false) };
    let mut s = Server::new(sys::new_desktop()?, &photos, &data, port)?;
    s.crash = crash;
    if f.guarded != 0 {
        // Lần chạy trước dừng giữa chừng.
        QUIET.store(true, Ordering::SeqCst);
        *TAP_AFTER.lock() = Some(Instant::now() + TAP_REST);
        log!("lần trước dừng giữa chừng, {} phút đầu chưa chụp qua card đồ họa", TAP_REST.as_secs() / 60);
        sys::release_stuck();
    }
    s.recall_ours();
    s.from = arrive(&data);
    if let Ok(cache) = folder(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CACHE_HOME" }, ".cache") {
        s.stash_dir = cache.join("HRemote").join("Clip");
    }
    let updated = s.from.is_some();
    let s = Arc::new(s);
    let back = |name: &str, f: fn(&Arc<Server>)| {
        let s = s.clone();
        go(name, move || f(&s));
    };
    let (p, crashed) = (s.present.clone(), f.guarded != 0);
    go("trình chiếu", move || p.recall(crashed));
    back("dọn tệp tạm", |s| loop {
        s.stash().clean(secs(24 * 3600));
        std::thread::sleep(secs(3600));
    });
    back("việc mỗi giây", |s| loop {
        std::thread::sleep(secs(1));
        s.ctl.release_idle(secs(5));
        s.relock();
        s.apps.expire(APP_LINGER);
    });
    back("cỡ màn hình", |s| loop {
        std::thread::sleep(ms(200));
        if s.sizes.gone() {
            s.apps.expire(secs(0)); // cửa sổ ứng dụng được trả về trước khi đổi cỡ màn hình
        }
        s.sizes.tick(SIZE_LINGER);
    });
    sys::fine_timer();
    let show = sys::start_panel(&s, !f.hidden);
    {
        let mut h = s.hooks.lock();
        h.show = show;
        h.watched = Arc::new(sys::yield_views);
    }
    let failed = Arc::new(parking_lot::Mutex::new(None));
    let me = s.clone();
    let (why, quit) = (failed.clone(), s.quit.clone());
    let srv = Service::start(ln, Arc::new(move |r, w| me.handle(r, w)), move |e| {
        *why.lock() = Some(e);
        quit.set();
    });
    let (pid, wait) = (f.guarded, if updated { GUARD_AFTER } else { secs(0) });
    go("giữ tiến trình canh", move || keep_guard(pid, wait));
    back("giữ kết nối", |s| s.keep_reachable());
    back("giữ máy thức", |s| sys::stay_awake(&|| s.settings.get()));
    back("tìm bản mới trong Downloads", |s| s.look_for_updates(sys::download_dir()));
    back("tìm bản mới trên GitHub", |s| s.follow_releases(&s.release_page, RELEASE_EVERY, secs(15)));
    let _tray = sys::start_tray(&s);
    go("mốc thời gian", || {
        // Các mốc này cho biết chương trình bị dừng lúc nào nếu không kịp ghi lý do.
        let start = Instant::now();
        for at in [3, 6, 10, 30, 120] {
            std::thread::sleep((start + secs(at)).saturating_duration_since(Instant::now()));
            log!("vẫn chạy sau {at} giây");
        }
    });
    s.quit.wait_forever();
    if let Some(e) = failed.lock().take() {
        return Err(e);
    }
    log!("thoát theo yêu cầu");
    let _ = s.trials.finish(false);
    s.apps.close();
    s.sizes.close(secs(3));
    std::thread::sleep(ms(300)); // để trang nhận xong phản hồi
    srv.stop();
    s.present.stop(); // trả lại chế độ màn hình
    Ok(true)
}

/// Chạy cả chương trình và trả về mã thoát.
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(r) = sys::lock_role(&args) {
        return r.is_err() as i32; // chạy quyền cao: không ghi tệp của người dùng
    }
    journal::catch_panics();
    #[cfg(windows)]
    sys::catch_faults();
    if sys::stage_role(&args) {
        return 0;
    }
    match run(&args) {
        Ok(true) => EXIT_ASKED as i32,
        Ok(false) => 0,
        Err(e) => {
            log!("dừng vì lỗi: {e}");
            if !QUIET.load(Ordering::SeqCst) {
                sys::show_error(&e.text); // hộp thoại sẽ giữ tiến trình lại, không ai mở lại được
            }
            1
        }
    }
}
