//! Tiến trình con phủ máy chiếu. Nó không mở cổng, không đọc cài đặt của HRemote, chỉ làm
//! theo lệnh ở stdin.

use super::backdrop::BackdropArt;
use super::cast::{Caster, CAST_EVERY};
use super::desk::dpi_aware;
use super::display::WindowsScreens;
use super::os::*;
use super::pane::PaneCaster;
use super::seat::Seat;
use super::skin::*;
use crate::base::*;
use crate::desktop::Rect;
use crate::present::area::Pane;
use crate::present::seat::SeatOrder;
use crate::present::{give_back, read_events, read_record, Say, Screens, Stage, StageEvent, StageOrder};
use chrono::Local;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const STAGE_ARG: &str = "-present-stage";

const WM_LOOK: u32 = WM_APP + 1; // có lệnh mới
const WM_LEAVE: u32 = WM_APP + 2;
pub const ORPHAN_LIFE: Duration = Duration::from_secs(30);
const GOODBYE: chrono::Duration = chrono::Duration::seconds(3);
const TIMER_STAGE: usize = 1;
const TIMER_CAST: usize = 2;
pub const TIMER_SEAT: usize = 3;

/// Cửa sổ luôn ở trên cùng, không có trên thanh tác vụ, không giành bàn phím.
pub const NO_STEAL: u32 = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

