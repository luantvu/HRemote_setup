//! Chép tệp giữa hai máy và tiến độ của nó. Tiến độ hiện ở hai nơi: một thẻ nằm trên hình
//! của máy đích, và ngay trên nút của cửa sổ ở thanh tác vụ, vì trong lúc chờ người dùng
//! thường đã mở File Explorer hoặc ứng dụng khác che mất cửa sổ này.

use super::os::*;
use super::skin::*;
use super::view::*;
use super::view_panel::*;
use crate::base::*;
use crate::desktop::rect;
use crate::files::{gather, size_text, Bundle};
use crate::progress::{percent_of, progress_text, Pace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Bộ tệp lớn hơn mức này chờ người dùng bấm Gửi hoặc Nhận, vì họ có thể chép nó chỉ để
/// dùng trên một máy.
const AUTO_SIZE: i64 = 500 << 20;
/// Cỡ nhỏ đến mức lệnh dán cứ chờ tệp sang xong rồi tự chạy.
const AUTO_WAIT: i64 = 8 << 20;
/// Chép nhanh hơn mức này thì không hiện thẻ cho khỏi nháy.
const CARD_DELAY: u64 = 300;

/// Một lần chép tệp giữa hai máy. Mỗi cửa sổ chỉ có một lần chép.
pub struct Transfer {
    id: u64,
    up: bool, // gửi sang máy đích
    label: String,
    size: i64,
    waiting: bool, // chờ người dùng bấm nút
    ready: bool,   // đã biết tên và dung lượng
    folded: bool,  // người dùng đã thu gọn thẻ tiến trình
    shown: bool,   // thẻ đã hiện ở lần xem gần nhất
    pace: Pace,
    since: Instant,
    done: Arc<AtomicI64>,
    ctx: Ctx,
    run: Option<Box<dyn FnOnce() + Send>>,
}

/// Phần của một lần chép mà luồng đang chép giữ.
#[derive(Clone)]
struct Work {
    id: u64,
    ctx: Ctx,
    done: Arc<AtomicI64>,
}

impl Work {
    fn moved(&self, n: usize) {
        self.done.fetch_add(n as i64, Ordering::Relaxed);
    }
}

impl Transfer {
    fn new(up: bool, ctx: &Ctx) -> Transfer {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Transfer {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            up,
            label: String::new(),
            size: 0,
            waiting: false,
            ready: false,
            folded: false,
            shown: false,
            pace: Pace::default(),
            since: Instant::now(),
            done: Arc::default(),
            ctx: ctx.with_cancel(),
            run: None,
        }
    }

    fn work(&self) -> Work {
        Work { id: self.id, ctx: self.ctx.clone(), done: self.done.clone() }
    }

    fn moved(&self) -> i64 {
        self.done.load(Ordering::Relaxed)
    }

    fn percent(&self) -> i32 {
        percent_of(self.moved(), self.size)
    }

    fn verb(&self) -> &'static str {
        if self.up { "Đang gửi" } else { "Đang nhận" }
    }

    /// Thẻ có hiện cho lần chép này không.
    fn carded(&self, full: bool) -> bool {
        if self.folded {
            return false;
        }
        if self.waiting {
            // toàn màn hình thì chỉ hỏi một lúc, sau đó nút nằm ở bộ điều khiển góc
            return !full || self.since.elapsed() < secs(10);
        }
        self.shown || self.since.elapsed() > ms(CARD_DELAY)
    }
}

/// Nói vì sao chép dở; khác với hình, tệp không tự chép lại.
fn why_stopped(e: &Error) -> String {
    if e.offline() {
        "Mất kết nối giữa hai máy, hãy chép lại".into()
    } else {
        sentence(&e.text)
    }
}

impl View {
    /// Thay lần chép đang có bằng j.
    fn begin(&self, j: Transfer) {
        let old = {
            let mut m = self.m.lock();
            (m.result, m.toast) = (None, None); // câu báo của lần trước không còn đúng
            m.job.replace(j)
        };
        if let Some(j) = old {
            j.ctx.cancel();
        }
        self.repaint();
    }

    pub fn stop_job(&self) -> Option<Transfer> {
        let j = self.m.lock().job.take();
        if let Some(j) = &j {
            j.ctx.cancel();
        }
        j
    }

    /// Dừng lần chép đang dở vì có nội dung mới thay cho nó.
    pub fn drop_job(&self) {
        if let Some(j) = self.stop_job().filter(|j| j.ready && !j.waiting) {
            self.say_for(format!("Đã dừng chép {} vì có nội dung khác vừa được chép", j.label), 8);
        }
    }

