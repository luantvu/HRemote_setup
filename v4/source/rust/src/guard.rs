//! HRemote chạy thành hai tiến trình. Tiến trình canh (-guard) chỉ nhìn tiến trình chính:
//! tiến trình chính tự mất, hoặc treo, thì mở lại. Ngược lại, tiến trình chính thấy tiến
//! trình canh mất thì mở tiến trình canh khác. Thoát theo yêu cầu có mã riêng EXIT_ASKED,
//! khi đó tiến trình canh cũng nghỉ; nhờ vậy nút Thoát và việc thay bản mới không bị nó cản.

use crate::base::*;
use crate::http::{Req, Resp};
use crate::net::Client;
use crate::server::{Server, VERSION};
use crate::update::{keep_flags, running};
use serde::Deserialize;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const GUARD_EVERY: Duration = Duration::from_secs(5);
pub const GUARD_MISSES: u32 = 6; // số lần hỏi hỏng liên tiếp mới coi là treo
const GUARD_SETTLE: Duration = Duration::from_secs(600); // chạy được từng này thì quên các lần hỏng trước
pub const GUARD_AFTER: Duration = Duration::from_secs(60); // vừa lên bản mới thì để tiến trình cập nhật trông trước
const ALIVE_WAIT: Duration = Duration::from_secs(3);
const ASK_WAIT: Duration = Duration::from_secs(5);

/// Có tiến trình canh sẽ mở lại chương trình nếu nó dừng vì lỗi.
pub static QUIET: AtomicBool = AtomicBool::new(false);

/// Thời gian chờ trước lần mở lại thứ n, để một lỗi lặp mãi không làm máy bận.
pub fn restart_wait(n: usize) -> Duration {
    secs([1, 5, 15, 60, 300][n.min(4)])
}

/// Tiến trình chính đang được canh. done nhận mã thoát.
pub struct Ward {
    pub done: Receiver<u32>,
    pub kill: Box<dyn Fn() + Send>,
}

pub const EXIT_ASKED: u32 = 10; // người dùng bấm Thoát, hoặc bản khác thay bản này
pub const EXIT_LOGOFF: u32 = 0x40010004; // Windows đặt mã này khi đăng xuất hoặc tắt máy

pub struct Guardian<'a> {
    pub every: Duration,
    pub alive: Box<dyn Fn() -> Res<bool> + 'a>, // hỏi tiến trình chính; true là cửa sổ đang mở
    pub taken: Box<dyn Fn() -> bool + 'a>,      // đã có bản HRemote khác đang chạy
    pub start: Box<dyn Fn(bool) -> Res<Ward> + 'a>,
    pub pause: Box<dyn Fn(usize) + 'a>,
    pub tell: Box<dyn Fn(&str) + 'a>,
}

impl Guardian<'_> {
    /// Chờ tới khi tiến trình chính cần mở lại; None là nó thoát theo yêu cầu. Chỉ đếm
    /// số lần hỏi, không đo giờ, nên máy ngủ rồi thức không bị hiểu là treo.
    fn watch(&self, w: &Ward, open: &mut bool) -> Option<String> {
        let mut misses = 0;
        loop {
            match w.done.recv_timeout(self.every) {
                Ok(EXIT_ASKED | EXIT_LOGOFF) => return None,
                Ok(code) => return Some(format!("dừng đột ngột, mã {code}")),
                Err(RecvTimeoutError::Disconnected) => return Some("dừng đột ngột".into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            match (self.alive)() {
                Ok(now) => {
                    misses = 0;
                    *open = now;
                }
                Err(e) => {
                    misses += 1;
                    if misses >= GUARD_MISSES {
                        (w.kill)();
                        return Some(format!("bị treo: {e}"));
                    }
                }
            }
        }
    }

    pub fn run(&self, mut w: Ward) -> Res<()> {
        let (mut open, mut failed) = (false, 0);
        loop {
            let since = Instant::now();
            let Some(why) = self.watch(&w, &mut open) else { return Ok(()) };
            if since.elapsed() > GUARD_SETTLE {
                failed = 0;
            }
            (self.tell)(&why);
            loop {
                (self.pause)(failed);
                failed += 1;
                if (self.taken)() {
                    return Ok(()); // người dùng vừa tự mở lại; bản đó có tiến trình canh riêng
                }
                match (self.start)(open) {
                    Ok(next) => {
                        w = next;
                        break;
                    }
                    Err(e) => {
                        log!("mở lại HRemote: {e}");
                        if e.kind == Kind::NotFound && failed > 10 {
                            return Err(e); // tệp chương trình đã bị xóa
                        }
                    }
                }
            }
        }
    }
}

pub fn guard(base: &str, data: &Path, pid: u32) -> Res<()> {
    journal_append(&data.join("hremote.log"));
    let w = crate::sys::open_ward(pid)?;
    let exe = std::env::current_exe()?;
    let g = Guardian {
        every: GUARD_EVERY,
        alive: Box::new(|| ask_alive(base)),
        taken: Box::new(|| running(base).is_some()),
        pause: Box::new(|n| std::thread::sleep(restart_wait(n))),
        start: Box::new(|open| {
            let mut c = Command::new(&exe);
            c.args(["-guarded", &std::process::id().to_string()]).args(keep_flags());
            if !open {
                c.arg("-hidden");
            }
            crate::sys::open_ward(c.spawn()?.id())
        }),
        tell: Box::new(|why| {
            log!("HRemote {why}; đang mở lại");
            // Điện thoại hiện tin này trong hai phút sau khi nối lại.
            let _ = std::fs::write(data.join("update-note.txt"), "HRemote trên máy đích gặp lỗi và đã tự khởi động lại.");
        }),
    };
    g.run(w)
}

fn ask_alive(base: &str) -> Res<bool> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Said {
        open: bool,
        stuck: String,
    }
    let mut r = Client::limit(ASK_WAIT).get(&Ctx::new(), &format!("{base}/api/alive")).map_err(|_| err("không trả lời"))?;
    let v: Said = r.json(4096).map_err(|_| err("trả lời sai"))?;
    if v.stuck.is_empty() { Ok(v.open) } else { Err(err(v.stuck)) }
}