/// Mở tiến trình con. Lỗi nặng của nó được ghi vào nhật ký chung.
pub fn launch_stage(dir: &Path, token: &str, key: &str, say: Say) -> Res<Stage> {
    let mut c = Command::new(std::env::current_exe()?);
    c.args([STAGE_ARG, token, key]).arg(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let (orders, out, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let child = Arc::new(Mutex::new(child));
    let dying = child.clone();
    go("nghe tiến trình chiếu", move || {
        let words = errors.map(|r| std::thread::spawn(move || end_of(r)));
        if let Some(out) = out {
            read_events(out, &*say);
        }
        let end = loop {
            match child.lock().try_wait() {
                Ok(None) => {}
                end => break end,
            }
            std::thread::sleep(ms(20));
        };
        if !matches!(&end, Ok(Some(s)) if s.success()) {
            let words = words.and_then(|t| t.join().ok()).unwrap_or_default();
            log!("trình chiếu: tiến trình con dừng: {end:?}\n{words}");
        }
        say(None);
    });
    let kill = Box::new(move || drop(dying.lock().kill()));
    Ok(Stage { orders: orders.map(|w| Box::new(w) as Box<dyn Write + Send>), kill })
}

/// Phần cuối của những gì r viết ra.
fn end_of(mut r: impl Read) -> String {
    let (mut all, mut b) = (vec![], [0; 4096]);
    while let Ok(n @ 1..) = r.read(&mut b) {
        all.extend_from_slice(&b[..n]);
        all.drain(..all.len().saturating_sub(4096));
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Chạy phần của tiến trình con; false là HRemote bình thường.
pub fn stage_role(args: &[String]) -> bool {
    let [arg, token, key, dir] = args else { return false };
    if arg != STAGE_ARG {
        return false;
    }
    dpi_aware();
    let sh = Shared::new(token, key, Path::new(dir));
    run(&sh, Box::new(WindowsScreens), std::io::stdin(), Box::new(std::io::stdout()));
    true
}

#[derive(Default)]
pub struct Want {
    order: StageOrder,
    set: bool,                 // đã nhận hình nền đầu tiên
    pub lost: Option<Instant>, // lúc HRemote mất
}

pub struct Shared {
    token: String,
    key: String,
    dir: PathBuf,
    pub wnd: AtomicUsize,
    pub want: Mutex<Want>,
}

impl Shared {
    pub fn new(token: &str, key: &str, dir: &Path) -> Arc<Shared> {
        Arc::new(Shared { token: token.into(), key: key.into(), dir: dir.into(), wnd: AtomicUsize::new(0), want: Mutex::default() })
    }

    fn listen(&self, r: impl Read) {
        let wnd = self.wnd.load(Ordering::SeqCst);
        for line in BufReader::new(r).lines().map_while(Result::ok) {
            let Ok(o) = serde_json::from_str::<StageOrder>(&line) else { continue };
            if o.quit {
                return post(wnd, WM_LEAVE, 0, 0);
            }
            {
                let mut w = self.want.lock();
                (w.order, w.set) = (o, true);
            }
            post(wnd, WM_LOOK, 0, 0);
        }
        // HRemote mất mà không dặn dừng. Vẫn phủ máy chiếu một lúc, vì tiến trình canh thường
        // mở lại HRemote ngay và nó sẽ chiếu tiếp bằng cửa sổ khác.
        self.want.lock().lost = Some(Instant::now());
    }
}

/// Trạng thái của cửa sổ chiếu, chỉ dùng ở luồng của nó.
pub struct Show {
    sh: Arc<Shared>,
    scr: Box<dyn Screens>,
    events: Box<dyn Write>,
    pub wnd: Wnd,
    pub at: Rect, // chỗ đang phủ; w bằng 0 là đang ẩn
    art: BackdropArt,
    drawn: String,         // phút đang hiện trên đồng hồ
    pub others: Vec<Rect>, // các màn hình còn lại
    pub cast: Caster,
    pub pane: PaneCaster,
    pub seat: Seat,
}

struct StageWindow(RefCell<Show>);

pub fn run(sh: &Arc<Shared>, scr: Box<dyn Screens>, orders: impl Read + Send + 'static, events: Box<dyn Write>) {
    let wnd = match popup("HRemoteStage", "HRemote trình chiếu", PLAIN, NO_STEAL, crate::desktop::rect(0, 0, 1, 1), 0) {
        Ok(w) => w,
        Err(e) => {
            log!("tạo cửa sổ chiếu: {e}");
            std::process::exit(1);
        }
    };
    sh.wnd.store(wnd, Ordering::SeqCst);
    let show = Show {
        sh: sh.clone(),
        scr,
        events,
        wnd,
        at: Rect::default(),
        art: BackdropArt::default(),
        drawn: String::new(),
        others: vec![],
        cast: Caster::default(),
        pane: PaneCaster::default(),
        seat: Seat::default(),
    };
    own(wnd, Rc::new(StageWindow(RefCell::new(show))));
    // Đang chiếu thì máy không tự ngủ, không tắt màn hình. Hết tiến trình là hết giữ.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
    let me = sh.clone();
    go("nhận lệnh chiếu", move || me.listen(orders));
    timer(wnd, TIMER_STAGE, 1000);
    pump(|_| false);
}

impl Window for StageWindow {
    fn handle(&self, wnd: Wnd, msg: u32, a: usize, _: isize) -> Option<isize> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_SETCURSOR => {
                unsafe { SetCursor(std::ptr::null_mut()) }; // con trỏ lạc sang máy chiếu thì không hiện
                return Some(1);
            }
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATEANDEAT as isize),
            WM_CLOSE => return Some(0), // Alt + F4 không được làm lộ màn hình làm việc
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return Some(0);
            }
            WM_LOOK | WM_LEAVE | WM_DISPLAYCHANGE | WM_TIMER | WM_PAINT => {}
            _ => return None,
        }
        let Ok(mut s) = self.0.try_borrow_mut() else { return Some(0) }; // đang dở việc khác, Windows sẽ nhắc lại
        match msg {
            WM_LOOK => {
                s.cover();
                s.follow();
                s.redraw();
            }
            WM_LEAVE => s.leave(),
            WM_DISPLAYCHANGE => s.cover(),
            WM_PAINT => painting(wnd, |dc, _| s.paint(dc)),
            _ => match a {
                TIMER_SEAT => s.settle(),
                TIMER_CAST if s.pane.on.wnd != 0 => s.watch(),
                TIMER_CAST => s.capture(),
                _ => s.tick(),
            },
        }
        Some(0)
    }
}

impl Show {
    /// Trả mọi thứ về chỗ cũ rồi đóng cửa sổ.
    fn leave(&mut self) {
        self.stand();
        self.cast.close();
        self.pane.close();
        destroy(self.wnd);
    }