    /// Kết thúc lần chép w và báo kết quả, trừ khi nó đã bị thay hoặc bị dừng. Lần chép đã
    /// hiện thẻ thì báo ngay trên thẻ, lần chép nhanh chỉ có một dòng ngắn.
    fn finish(&self, w: &Work, title: String, detail: String, bad: bool) {
        w.ctx.cancel();
        let card = {
            let mut m = self.m.lock();
            let Some(j) = m.job.take_if(|j| j.id == w.id) else { return };
            let card = j.shown || j.folded || bad;
            if card {
                m.toast = None;
                m.result = Some(Outcome { title: title.clone(), detail: detail.clone(), bad, end: Instant::now() + secs(12) });
            }
            card
        };
        if card {
            self.repaint();
        } else {
            self.say_for(format!("{title}. {detail}"), 10);
        }
        if front() != self.wnd() {
            flash(self.wnd());
        }
    }

    /// Chạy lần chép đang chờ, nếu có.
    pub fn start_job(&self) {
        let run = {
            let mut m = self.m.lock();
            m.job.as_mut().filter(|j| j.waiting).and_then(|j| {
                (j.waiting, j.since) = (false, Instant::now());
                j.run.take()
            })
        };
        if let Some(run) = run {
            go("chép tệp", run);
        }
    }

    /// Giữ lại lệnh dán khi tệp chưa sang đủ. Bộ nhớ tạm của máy đích lúc đó đang trống nên
    /// dán cũng không ra gì.
    pub fn hold_paste(&self) -> bool {
        if !self.m.lock().job.as_ref().is_some_and(|j| j.up && j.ready && j.size > AUTO_WAIT) {
            return false;
        }
        self.start_job();
        self.say_for("Tệp đang được gửi sang. HRemote sẽ báo khi dán được", 3);
        true
    }

    pub fn push_files(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let j = Transfer::new(true, &self.ctx);
        let w = j.work();
        self.begin(j);
        let arrived = self.c.hold_pastes();
        let v = self.clone();
        go("gửi tệp", move || {
            let (b, mut e) = match gather(&w.ctx, &paths) {
                Ok(b) => (b, None),
                Err((b, e)) => (b, Some(e)),
            };
            if let Err(other) = v.c.start_files(&w.ctx, b.size) {
                e.get_or_insert(other);
            }
            if let Some(mut e) = e {
                if e.kind == Kind::OldFiles {
                    e.text += ". Nội dung cũ vẫn còn ở máy kia, đừng dán";
                }
                return v.finish(&w, "Chưa gửi được tệp".into(), why_stopped(&e), true);
            }
            let (label, size) = (b.label.clone(), b.size);
            let run = {
                let (v, w) = (v.clone(), w.clone());
                move || match v.c.send_files(&w.ctx, &b, &|n| w.moved(n)) {
                    Err(e) => v.finish(&w, format!("Chưa gửi được {}", b.label), why_stopped(&e), true),
                    Ok(()) => {
                        let how = format!("Bấm Ctrl + V trong cửa sổ này để dán vào {}", v.c.name);
                        v.finish(&w, format!("Đã gửi {}", b.label), how, false)
                    }
                }
            };
            let wait = size > AUTO_SIZE;
            let mut run = Some(run);
            if let Some(j) = v.m.lock().job.as_mut().filter(|j| j.id == w.id) {
                (j.label, j.size, j.ready, j.waiting, j.since) = (label, size, true, wait, Instant::now());
                if wait {
                    j.run = run.take().map(|r| Box::new(r) as _);
                }
            }
            v.repaint();
            let arrived = (size <= AUTO_WAIT).then_some(arrived);
            if let Some(run) = run.filter(|_| !wait) {
                run();
            }
            drop(arrived);
        });
    }

    /// Làm trống bộ nhớ tạm của máy này để không dán nhầm nội dung cũ.
    fn clear_local(&self) -> u32 {
        let mut m = self.clip.lock();
        let _ = self.d.clear_clip();
        m.known = self.d.clip_seq();
        m.known
    }

