//! Giữ đường vào máy này: chuyển tiếp của Tailscale mất thì bật lại, chương trình
//! Tailscale bị tắt thì mở lại. Chỉ làm khi người dùng đã từng bật kết nối trên máy này.

use crate::account::Options;
use crate::base::*;
use crate::server::Server;
use crate::tailscale::{TailState, TAIL_DOWN};
use std::time::{Duration, Instant};

pub struct Reviver<'a> {
    pub state: Box<dyn Fn() -> TailState + 'a>,
    pub serve: Box<dyn Fn() -> Res<Option<String>> + 'a>,
    pub gone: Box<dyn Fn() -> bool + 'a>, // chương trình Tailscale không còn chạy
    pub launch: Box<dyn Fn() -> Res<()> + 'a>,
    pub misses: u32,
    pub last: Option<Instant>,
}

pub const REVIVE_EVERY: Duration = Duration::from_secs(300);

impl Reviver<'_> {
    pub fn step(&mut self, o: Options, now: Instant) -> bool {
        let st = (self.state)();
        if st.serving {
            self.misses = 0;
            return true;
        }
        if !o.served {
            return false;
        }
        // Một lần hỏi hỏng chưa nói lên gì: Tailscale có thể đang khởi động.
        self.misses += 1;
        if self.misses < 2 || self.last.is_some_and(|t| now.saturating_duration_since(t) < REVIVE_EVERY) {
            return true;
        }
        if st.problem.is_empty() && !st.url.is_empty() {
            self.last = Some(now);
            let r = (self.serve)();
            log!("kết nối Tailscale bị mất, bật lại: cần đồng ý {}, {}", matches!(r, Ok(Some(_))), how(&r));
        } else if st.problem == TAIL_DOWN && (self.gone)() {
            self.last = Some(now);
            log!("Tailscale không chạy, mở lại: {}", how(&(self.launch)()));
        }
        true
    }
}

impl Server {
    pub fn keep_reachable(&self) {
        let mut v = Reviver {
            state: Box::new(|| self.tail.state()),
            serve: Box::new(|| self.tail.serve()),
            gone: Box::new(crate::sys::tailscale_gone),
            launch: Box::new(crate::sys::launch_tailscale),
            misses: 0,
            last: None,
        };
        loop {
            let o = self.settings.get();
            if v.step(o, Instant::now()) && !o.served {
                let _ = self.settings.change(|o| o.served = true);
            }
            std::thread::sleep(secs(60));
        }
    }
}

/// Có nên giữ máy thức không. Màn hình vẫn tự tắt như thường.
pub fn may_stay_awake(o: Options, plugged: bool) -> bool {
    o.served && !o.may_sleep && plugged
}
