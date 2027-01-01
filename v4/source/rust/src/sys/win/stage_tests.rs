//! Chạy cửa sổ chiếu thật với các màn hình giả, trên màn hình thật của máy đang thử.

use super::apps::{outer, seen_bounds};
use super::backdrop::BackdropArt;
use super::display::monitors_now;
use super::os::*;
use super::skin::{Surface, BACK};
use super::stage::{run, Shared, ORPHAN_LIFE};
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::present::area::Pane;
use crate::present::seat::SeatOrder;
use crate::present::*;
use crate::tests::{eventually, sleep, Dir};
use chrono::Local;
use parking_lot::{Mutex, MutexGuard};
use std::io::{BufRead, BufReader, PipeWriter, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;
use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Các bài này dùng chung màn hình thật, nên lần lượt từng bài.
static SCREEN: Mutex<()> = Mutex::new(());

#[derive(Clone)]
struct Fake(Arc<Mutex<(Vec<Outlet>, String)>>);

impl Fake {
    fn new(l: &[Outlet]) -> Fake {
        Fake(Arc::new(Mutex::new((l.to_vec(), MODE_EXTEND.into()))))
    }
}

impl Screens for Fake {
    fn outlets(&self) -> Vec<Outlet> {
        self.0.lock().0.clone()
    }
    fn plugged(&self) -> Vec<String> {
        self.outlets().into_iter().map(|o| o.key).collect()
    }
    fn mode(&self) -> String {
        self.0.lock().1.clone()
    }
    fn set_mode(&self, m: &str) -> Res<()> {
        self.0.lock().1 = m.into();
        Ok(())
    }
}

fn outlet(key: &str, at: Rect, primary: bool) -> Outlet {
    Outlet { key: key.into(), name: key.into(), at, primary }
}

struct Open {
    sh: Arc<Shared>,
    orders: Option<PipeWriter>,
    heard: Receiver<StageEvent>,
    done: Receiver<()>,
    dir: Dir,
    _alone: MutexGuard<'static, ()>,
}

fn open(scr: &Fake, prepare: impl FnOnce(&Dir)) -> Open {
    let alone = SCREEN.lock();
    let dir = Dir::new();
    prepare(&dir);
    let (orders_in, orders) = std::io::pipe().unwrap();
    let (events_in, events) = std::io::pipe().unwrap();
    let (say, heard) = channel();
    let (end, done) = channel();
    let sh = Shared::new("nay", "epson", &dir);
    let (it, scr) = (sh.clone(), scr.clone());
    std::thread::spawn(move || {
        run(&it, Box::new(scr), orders_in, Box::new(events));
        let _ = end.send(());
    });
    std::thread::spawn(move || {
        for l in BufReader::new(events_in).lines().map_while(Result::ok) {
            let _ = say.send(serde_json::from_str(&l).unwrap());
        }
    });
    Open { sh, orders: Some(orders), heard, done, dir, _alone: alone }
}

impl Open {
    fn send(&mut self, o: StageOrder) {
        let mut b = serde_json::to_vec(&o).unwrap();
        b.push(b'\n');
        self.orders.as_mut().unwrap().write_all(&b).unwrap();
    }
    fn wnd(&self) -> Wnd {
        self.sh.wnd.load(Ordering::SeqCst)
    }
    fn covers(&self, r: Rect) -> bool {
        shown(self.wnd()) && outer(self.wnd()) == r
    }
    fn hears(&self, what: &str, ok: impl Fn(&StageEvent) -> bool) {
        let end = Instant::now() + secs(10);
        loop {
            let e = self.heard.recv_timeout(end.saturating_duration_since(Instant::now()));
            if ok(&e.unwrap_or_else(|_| panic!("chờ mãi không thấy: {what}"))) {
                return;
            }
        }
    }
    fn quit(&mut self) {
        self.send(StageOrder { quit: true, ..StageOrder::default() });
        self.done.recv_timeout(secs(3)).expect("bảo dừng mà không dừng");
    }
}

fn shown(w: Wnd) -> bool {
    unsafe { IsWindowVisible(hw(w)) != 0 }
}

/// Một cửa sổ thật ở luồng riêng, có vòng nhận tin riêng.
fn source(ex: u32, r: Rect) -> Wnd {
    let (say, got) = channel();
    std::thread::spawn(move || {
        say.send(create(ex, "STATIC", "", WS_POPUP | WS_VISIBLE, r, 0, 0)).unwrap();
        pump(|_| false);
    });
    got.recv().unwrap()
}

/// Chia đôi màn hình thật: nửa trái là màn làm việc, nửa phải là máy chiếu.
fn halves() -> (Rect, Rect, Fake) {
    let m = monitors_now()[0].at;
    let work = rect(m.x, m.y, m.w / 2, m.h);
    let show = rect(m.x + m.w / 2, m.y, m.w / 2, m.h);
    (work, show, Fake::new(&[outlet("lap", work, true), outlet("epson", show, false)]))
}

#[test]
fn follows_projector() {
    let lap = outlet("lap", rect(0, 0, 1920, 1080), true);
    let beam = |r| outlet("epson", r, false);
    let first = rect(1920, 0, 1280, 800);
    let scr = Fake::new(&[lap.clone(), beam(first)]);
    let mut o = open(&scr, |_| ());
    o.send(StageOrder { look: Backdrop { org: "Sở".into(), ..Backdrop::default() }, ..StageOrder::default() });
    assert!(!o.heard.recv_timeout(secs(10)).unwrap().away, "không thấy máy chiếu");
    eventually("phủ kín máy chiếu", || o.covers(first));
    scr.0.lock().0 = vec![lap.clone(), outlet("dell", rect(-1920, 0, 1920, 1080), false)];
    eventually("ẩn khi rút dây", || !shown(o.wnd()));
    o.hears("báo mất máy chiếu", |e| e.away);
    let moved = rect(1920, 40, 1024, 768);
    scr.0.lock().0 = vec![lap, beam(moved)];
    eventually("phủ lại theo cỡ mới", || o.covers(moved));
    post(o.wnd(), WM_CLOSE, 0, 0);
    sleep(100);
    assert!(shown(o.wnd()), "Alt + F4 làm lộ màn hình làm việc");
    o.quit();
}

#[test]
fn gives_back_alone() {
    let beam = rect(1920, 0, 1280, 800);
    let scr = Fake::new(&[outlet("lap", rect(0, 0, 1920, 1080), true), outlet("epson", beam, false)]);
    let mut o = open(&scr, |d| {
        let r = ShowRecord { token: "nay".into(), key: "epson".into(), back: "clone".into(), at: Local::now() };
        write_record(d, &r).unwrap();
    });
    o.send(StageOrder::default());
    eventually("phủ kín máy chiếu", || o.covers(beam));
    o.orders = None; // HRemote mất
    sleep(1500);
    assert!(shown(o.wnd()), "HRemote vừa mất mà đã bỏ máy chiếu");
    o.sh.want.lock().lost = Instant::now().checked_sub(2 * ORPHAN_LIFE);
    o.done.recv_timeout(secs(3)).expect("chờ quá lâu mà không tự dừng");
    assert!(read_record(&o.dir).is_none());
    assert_eq!(scr.mode(), "clone", "chưa trả chế độ màn hình cũ");
}

#[test]
fn backdrop_draws() {
    let mut a = BackdropArt::default();
    let look = Backdrop {
        org: "Một tên đơn vị khá dài ".repeat(6),
        meeting: "Họp ".repeat(80),
        logo: "không có.png".into(),
        ..Backdrop::default()
    };
    for (w, h) in [(1920, 1080), (1024, 768), (600, 1000), (304, 171), (1, 1)] {
        let mut s = Surface::new(w, h, BACK).unwrap();
        a.draw(&mut s, &look, Local::now());
        let drawn: Vec<i32> = (0..).zip(s.view()).filter(|(_, c)| **c & 0xFFFFFF != BACK).map(|(i, _)| i % w).collect();
        if w > 300 {
            assert!(!drawn.is_empty(), "không vẽ gì: {w}x{h}");
            assert!(drawn.iter().all(|x| *x != 0 && *x != w - 1), "chữ chạm mép màn hình: {w}x{h}");
        }
    }
    assert!(a.logo.im.is_none(), "tệp logo mất mà vẫn có hình");
}

/// Cửa sổ thật đổi màu trên màn hình thật, cửa sổ chiếu phải hiện đúng.
#[test]
fn casts_area() {
    let (work, show, scr) = halves();
    let mut o = open(&scr, |_| ());
    let h = source(WS_EX_TOPMOST | WS_EX_NOACTIVATE, rect(work.x + 20, work.y + 20, 200, 100));
    let paint = |c: u32| unsafe {
        let dc = GetDC(hw(h));
        Surface::new(200, 100, c).unwrap().show(dc, 0, 0);
        ReleaseDC(hw(h), dc);
    };
    let seen = || {
        let s = Surface::new(1, 1, 0).unwrap();
        s.grab(show.x + show.w / 2, show.y + show.h / 2);
        s.view()[0] & 0xFFFFFF
    };
    let area = rect(work.x + 30, work.y + 30, 160, 80);
    let live = |still| StageOrder { area, still, ..StageOrder::default() };
    let sees = |what, c| {
        eventually(what, || {
            paint(c);
            seen() == c
        })
    };
    paint(0xFF0000);
    o.send(live(false));
    sees("chiếu màu đỏ", 0xFF0000);
    sees("đổi theo màu lục", 0x00FF00);
    o.send(live(true));
    sleep(200);
    paint(0x0000FF);
    sleep(300);
    assert_eq!(seen(), 0x00FF00, "tạm dừng mà hình vẫn đổi");
    o.send(StageOrder::default());
    eventually("nền chờ", || seen() != 0x00FF00 && seen() != 0x0000FF);
    o.send(live(false));
    sees("chiếu tiếp", 0x0000FF);
    paint(0);
    o.hears("báo vùng toàn màu đen", |e| {
        paint(0);
        e.dark
    });
    o.send(StageOrder { area: rect(show.x + 10, show.y, 100, 100), ..StageOrder::default() }); // lấn sang máy chiếu
    o.hears("báo không lấy được hình", |e| e.blind);
    o.quit();
    post(h, WM_CLOSE, 0, 0);
}

/// Dời, đổi cỡ hay che cửa sổ đang chiếu thì máy chiếu vẫn thế, đóng thì về hình nền.
#[test]
fn casts_pane() {
    let (work, show, scr) = halves();
    let mut o = open(&scr, |_| ());
    let at = rect(work.x + 20, work.y + 20, 200, 100);
    let h = source(WS_EX_NOACTIVATE, at);
    let pane = Pane { wnd: h as u64, w: 200, h: 100, crop: rect(0, 0, 200, 100), full: false };
    o.send(StageOrder { area: at, pane, ..StageOrder::default() });
    eventually("phủ kín máy chiếu", || o.covers(show));
    place(h, 0, rect(work.x + 60, work.y + 90, 260, 160), SWP_NOACTIVATE);
    sleep(300);
    assert!(o.covers(show), "dời và đổi cỡ cửa sổ làm hỏng máy chiếu");
    o.hears("vẫn chiếu", |e| e.pane.is_empty());
    show_window(h, SW_HIDE);
    o.hears("báo cửa sổ bị giấu", |e| e.pane == PANE_SMALL);
    show_window(h, SW_SHOWNA);
    o.hears("chiếu lại khi cửa sổ hiện", |e| e.pane.is_empty());
    post(h, WM_CLOSE, 0, 0);
    o.hears("báo cửa sổ đã đóng", |e| e.pane == PANE_GONE);
    assert!(o.covers(show), "đóng cửa sổ làm lộ màn hình phía sau");
    o.quit();
}

/// Đưa hẳn một cửa sổ lên máy chiếu: phủ kín, tạm dừng thì bị che, đóng thì hiện hình
/// nền, dừng chiếu thì về chỗ cũ.
#[test]
fn seats() {
    let (work, show, scr) = halves();
    let home = rect(work.x + 20, work.y + 20, 200, 100);
    let mut o = open(&scr, |_| ());
    let h = source(WS_EX_NOACTIVATE, home);
    let stage = |o: &Open| o.wnd();
    let above = |back: Wnd| {
        let mut first = 0;
        each_window(|w| {
            if w == h || w == back {
                first = w;
            }
            first == 0
        });
        first == h
    };
    let on = |h: Wnd, cover| StageOrder { seat: SeatOrder { wnd: h as u64, home, cover, ..SeatOrder::default() }, still: cover, ..StageOrder::default() };
    o.send(on(h, false));
    eventually("phủ kín máy chiếu và nằm trên cửa sổ nền", || seen_bounds(h) == show && above(stage(&o)));
    o.send(on(h, true));
    eventually("tạm dừng thì bị che", || !above(stage(&o)));
    o.send(on(h, false));
    eventually("chiếu tiếp", || above(stage(&o)));
    o.send(StageOrder::default());
    eventually("về chỗ cũ", || outer(h) == home);
    o.send(on(h, false));
    eventually("đưa lên lại", || seen_bounds(h) == show && above(stage(&o)));
    post(h, WM_CLOSE, 0, 0);
    o.hears("báo ứng dụng đã đóng", |e| e.pane == PANE_GONE);
    assert!(o.covers(show), "đóng ứng dụng làm lộ màn hình phía sau");
    let h = source(WS_EX_NOACTIVATE, home);
    o.send(on(h, false));
    eventually("chuyển sang cửa sổ khác", || seen_bounds(h) == show);
    o.quit();
    eventually("dừng chiếu thì về chỗ cũ", || outer(h) == home);
    post(h, WM_CLOSE, 0, 0);
}