    pub fn pull_files(self: &Arc<Self>, b: Bundle, seq: u32) {
        let mine = self.clear_local();
        if !b.error.is_empty() {
            return self.say_for(b.error, 8);
        }
        if let Err(e) = self.s.stash().room(b.size) {
            return self.say_for(e.text, 8);
        }
        let wait = b.size > AUTO_SIZE;
        let mut j = Transfer { label: b.label.clone(), size: b.size, ready: true, waiting: wait, ..Transfer::new(false, &self.ctx) };
        let (v, w) = (self.clone(), j.work());
        let run = move || {
            let put = |paths: &[PathBuf]| {
                let mut m = v.clip.lock();
                if v.d.clip_seq() != mine {
                    return Err(err("bạn vừa chép nội dung khác"));
                }
                let r = v.d.copy_files(paths);
                m.known = v.d.clip_seq();
                r
            };
            match v.c.fetch_files(&w.ctx, seq, &|n| w.moved(n), |r| v.s.stash().receive(r, put)) {
                Err(e) => v.finish(&w, format!("Chưa nhận được {}", b.label), why_stopped(&e), true),
                Ok(()) => v.finish(&w, format!("Đã nhận {}", b.label), "Bấm Ctrl + V trên máy này để dán".into(), false),
            }
        };
        if wait {
            j.run = Some(Box::new(run));
            self.begin(j);
        } else {
            self.begin(j);
            go("nhận tệp", run);
        }
    }
}

/* ---- thanh tác vụ của Windows ---- */

const TASKBAR: GUID = guid(0x56fdf344, 0xfd6d, 0x11d0, [0x95, 0x8a, 0x00, 0x60, 0x97, 0xc9, 0xa0, 0x90]);
const TASKBAR3: GUID = guid(0xea1afb91, 0x9e28, 0x4b86, [0x90, 0xe9, 0x9e, 0x9f, 0x8a, 0x5e, 0xef, 0xaf]);

/// Chỉ dùng trong luồng của cửa sổ. Thiếu nó thì vẫn chép bình thường.
#[derive(Default)]
pub struct Taskbar {
    tried: bool,
    list: Option<Com>,
    now: (TBPFLAG, i32),
}

impl Taskbar {
    fn show(&mut self, w: Wnd, state: TBPFLAG, percent: i32) {
        if (state, percent) == self.now {
            return;
        }
        self.now = (state, percent);
        if !std::mem::replace(&mut self.tried, true) {
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
            self.list = Com::create(&TASKBAR, &TASKBAR3).filter(|t| t.call(3, &[]) == 0); // HrInit
        }
        let Some(t) = &self.list else { return };
        t.call(10, &[w, state as usize]); // SetProgressState
        if matches!(state, TBPF_NORMAL | TBPF_PAUSED | TBPF_ERROR) {
            t.call(9, &[w, percent as usize, 100]); // SetProgressValue
        }
    }
}

/// Nháy nút ở thanh tác vụ khi chép xong mà người dùng đang ở cửa sổ khác.
fn flash(w: Wnd) {
    let info = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd: hw(w),
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: 3,
        dwTimeout: 0,
    };
    unsafe { FlashWindowEx(&info) };
}

/* ---- thẻ tiến trình ---- */

/// Những gì thẻ tiến trình đang hiện.
pub struct JobCard {
    title: String,
    detail: String,
    percent: Option<i32>, // None: không vẽ thanh
    bad: bool,
    buttons: Vec<Btn>,
}

const STOP: Btn = Btn::new(Do::Stop, "Dừng");
const SKIP: Btn = Btn::new(Do::Stop, "Bỏ qua");

impl Win {
    pub fn job_card(&self) -> Option<JobCard> {
        let name = &self.v.c.name;
        let m = self.v.m.lock();
        let Some(j) = &m.job else {
            return m.result.as_ref().map(|o| JobCard {
                title: o.title.clone(),
                detail: o.detail.clone(),
                percent: (!o.bad).then_some(100),
                bad: o.bad,
                buttons: vec![Btn::new(Do::Done, "Đóng")],
            });
        };
        if !j.carded(self.full.get()) {
            return None;
        }
        let (button, way) = if j.up { ("Gửi", format!("sang {name}")) } else { ("Nhận", format!("từ {name}")) };
        let card = |title: String, detail: String, percent, buttons| Some(JobCard { title, detail, percent, bad: false, buttons });
        if !j.ready {
            return card("Đang xem các tệp vừa chép".into(), format!("Để gửi {way}"), None, vec![STOP]);
        }
        if j.waiting {
            let detail = format!("{}, bấm {button} để chuyển {way}", size_text(j.size));
            return card(format!("Đã chép {}", j.label), detail, None, vec![Btn::new(Do::Send, button).lit(true), SKIP]);
        }
        let detail = progress_text(j.moved(), j.size, j.pace.speed);
        card(format!("{} {}", j.verb(), j.label), detail, Some(j.percent()), vec![Btn::new(Do::Fold, "Thu gọn"), STOP])
    }