/// Giữ cho luôn có một tiến trình canh. pid là tiến trình canh đã mở chương trình này, 0
/// là chưa có.
pub fn keep_guard(mut pid: u32, mut delay: Duration) {
    loop {
        if pid == 0 {
            std::thread::sleep(delay);
            let c = std::env::current_exe()
                .and_then(|exe| Command::new(exe).args(["-guard", &std::process::id().to_string()]).args(keep_flags()).spawn());
            match c {
                Err(e) => {
                    log!("mở tiến trình canh: {e}");
                    std::thread::sleep(secs(60));
                    continue;
                }
                Ok(c) => pid = c.id(),
            }
            QUIET.store(true, Ordering::SeqCst);
        }
        if let Ok(w) = crate::sys::open_ward(pid) {
            let _ = w.done.recv();
        }
        log!("tiến trình canh đã mất, mở lại");
        pid = 0;
        delay = GUARD_EVERY;
    }
}

impl Server {
    /// Phần đang treo, None khi mọi thứ còn chạy.
    pub fn stuck(self: &Arc<Self>, wait: Duration) -> Option<String> {
        // Các phần phải còn trả lời thì HRemote mới dùng được từ xa.
        let probes: [(&str, fn(&Server)); 3] = [
            ("phần chụp màn hình không trả lời", |s| {
                s.desk.monitors();
                s.desk.locked();
            }),
            ("phần kết nối không trả lời", |s| {
                s.watching();
                s.settings.get();
                s.devices.snapshot();
                s.up.get();
            }),
            ("phần bàn phím và chuột không trả lời", |s| drop(s.ctl.m.lock())),
        ];
        let end = Instant::now() + wait;
        let running: Vec<_> = probes
            .into_iter()
            .map(|(name, f)| {
                let (done, me) = (Signal::new(), self.clone());
                let say = done.clone();
                go("thăm dò", move || {
                    f(&me);
                    say.set();
                });
                (name, done)
            })
            .collect();
        for (name, done) in running {
            if !done.wait(end.saturating_duration_since(Instant::now())) {
                return Some(name.into());
            }
        }
        // Cửa sổ treo không cản việc điều khiển từ xa, nên chờ lúc không ai dùng.
        if self.watching() == 0 && self.work.resting(Duration::ZERO) && crate::sys::window_stuck(wait) {
            return Some("cửa sổ không trả lời".into());
        }
        None
    }

    pub fn alive(self: &Arc<Self>, _: &mut Req, w: &mut Resp) {
        let why = self.stuck(ALIVE_WAIT);
        if let Some(why) = &why {
            self.note_stuck(why);
        }
        w.json(&serde_json::json!({ "open": self.open.load(Ordering::SeqCst), "stuck": why.unwrap_or_default() }));
    }

    /// Ghi mọi luồng đang dừng ở đâu, một lần cho mỗi lần chạy, để tìm được nguyên nhân
    /// sau khi chương trình đã được mở lại.
    fn note_stuck(&self, why: &str) {
        self.stuck_once.call_once(|| {
            let path = self.data_dir.join("hang-last.txt");
            log!("có dấu hiệu treo, {why}, chi tiết ở {}", path.display());
            let text = format!("{} HRemote {VERSION}: {why}\n\n{}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), crate::sys::thread_report());
            if let Err(e) = std::fs::write(&path, text) {
                log!("ghi chi tiết treo: {e}");
            }
        });
    }
}