    /// Phủ đúng máy chiếu, hoặc ẩn đi khi nó bị rút, để không che màn hình khác.
    fn cover(&mut self) {
        if !self.sh.want.lock().set {
            return;
        }
        let mut at = Rect::default();
        self.others.clear();
        for o in self.scr.outlets() {
            if o.key == self.sh.key && !o.primary {
                at = o.at;
            } else {
                self.others.push(o.at);
            }
        }
        let was = std::mem::replace(&mut self.at, at);
        if at.w == 0 {
            if was.w != 0 {
                self.mark(false);
                place(self.wnd, 0, at, SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
            }
            return;
        }
        // Gọi lại mỗi giây: cửa sổ khác cũng có thể tự đặt mình lên trên cùng.
        let after = if self.seat.under() { self.seat.o.wnd as Wnd } else { TOP };
        place(self.wnd, after, at, SWP_SHOWWINDOW);
        if (at.w, at.h) != (was.w, was.h) {
            self.redraw();
        }
    }

    pub fn redraw(&self) {
        super::apps::redraw(self.wnd, None);
    }

    /// Vẽ xong ngay, để khi ẩn hình của DWM thì bên dưới đã có sẵn hình cuối.
    pub fn repaint(&mut self) {
        unsafe {
            let dc = GetDC(hw(self.wnd));
            self.paint(dc);
            ReleaseDC(hw(self.wnd), dc);
            ValidateRect(hw(self.wnd), null());
        }
    }

    fn tick(&mut self) {
        self.cover();
        if Local::now().format("%H:%M").to_string() != self.drawn {
            self.redraw();
        }
        let lost = self.sh.want.lock().lost;
        if let Some(at) = lost {
            self.hush();
            return self.alone(at.elapsed());
        }
        let pane = if self.seat.why.is_empty() { self.pane.why } else { self.seat.why };
        let e = StageEvent { away: self.at.w == 0, blind: self.cast.blind, dark: self.cast.dark, pane: pane.into() };
        if let Ok(mut b) = serde_json::to_vec(&e) {
            b.push(b'\n');
            let _ = self.events.write_all(&b).and_then(|_| self.events.flush());
        }
    }

    /// Lo lúc HRemote đã mất: chờ nó quay lại, quá lâu thì tự trả màn hình.
    fn alone(&mut self, d: Duration) {
        match read_record(&self.sh.dir) {
            Some(r) if !r.token.is_empty() && r.token != self.sh.token => {
                // HRemote mới đã chiếu tiếp
                if Local::now() - r.at > GOODBYE {
                    self.leave();
                }
            }
            Some(r) if !r.token.is_empty() => {
                if d > ORPHAN_LIFE {
                    show_window(self.wnd, SW_HIDE);
                    give_back(&self.sh.dir, &*self.scr, r);
                    self.leave();
                }
            }
            _ => self.leave(), // HRemote mới đã trả màn hình
        }
    }

    /// Làm theo lệnh mới nhất về vùng cần chiếu.
    fn follow(&mut self) {
        let StageOrder { area, pane, still, seat, .. } = self.sh.want.lock().order.clone();
        self.sit(seat, still);
        if area != self.cast.asked || pane != self.pane.on {
            let had = self.pane.on.wnd != 0;
            self.cast.close();
            self.pane.close();
            self.pane.on = pane;
            let c = &mut self.cast;
            (c.area, c.asked, c.blind, c.dark) = (area, area, false, false);
            if had {
                self.redraw();
            }
        }
        self.cast.still = still;
        if pane.wnd != 0 {
            timer(self.wnd, TIMER_CAST, CAST_EVERY);
            self.pause(still);
            self.watch();
        } else if area.w == 0 || still {
            unsafe { KillTimer(hw(self.wnd), TIMER_CAST) };
            self.mark(false);
        } else {
            timer(self.wnd, TIMER_CAST, CAST_EVERY);
            self.capture();
        }
    }

    /// Thôi chiếu trực tiếp khi HRemote đã mất, vì không còn ai điều khiển được.
    fn hush(&mut self) {
        if self.cast.area.w == 0 && self.seat.o.wnd == 0 {
            return;
        }
        {
            let o = &mut self.sh.want.lock().order;
            (o.area, o.pane, o.seat) = (Rect::default(), Pane::default(), SeatOrder::default());
        }
        self.follow();
        self.redraw();
    }

    fn paint(&mut self, dc: HDC) {
        let (w, h) = (self.at.w, self.at.h);
        if w == 0 || self.pane.show(dc, w, h) {
            return;
        }
        if self.pane.on.wnd == 0 && (self.seat.show(dc, w, h) || self.cast.show(dc, w, h)) {
            return;
        }
        let Some(mut s) = Surface::new(w, h, BACK) else { return };
        let look = self.sh.want.lock().order.look.clone();
        let now = Local::now();
        self.art.draw(&mut s, &look, now);
        self.drawn = now.format("%H:%M").to_string();
        s.show(dc, 0, 0);
    }
}