    /// Các nút của lần chép nằm trên thanh đầu cửa sổ hoặc bộ điều khiển góc, khi không có
    /// thẻ.
    pub fn job_buttons(&self) -> Vec<Btn> {
        let m = self.v.m.lock();
        match &m.job {
            Some(j) if (j.waiting || j.folded) && !j.carded(self.full.get()) => {
                if !j.waiting {
                    vec![Btn::new(Do::Unfold, "Tiến trình"), STOP]
                } else {
                    vec![Btn::new(Do::Send, if j.up { "Gửi" } else { "Nhận" }).lit(true), SKIP]
                }
            }
            _ => vec![],
        }
    }

    pub fn job_layer(&self, w: i32, top: i32, c: JobCard) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let (cw, ch) = (px(480).min(w - px(24)), px(if c.percent.is_some() { 84 } else { 68 }));
        let (buttons, right) = self.chips(c.buttons, cw - px(12), px(12), px(40));
        let list = buttons.clone();
        let draw = move |v: &Win, s: &mut Surface| {
            v.card(s, cw, ch, px(16));
            let (left, mut title) = (px(16), 0);
            if let Some(p) = c.percent {
                title = v.width("100%", k.bold) + px(10);
                s.text(&format!("{p}%"), rect(left, px(10), title, px(24)), k.bold, ACCENT, LEFT);
            }
            let ink = if c.bad { BAD } else { INK };
            s.text(&c.title, rect(left + title, px(10), right - left - title, px(24)), k.bold, ink, LEFT);
            s.text(&c.detail, rect(left, px(34), right - left, px(22)), k.small, SOFT, LEFT);
            if let Some(p) = c.percent {
                let full = cw - 2 * left;
                s.round(left, px(66), full, px(6), px(3), PRESS);
                if p > 0 {
                    s.round(left, px(66), (full * p / 100).max(px(6)), px(6), px(3), ACCENT);
                }
            }
            v.draw_chips(s, &list);
        };
        Layer { at: rect((w - cw) / 2, top, cw, ch), draw: Box::new(draw), buttons, card: true, live: true }
    }

    /// Số hiện ở thanh đầu cửa sổ và bộ điều khiển góc khi thẻ đã thu gọn.
    pub fn job_percent(&self) -> Option<i32> {
        let m = self.v.m.lock();
        m.job.as_ref().filter(|j| j.folded && j.ready && !j.waiting).map(Transfer::percent)
    }

    /// Dòng ngắn trên thanh đầu cửa sổ khi thẻ tiến trình đã thu gọn.
    pub fn job_brief(&self) -> Option<String> {
        let m = self.v.m.lock();
        m.job.as_ref().filter(|j| j.folded).map(|j| format!("{} {}: {}%", j.verb(), j.label, j.percent()))
    }

    pub fn fold(&self, on: bool) {
        if let Some(j) = &mut self.v.m.lock().job {
            j.folded = on;
        }
    }

    /// Chạy bốn lần mỗi giây: đo tốc độ, vẽ lại tiến độ, cập nhật thanh tác vụ.
    pub fn tick(&self) {
        let (mut all, mut state, mut percent) = (false, TBPF_NOPROGRESS, 0);
        let busy = {
            let mut m = self.v.m.lock();
            if m.result.take_if(|o| Instant::now() > o.end).is_some() {
                all = true;
            } else if m.result.as_ref().is_some_and(|o| o.bad) {
                (state, percent) = (TBPF_ERROR, 100);
            }
            if let Some(j) = &mut m.job {
                (state, percent) = if !j.ready {
                    (TBPF_INDETERMINATE, 0)
                } else if j.waiting {
                    (TBPF_PAUSED, 100)
                } else {
                    j.pace.sample(Instant::now(), j.moved());
                    (TBPF_NORMAL, j.percent())
                };
                let on = j.carded(self.full.get());
                all |= std::mem::replace(&mut j.shown, on) != on;
            }
            m.job.is_some()
        };
        // Lấy hẳn ra vì lệnh COM có thể gọi lại cửa sổ này.
        let mut t = self.task.take();
        t.show(self.wnd, state, percent);
        *self.task.borrow_mut() = t;
        if all {
            return self.redraw(None);
        }
        if busy {
            for l in self.layers_now().iter().filter(|l| l.live) {
                self.redraw(Some(l.at));
            }
        }
    }
}
