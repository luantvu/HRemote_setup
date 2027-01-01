//! Cửa sổ điều khiển một máy khác. Mỗi cửa sổ có luồng Windows riêng; việc mạng chạy ở
//! luồng khác và chỉ báo về bằng PostMessage.

use super::job::{Taskbar, Transfer};
use super::os::*;
use super::skin::*;
use super::view_panel::*;
use crate::account::{why_not, Machine};
use crate::base::*;
use crate::client::{Ahead, Link, CLIP_EVENT};
use crate::clipboard::{copy_clip, Clip, MAX_CLIP_TEXT};
use crate::desktop::{rect, Desktop, Frame, Rect};
use crate::display::{ScreenMode, ScreenModes};
use crate::input::{event, Event};
use crate::keygrab::{plain_key, vk_name, KeyGrab};
use crate::online::{News, NEWS_INSTALL};
use crate::scale::{all_black, scale};
use crate::server::Server;
use crate::update::newer;
use parking_lot::Mutex;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Once};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::AddClipboardFormatListener;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_FRAME: u32 = 0x8003; // WM_APP + 3: có hình mới
pub const WM_STATE: u32 = 0x8004; // đổi trạng thái, vẽ lại toàn bộ
const WM_HOTKEYS: u32 = 0x8005; // phím tắt do hook chặn lại để gửi sang máy đích
const WM_YIELD: u32 = 0x8006; // máy kia vừa điều khiển máy này: thu nhỏ và tạm dừng

pub const BAR: i32 = 48;
const CLASS: &str = "HRemoteView";
const ENTERING: &str = "Thường mất một đến hai giây";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Connecting,
    Ok,
    Code, // chờ nhập mã ghép
    Dark, // chỉ dùng khi vẽ: vẫn điều khiển được nhưng hình toàn màu đen
    Lost,
    Locked,
}

/// Kết quả của lần chép vừa xong, hiện trên thẻ thêm một lúc.
pub struct Outcome {
    pub title: String,
    pub detail: String,
    pub bad: bool,
    pub end: Instant,
}

#[derive(Clone)]
pub struct Ask {
    pub mode: ScreenMode,
    pub end: Instant,
}

/// Phần mà cả luồng mạng và luồng cửa sổ đều dùng.
#[derive(Default)]
pub struct Shared {
    pub changed: Option<Rect>, // vùng hình có điểm mới mà chưa vẽ
    pub state: State,
    pub message: String,
    pub toast: Option<(String, Instant)>,
    pub mon: i32,
    pub monitors: i32,
    dark: bool,    // hình nhận được toàn màu đen
    pub met: bool, // đã từng thấy màn hình máy đích
    pub job: Option<Transfer>,
    pub result: Option<Outcome>, // kết quả lần chép vừa xong, còn hiện trên thẻ
    pub route: String,           // đường nối giữa hai máy
    pub lock: String,            // máy đích đang ở màn hình khóa: LOCK_ASK, LOCK_SAVED hoặc LOCK_FAILED
    pub opening: bool,           // đang chờ mở khóa
    pub later: String,           // bản mà người dùng đã bấm Để sau
    yielded: bool,               // tạm dừng vì máy kia đang điều khiển máy này
    pub again: bool,             // yêu cầu gửi lại cả màn hình
    pub modes: Option<ScreenModes>,
    pub modes_err: String,
    pub ask: Option<Ask>, // đang hỏi có giữ độ phân giải mới không
}

#[derive(Default)]
pub struct ClipMark {
    pub known: u32, // số thứ tự bộ nhớ tạm trên máy này mà hai bên đã khớp
    incoming: bool,
}

pub struct View {
    pub s: Arc<Server>,
    pub c: Arc<Link>,
    pub d: Arc<dyn Desktop>,
    wnd: AtomicUsize,
    pub ctx: Ctx,
    code: Mutex<Option<String>>,
    typed: Signal,
    pub img: Mutex<Frame>,
    pub m: Mutex<Shared>, // không giữ cùng lúc với img
    pub clip: Mutex<ClipMark>,
    live: AtomicBool, // state là Ok; hook đọc mà không phải chờ m
}

static VIEWS: Mutex<Vec<Arc<View>>> = Mutex::new(vec![]);

/// Mở cửa sổ điều khiển máy m, hoặc đưa cửa sổ đang có ra trước.
pub fn open_view(s: &Arc<Server>, m: Machine) {
    let now = VIEWS.lock().iter().find(|v| v.c.host == m.host).cloned();
    if let Some(v) = now {
        let w = v.wnd();
        if unsafe { IsIconic(hw(w)) } != 0 {
            show_window(w, SW_RESTORE);
        }
        unsafe { SetForegroundWindow(hw(w)) };
        return;
    }
    let v = Arc::new(View {
        s: s.clone(),
        c: Arc::new(Link::new(&m, s.keys.clone())),
        d: s.desk.clone(),
        wnd: AtomicUsize::new(0),
        ctx: Ctx::new().with_cancel(),
        code: Mutex::default(),
        typed: Signal::default(),
        img: Mutex::default(),
        m: Mutex::new(Shared { monitors: 1, message: ENTERING.into(), ..Shared::default() }),
        clip: Mutex::default(),
        live: AtomicBool::new(false),
    });
    go("cửa sổ điều khiển", move || run(&v));
}

pub fn controlling() -> bool {
    !VIEWS.lock().is_empty()
}

pub fn view_windows() -> Vec<Wnd> {
    VIEWS.lock().iter().map(|v| v.wnd()).collect()
}

/// Tạm dừng cửa sổ đang điều khiển máy có địa chỉ ip, vì chính máy đó vừa bắt đầu điều
/// khiển máy này. Nếu không, hình của hai máy lồng vào nhau mãi và chuột, phím, bộ nhớ
/// tạm bị gửi vòng. Máy nào mở sau thì được điều khiển.
pub fn yield_views(ip: &str) {
    for v in VIEWS.lock().iter().filter(|v| v.c.ip == ip) {
        if !std::mem::replace(&mut v.m.lock().yielded, true) {
            post(v.wnd(), WM_YIELD, 0, 0);
        }
    }
}

fn run(v: &Arc<View>) {
    static CLASS_ONCE: Once = Once::new();
    CLASS_ONCE.call_once(|| register(CLASS, Some(owned_proc), ClassLook { icon: app_hicon(32), ..ARROW }));
    let skin = Skin::new(with_screen(|dc| unsafe { GetDeviceCaps(dc, LOGPIXELSX as i32) }).max(96));
    let px = |n| skin.px(n);
    let (sw, sh) = (metric(SM_CXSCREEN), metric(SM_CYSCREEN));
    let (w, h) = (px(1280).min(sw * 9 / 10), px(720 + BAR).min(sh * 85 / 100));
    let wnd = create(0, CLASS, &format!("{} - HRemote", v.c.name), WS_OVERLAPPEDWINDOW, rect((sw - w) / 2, (sh - h) / 3, w, h), 0, 0);
    let meter = Surface::new(1, 1, 0);
    let (false, Some(meter)) = (wnd == 0, meter) else {
        log!("tạo cửa sổ điều khiển: {}", last());
        v.ctx.cancel();
        return skin.free();
    };
    v.wnd.store(wnd, Ordering::SeqCst);
    let win = Rc::new(Win {
        v: v.clone(),
        wnd,
        skin,
        meter,
        code: RefCell::default(),
        shown: RefCell::default(),
        hot: Cell::new(Do::None),
        full: Cell::new(false),
        page: Cell::new(Page::None),
        scroll: Cell::new(0),
        scroll_max: Cell::new(0),
        pill_open: Cell::new(false),
        dragging: Cell::new(false),
        dragged: Cell::new(false),
        grab: Cell::new((0, 0)),
        pointer: Cell::new((0, 0)),
        task: RefCell::default(),
        style: Cell::new(0),
        place: Cell::new(Rect::default()),
        zoomed: Cell::new(false),
        hook: Cell::new(0),
        focused: Cell::new(false),
        held: Cell::new(0),
        keys: RefCell::default(),
        half: Cell::new(0),
    });
    VIEWS.lock().push(v.clone());
    log!("mở cửa sổ điều khiển {}", v.c.name);
    dark_title(wnd);
    v.clip.lock().known = v.d.clip_seq().wrapping_sub(1); // nội dung đang có sẽ được chép sang khi cửa sổ được chọn
    unsafe { AddClipboardFormatListener(hw(wnd)) };
    MINE.with(|m| *m.borrow_mut() = Some(win.clone()));
    own(wnd, win.clone());
    let back = |name: &str, f: fn(&Arc<View>)| {
        let v = v.clone();
        go(name, move || f(&v));
    };
    back("xem máy khác", View::watch);
    back("gửi thao tác", |v| v.c.pump(&v.ctx, &|e| v.say(explain(&e))));
    back("nhận bộ nhớ tạm", View::pull_clips);
    back("đường nối", View::watch_route);
    show_window(wnd, SW_SHOWMAXIMIZED);
    log!("phóng tối đa: {}", unsafe { IsZoomed(hw(wnd)) } != 0);
    if v.s.settings.get().full_start {
        win.set_full(true);
    }
    unsafe { SetForegroundWindow(hw(wnd)) };
    timer(wnd, 1, 250);

    pump(|m| {
        // Chỉ đổi phím thành chữ khi nhập mã ghép hoặc khi bộ gõ như UniKey đưa chữ vào;
        // phím thường được gửi nguyên là phím, không gửi hai lần.
        if !matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN) || m.wParam as u16 == VK_PACKET || v.state() == State::Code {
            return false;
        }
        unsafe { DispatchMessageW(m) };
        true
    });
    v.ctx.cancel();
    VIEWS.lock().retain(|x| !Arc::ptr_eq(x, v));
    MINE.with(|m| m.borrow_mut().take());
    win.unhook();
    skin.free();
    log!("đóng cửa sổ điều khiển {}", v.c.name);
}

pub fn explain(e: &Error) -> String {
    if e.offline() {
        "Mất kết nối, đang thử lại".into()
    } else {
        e.to_string()
    }
}

/// Viết hoa chữ đầu, vì lý do máy kia gửi sang có thể bắt đầu bằng chữ thường.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/* ---- phần chạy ở các luồng mạng ---- */

impl View {
    pub fn wnd(&self) -> Wnd {
        self.wnd.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> State {
        self.m.lock().state
    }

    pub fn repaint(&self) {
        post(self.wnd(), WM_STATE, 0, 0);
    }

    fn set(&self, state: State, message: impl Into<String>) {
        let message = message.into();
        {
            let mut m = self.m.lock();
            self.live.store(state == State::Ok, Ordering::SeqCst);
            if m.state == state && m.message == message {
                return;
            }
            (m.state, m.message) = (state, message);
        }
        self.repaint();
    }

    /// Hiện một dòng tin ngắn trên thanh nút.
    pub fn say(&self, s: impl Into<String>) {
        self.say_for(s, 4)
    }

    pub fn say_for(&self, s: impl Into<String>, seconds: u64) {
        self.m.lock().toast = Some((s.into(), Instant::now() + secs(seconds)));
        self.repaint();
    }

    /// Nhận hình liên tục, tự nối lại và tự xin vào khi cần.
    fn watch(self: &Arc<Self>) {
        let (c, ctx) = (&self.c, &self.ctx);
        let (mut seq, mut tried, mut stopped) = (0, false, false);
        let mut logged = "";
        let mut ahead = Ahead::default();
        let (mut shown, mut peer) = (News::default(), String::new());
        while !ctx.done() {
            let (yielded, mon, again) = {
                let mut m = self.m.lock();
                (m.yielded, m.mon, !m.yielded && std::mem::take(&mut m.again))
            };
            if yielded {
                (stopped, seq, ahead) = (true, 0, Ahead::default());
                ctx.sleep(ms(200));
                continue;
            }
            if std::mem::take(&mut stopped) {
                c.renew();
            }
            if again {
                seq = 0;
            }
            let (head, changed) = match c.next(ctx, &mut ahead, &self.img, seq, mon, self.s.settings.get().fast) {
                Ok(r) => r,
                Err(e) if e.kind == Kind::Unpaired => {
                    seq = 0;
                    if !std::mem::replace(&mut tried, true) {
                        // chỉ thử tài khoản một lần, rồi hỏi mã
                        match c.enter(ctx, "") {
                            Ok(()) => continue,
                            Err(e) if e.kind != Kind::NeedCode => {
                                tried = false;
                                self.set(State::Lost, explain(&e));
                                ctx.sleep(secs(2));
                                continue;
                            }
                            Err(_) => {}
                        }
                    }
                    self.ask_code();
                    continue;
                }
                Err(e) => {
                    if ctx.done() {
                        return;
                    }
                    let (short, todo) = why_not(Some(&e));
                    if short != logged {
                        // thử lại liên tục nên chỉ ghi khi lý do đổi
                        logged = short;
                        log!("xem {}: {e}", c.name);
                    }
                    seq = 0;
                    if shown.stage == NEWS_INSTALL {
                        self.set(State::Lost, format!("{} đang cài bản {}. Sẽ tự nối lại sau vài giây.", c.name, shown.version));
                        ctx.sleep(ms(500));
                        continue;
                    }
                    let met = self.m.lock().met;
                    self.set(
                        State::Lost,
                        if met {
                            "HRemote vẫn đang tự thử lại. Kiểm tra Tailscale đang bật trên cả hai máy.".into()
                        } else {
                            format!("{} {todo} HRemote vẫn đang tự thử lại.", c.name)
                        },
                    );
                    ctx.sleep(ms(1500));
                    continue;
                }
            };
            (tried, seq) = (false, head.seq);
            let heard = c.heard();
            if heard.0 != shown || heard.1 != peer {
                if !peer.is_empty() && newer(&heard.1, &peer) {
                    self.say_for(format!("{} đã cập nhật lên bản {}", c.name, heard.1), 6);
                }
                (shown, peer) = heard;
                self.repaint();
            }
            if head.locked {
                self.set(
                    State::Locked,
                    if head.note.is_empty() {
                        "Máy đích đang khóa màn hình hoặc hiện hộp thoại quản trị. Cần mở trực tiếp trên máy đó.".into()
                    } else {
                        head.note
                    },
                );
                ctx.sleep(secs(1));
                continue;
            }
            let seen = (!changed.is_empty()).then(|| {
                let f = self.img.lock();
                (all_black(&f), f.w, f.h)
            });
            let (relock, turned) = {
                let mut m = self.m.lock();
                (m.mon, m.monitors, m.met) = (head.mon, head.monitors, true);
                let relock = m.lock != head.lock;
                m.lock = head.lock;
                for r in &changed {
                    m.changed = Some(m.changed.map_or(*r, |c| c.union(*r)));
                }
                (relock, seen.filter(|s| std::mem::replace(&mut m.dark, s.0) != s.0))
            };
            logged = "";
            self.set(State::Ok, "");
            if let Some((dark, w, h)) = turned {
                log!("hình của {}: toàn màu đen {dark}, cỡ {w}x{h}", c.name);
            }
            if relock || turned.is_some() {
                self.repaint();
            }
            if seen.is_some() {
                post(self.wnd(), WM_FRAME, 0, 0);
            }
        }
    }

    fn resting(&self) -> bool {
        self.m.lock().yielded
    }

    fn ask_code(&self) {
        let mut message = format!("Nhập mã ghép 8 số đang hiện trong HRemote trên {}", self.c.name);
        while !self.ctx.done() {
            self.set(State::Code, message.clone());
            if !self.typed.take(ms(200)) {
                continue;
            }
            let Some(code) = self.code.lock().take() else { continue };
            match self.c.enter(&self.ctx, &code) {
                Ok(()) => return self.set(State::Connecting, ENTERING),
                Err(e) => message = explain(&e),
            }
        }
    }

    /// Không chép qua lại lúc này: chưa vào được, đang nhường, hoặc người dùng đã tắt.
    fn no_clips(&self) -> bool {
        self.state() != State::Ok || self.resting() || self.s.settings.get().no_clip
    }

    /// Nhận nội dung vừa được chép trên máy đích.
    fn pull_clips(self: &Arc<Self>) {
        let mut since = 0;
        while !self.ctx.done() {
            if self.no_clips() {
                since = 0;
                self.ctx.sleep(ms(500));
                continue;
            }
            let (clip, seq) = match self.c.wait_clip(&self.ctx, since) {
                Ok(r) => r,
                Err(e) if e.kind == Kind::OldPeer => {
                    self.say("Máy đích cần HRemote 2.12 để chép qua lại");
                    self.ctx.sleep(secs(60));
                    continue;
                }
                Err(_) => {
                    self.ctx.sleep(secs(2));
                    continue;
                }
            };
            since = seq;
            let Some(mut clip) = clip.filter(|_| !self.resting() && !self.s.settings.get().no_clip) else { continue };
            self.drop_job();
            match clip.offer.take() {
                Some(b) => self.pull_files(b, seq),
                None => self.receive(clip),
            }
        }
    }

    fn receive(&self, c: Clip) {
        // Nội dung vừa gửi sang sẽ quay lại đúng một lần; đừng ghi đè lên chính nó.
        if let Ok(now) = self.d.read_clip() {
            let echo = match (&c.image, &now.image) {
                (Some(a), Some(b)) => a.w == b.w && a.h == b.h && a.pix == b.pix,
                (Some(_), None) => false,
                _ => !c.text.is_empty() && now.text == c.text && HISTORY.lock().first() == Some(&c.text),
            };
            if echo {
                return;
            }
        }
        let done = {
            let mut m = self.clip.lock();
            m.incoming = true;
            let done = copy_clip(&*self.d, &c);
            (m.known, m.incoming) = (self.d.clip_seq(), false);
            done
        };
        if let Err(e) = done {
            return self.say(e.text);
        }
        remember(&c.text);
        self.say(format!("Đã chép từ {}", self.c.name));
    }

    /// Cho biết hai máy đang nối với nhau theo đường nào.
    fn watch_route(self: &Arc<Self>) {
        while !self.ctx.done() {
            let text = self.s.tail.route(&self.ctx, &self.c.ip);
            let same = {
                let mut m = self.m.lock();
                std::mem::replace(&mut m.route, text.clone()) == text
            };
            if !same {
                self.repaint();
            }
            self.ctx.sleep(secs(20));
        }
    }

    pub fn send(&self, events: impl IntoIterator<Item = Event>) {
        let mon = {
            let m = self.m.lock();
            (m.state == State::Ok).then_some(m.mon)
        };
        if let Some(mon) = mon {
            self.c.push(mon, events);
        }
    }

    /// Vẽ phần hình của máy đích nằm trong vùng của s, khi góc của s ở điểm (x, y) trong
    /// cửa sổ và cả hình chiếm vùng a.
    pub fn picture(&self, s: &mut Surface, a: Rect, x: i32, y: i32) {
        let part = a.cut(rect(x, y, s.w, s.h));
        if part.w <= 0 || part.h <= 0 {
            return;
        }
        let from = rect(part.x - a.x, part.y - a.y, part.w, part.h);
        if part.w == s.w && part.h == s.h {
            return scale(s.pix(), from, &self.img.lock(), a.w, a.h);
        }
        let mut pix = vec![0; (part.w * part.h) as usize];
        scale(&mut pix, from, &self.img.lock(), a.w, a.h);
        let wide = s.w;
        for (j, line) in (0..).zip(pix.chunks_exact(part.w as usize)) {
            let at = ((part.y - y + j) * wide + part.x - x) as usize;
            s.pix()[at..at + line.len()].copy_from_slice(line);
        }
    }
}

/* ---- bộ nhớ tạm dùng chung ---- */

/// Vài đoạn chữ đã chép gần đây, chỉ trong bộ nhớ: thoát HRemote là mất.
pub static HISTORY: Mutex<Vec<String>> = Mutex::new(vec![]);

fn remember(s: &str) {
    if s.trim().is_empty() || s.len() > 100_000 {
        return;
    }
    let mut h = HISTORY.lock();
    h.retain(|x| x != s);
    h.insert(0, s.into());
    h.truncate(15);
}

/* ---- cửa sổ ---- */

/// Phần chỉ luồng của cửa sổ dùng. Windows gọi lại handle ngay giữa nhiều lệnh, nên mỗi
/// ô được đọc, ghi riêng lẻ và không ô nào bị mượn qua một lệnh gọi Windows.
pub struct Win {
    pub v: Arc<View>,
    pub wnd: Wnd,
    pub skin: Skin,
    pub meter: Surface, // chỉ để đo chữ
    code: RefCell<String>,
    pub shown: RefCell<Rc<Vec<Layer>>>, // các lớp đang hiện đè lên hình
    pub hot: Cell<Do>,
    pub full: Cell<bool>,
    pub page: Cell<Page>, // trang đang mở của bảng Cài đặt
    pub scroll: Cell<i32>,
    pub scroll_max: Cell<i32>,
    pub pill_open: Cell<bool>, // bộ điều khiển ở góc đang mở rộng vì con trỏ nằm trên nó
    pub dragging: Cell<bool>,
    pub dragged: Cell<bool>,
    pub grab: Cell<(i32, i32)>,
    pub pointer: Cell<(i32, i32)>,
    pub task: RefCell<Taskbar>,
    style: Cell<isize>,
    place: Cell<Rect>,
    zoomed: Cell<bool>,
    hook: Cell<usize>,
    focused: Cell<bool>,
    held: Cell<i32>, // số nút chuột đang giữ
    keys: RefCell<Keys>,
    half: Cell<u16>, // nửa đầu của một ký tự ngoài bảng mã cơ bản
}

#[derive(Default)]
struct Keys {
    grabbed: KeyGrab,
    chord: HashSet<u16>, // phím do hook chuyển tới đang được giữ
}

thread_local! {
    /// Cửa sổ điều khiển của luồng này; hook bàn phím chạy trong luồng đã cài nó.
    static MINE: RefCell<Option<Rc<Win>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn hook_proc(code: i32, a: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let win = MINE.try_with(|m| m.borrow().clone()).ok().flatten();
        if let Some(w) = win.filter(|w| w.wnd == front()) {
            let vk = (*(l as *const KBDLLHOOKSTRUCT)).vkCode;
            let up = matches!(a as u32, WM_KEYUP | WM_SYSKEYUP);
            let on = w.v.live.load(Ordering::SeqCst) && !w.v.s.settings.get().keep_system;
            if w.keys.borrow_mut().grabbed.take(vk, up, on, |vk| key_now(vk as i32)) {
                post(w.wnd, WM_HOTKEYS, plain_key(vk) as usize, up as isize);
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, a, l)
}

/// Bàn phím số gửi thành chữ để không phụ thuộc Num Lock của máy đích.
fn numpad(vk: u16) -> Option<char> {
    Some(match vk {
        0x60..=0x69 => (b'0' + (vk - 0x60) as u8) as char,
        0x6A => '*',
        0x6B => '+',
        0x6D => '-',
        0x6E => '.',
        0x6F => '/',
        _ => return None,
    })
}

fn mouse_button(msg: u32) -> i32 {
    match msg {
        WM_RBUTTONDOWN | WM_RBUTTONUP => 2,
        WM_MBUTTONDOWN | WM_MBUTTONUP => 1,
        _ => 0,
    }
}

fn typed(s: impl Into<String>) -> Event {
    Event { s: s.into(), ..event("text") }
}

impl Window for Win {
    fn handle(&self, _: Wnd, msg: u32, w: usize, l: isize) -> Option<isize> {
        let v = &self.v;
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => painting(self.wnd, |dc, dirty| self.paint(dc, dirty)),
            WM_FRAME => {
                let c = v.m.lock().changed.take();
                let (iw, ih) = self.img_size();
                let a = self.area();
                if let Some(c) = c.filter(|c| c.w > 0 && c.h > 0 && a.w > 0 && iw > 0 && ih > 0) {
                    // Nới thêm vài điểm ảnh vì phép co giãn lấy cả các điểm bên cạnh.
                    let (x, y) = (a.x + c.x * a.w / iw - 3, a.y + c.y * a.h / ih - 3);
                    self.redraw(Some(rect(x, y, a.x + c.right() * a.w / iw + 4 - x, a.y + c.bottom() * a.h / ih + 4 - y)));
                }
            }
            WM_STATE => {
                self.redraw(None);
                self.push_clip();
            }
            WM_TIMER => {
                let expired = {
                    let mut m = v.m.lock();
                    m.toast.take_if(|t| Instant::now() > t.1).is_some()
                };
                if expired {
                    self.redraw(None);
                }
                self.tick();
                self.count_ask();
                if !self.dragging.get() {
                    // con trỏ có thể đã rời cửa sổ mà không báo
                    let (x, y) = self.inside(cursor());
                    self.hover(x, y);
                }
            }
            WM_YIELD => {
                self.show(Page::None);
                v.stop_job();
                show_window(self.wnd, SW_MINIMIZE);
                set_text(self.wnd, &format!("{} - HRemote (tạm dừng)", v.c.name));
                log!("{} đang điều khiển máy này, tạm dừng cửa sổ điều khiển nó", v.c.name);
            }
            WM_SIZE => {
                if w as u32 != SIZE_MINIMIZED && std::mem::take(&mut v.m.lock().yielded) {
                    // người dùng mở lại cửa sổ
                    set_text(self.wnd, &format!("{} - HRemote", v.c.name));
                }
                self.redraw(None);
                return None;
            }
            WM_SETFOCUS => {
                self.focused.set(true);
                if self.hook.get() == 0 {
                    self.hook.set(unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), module(), 0) } as usize);
                }
                self.push_clip();
                return None;
            }
            WM_KILLFOCUS => {
                self.focused.set(false);
                self.unhook();
                self.held.set(0);
                *self.keys.borrow_mut() = Keys::default();
                v.send([event("release")]);
                return None;
            }
            WM_CLIPBOARDUPDATE => self.push_clip(),
            WM_MOUSEMOVE => self.moved(low(l), high(l)),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                if self.click(low(l), high(l), msg == WM_LBUTTONDOWN) {
                    return Some(0);
                }
                if let (e, true) = self.at(low(l), high(l)) {
                    if self.held.replace(self.held.get() + 1) == 0 {
                        unsafe { SetCapture(hw(self.wnd)) };
                    }
                    v.send([e, Event { b: mouse_button(msg), ..event("down") }]);
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => self.released(low(l), high(l), msg),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let (x, y) = self.inside((low(l), high(l)));
                let turn = high(w as isize);
                if self.button(x, y).is_some() {
                    if self.page.get() != Page::None && msg == WM_MOUSEWHEEL {
                        let to = self.scroll.get() - turn * self.skin.px(60) / 120;
                        self.scroll.set(to.max(0).min(self.scroll_max.get()));
                        self.redraw(None);
                    }
                } else if let (e, true) = self.at(x, y) {
                    let (dx, dy) = if msg == WM_MOUSEHWHEEL { (turn, 0) } else { (0, turn) };
                    v.send([e, Event { dx, dy, ..event("wheel") }]);
                }
            }
            WM_HOTKEYS => {
                let (vk, down) = (w as u16, l == 0);
                if down && !self.focused.get() {
                    return Some(0); // tới sau khi rời cửa sổ: gửi đi thì phím bị kẹt ở máy đích
                }
                if down {
                    self.keys.borrow_mut().chord.insert(vk);
                }
                self.key(vk, down);
                if !down {
                    self.keys.borrow_mut().chord.remove(&vk);
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                return self.key(w as u16, matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN)).then_some(0);
            }
            WM_CHAR | WM_SYSCHAR => self.char(w as u16),
            WM_CLOSE => {
                v.ctx.cancel();
                destroy(self.wnd);
            }
            WM_DESTROY => {
                self.unhook();
                self.task.take();
                unsafe { PostQuitMessage(0) };
            }
            WM_GETMINMAXINFO => {
                let m = unsafe { &mut *(l as *mut MINMAXINFO) };
                m.ptMinTrackSize = POINT { x: self.skin.px(640), y: self.skin.px(360) };
            }
            _ => return None,
        }
        Some(0)
    }
}

impl Win {
    fn unhook(&self) {
        let h = self.hook.take();
        if h != 0 {
            unsafe { UnhookWindowsHookEx(h as HHOOK) };
        }
    }

    pub fn size(&self) -> (i32, i32) {
        client(self.wnd)
    }

    fn img_size(&self) -> (i32, i32) {
        let f = self.v.img.lock();
        (f.w, f.h)
    }

    /// Đổi điểm trên màn hình thành điểm trong cửa sổ.
    fn inside(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let mut p = POINT { x, y };
        unsafe { ScreenToClient(hw(self.wnd), &mut p) };
        (p.x, p.y)
    }

    pub fn bar(&self) -> i32 {
        if self.full.get() {
            0
        } else {
            self.skin.px(BAR)
        }
    }

    /// Chỗ vẽ hình của máy đích trong cửa sổ, giữ đúng tỉ lệ.
    fn area(&self) -> Rect {
        let ((w, h), top, (iw, ih)) = (self.size(), self.bar(), self.img_size());
        let h = h - top;
        if iw == 0 || ih == 0 || w < 1 || h < 1 {
            return Rect::default();
        }
        let (mut dw, mut dh) = (w, w * ih / iw);
        if dh > h {
            (dw, dh) = (h * iw / ih, h);
        }
        rect((w - dw) / 2, top + (h - dh) / 2, dw.max(1), dh.max(1))
    }

    pub fn redraw(&self, r: Option<Rect>) {
        let r = r.map(edges);
        unsafe { InvalidateRect(hw(self.wnd), r.as_ref().map_or(std::ptr::null(), |r| r), 0) };
    }

    /// Đổi điểm trong cửa sổ thành vị trí trên màn hình máy đích; true khi nằm trong hình.
    fn at(&self, x: i32, y: i32) -> (Event, bool) {
        let a = self.area();
        if a.w == 0 {
            return (event("move"), false);
        }
        let (fx, fy) = (((x - a.x) as f64 + 0.5) / a.w as f64, ((y - a.y) as f64 + 0.5) / a.h as f64);
        let inside = (0.0..1.0).contains(&fx) && (0.0..1.0).contains(&fy);
        (Event { x: fx.clamp(0.0, 1.0), y: fy.clamp(0.0, 1.0), ..event("move") }, inside)
    }

    fn moved(&self, x: i32, y: i32) {
        if self.dragging.get() {
            let p = self.pointer.get();
            if self.dragged.get() || (x - p.0).abs().max((y - p.1).abs()) > self.skin.px(4) {
                self.dragged.set(true);
                self.pointer.set((x, y));
                self.redraw(None);
            }
            return;
        }
        let held = self.held.get() > 0;
        if !held && self.hover(x, y) {
            return;
        }
        let (e, inside) = self.at(x, y);
        if inside || held {
            self.v.send([e]);
        }
    }

    fn released(&self, x: i32, y: i32, msg: u32) {
        if self.dragging.get() {
            if self.dragged.get() {
                self.drop_pill();
            } else {
                self.toggle_panel(); // chỉ bấm vào tên máy: mở Cài đặt
            }
            self.dragging.set(false);
            self.dragged.set(false);
            unsafe { ReleaseCapture() };
            return self.redraw(None);
        }
        let held = self.held.get();
        if held == 0 {
            return;
        }
        self.v.send([self.at(x, y).0, Event { b: mouse_button(msg), ..event("up") }]);
        self.held.set(held - 1);
        if held == 1 {
            unsafe { ReleaseCapture() };
        }
    }

    pub fn set_full(&self, on: bool) {
        if self.full.replace(on) == on {
            return;
        }
        self.pill_open.set(false);
        self.hot.set(Do::None);
        self.dragging.set(false);
        self.dragged.set(false);
        let w = hw(self.wnd);
        let put = |r: Rect| unsafe { SetWindowPos(w, std::ptr::null_mut(), r.x, r.y, r.w, r.h, SWP_FRAMECHANGED) };
        unsafe {
            if !on {
                SetWindowLongPtrW(w, GWL_STYLE, self.style.get());
                put(self.place.get());
                if self.zoomed.get() {
                    show_window(self.wnd, SW_SHOWMAXIMIZED);
                }
                return;
            }
            self.zoomed.set(IsZoomed(w) != 0);
            if self.zoomed.get() {
                show_window(self.wnd, SW_RESTORE);
            }
            let mut r = NO_RECT;
            GetWindowRect(w, &mut r);
            self.place.set(area_of(&r));
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, rcMonitor: NO_RECT, rcWork: NO_RECT, dwFlags: 0 };
            GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut info);
            self.style.set(SetWindowLongPtrW(w, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as isize));
            put(area_of(&info.rcMonitor));
        }
        self.v.say(format!("Đang điều khiển {}. Bộ điều khiển nằm ở góc, Ctrl + Alt + Enter để thu nhỏ", self.v.c.name));
    }

    fn pressed(&self, vk: u16) -> bool {
        // Phím hook đã chặn thì Windows trên máy này không biết.
        self.keys.borrow().chord.contains(&vk) || key_held(vk as i32)
    }

    /// Gửi một phím; trả về false để Windows xử lý tiếp như thường.
    fn key(&self, vk: u16, down: bool) -> bool {
        let v = &self.v;
        let state = v.state();
        let ctrl_alt = || self.pressed(VK_CONTROL) && self.pressed(VK_MENU);
        if vk == VK_RETURN && ctrl_alt() {
            if down {
                v.send([event("release")]);
                self.set_full(!self.full.get());
            }
            return true;
        }
        if vk == VK_HOME && ctrl_alt() {
            // về máy đang ngồi
            if down {
                v.send([event("release")]);
                show_window(self.wnd, SW_MINIMIZE);
            }
            return true;
        }
        if vk == VK_ESCAPE && self.page.get() != Page::None {
            if down {
                self.show(Page::None);
            }
            return true;
        }
        if state == State::Code || vk == VK_PACKET {
            return false; // chữ sẽ tới bằng WM_CHAR
        }
        if state != State::Ok {
            return vk != VK_F4; // vẫn cho Alt+F4 đóng cửa sổ
        }
        if let Some(c) = numpad(vk).filter(|_| !self.keys.borrow().chord.contains(&vk)) {
            if down {
                v.send([typed(c)]);
            }
            return true;
        }
        let name = vk_name(vk);
        if name.is_empty() {
            return false;
        }
        if down && !self.full.get() && vk == VK_F4 && self.pressed(VK_MENU) && v.s.settings.get().keep_system {
            return false; // không chuyển phím tắt thì Alt+F4 đóng cửa sổ điều khiển
        }
        if down && (name == "v" && self.pressed(VK_CONTROL) || name == "insert" && self.pressed(VK_SHIFT)) && v.hold_paste() {
            return true;
        }
        v.send([Event { k: name.into(), ..event(if down { "keydown" } else { "keyup" }) }]);
        true
    }

    /// Nhận mã ghép, và chữ do bộ gõ như UniKey đưa vào. Phím thường đã gửi ở key.
    fn char(&self, u: u16) {
        let v = &self.v;
        if v.state() == State::Code {
            let mut code = self.code.borrow_mut();
            match u {
                0x30..=0x39 if code.len() < 8 => code.push(u as u8 as char),
                8 => {
                    code.pop();
                }
                _ => {}
            }
            if code.len() == 8 {
                *v.code.lock() = Some(std::mem::take(&mut code));
                v.typed.set();
            }
            return self.redraw(None);
        }
        match u {
            0..=0x1F => {}
            0xD800..=0xDBFF => self.half.set(u),
            _ => {
                // Hai nửa của một ký tự ngoài bảng mã cơ bản, như biểu tượng cảm xúc.
                let all = if matches!(u, 0xDC00..=0xDFFF) { vec![self.half.take(), u] } else { vec![u] };
                if let Ok(s) = String::from_utf16(&all) {
                    v.send([typed(s)]);
                }
            }
        }
    }

    /// Chép nội dung mới trên máy này sang máy đích. Nó chỉ chạy khi cửa sổ điều khiển
    /// đang được chọn, nên thứ chép lúc làm việc khác không bị gửi ngay.
    pub fn push_clip(&self) {
        let v = &self.v;
        if !self.focused.get() || v.no_clips() {
            return;
        }
        {
            // Luồng khác đang đặt nội dung mới thì WM_CLIPBOARDUPDATE của nó gọi lại sau.
            let mut m = v.clip.lock();
            let seq = v.d.clip_seq();
            if seq == m.known || m.incoming {
                return;
            }
            m.known = seq;
        }
        v.drop_job(); // nội dung mới thay cho tệp đang chuyển
        let c = match v.d.read_clip() {
            Ok(c) => c,
            Err(e) => return log!("đọc bộ nhớ tạm: {e}"),
        };
        if !c.files.is_empty() {
            v.push_files(c.files);
        } else if c.private {
            v.say("Ứng dụng đánh dấu nội dung này là riêng tư nên HRemote không gửi");
        } else if c.unknown {
            v.say_for("Loại nội dung vừa chép chưa gửi sang được", 8);
            let v = v.clone();
            // để máy đích không dán nhầm nội dung cũ
            go("báo máy đích", move || drop(v.c.start_files(&v.ctx, 0)));
        } else if let Some(f) = c.image {
            v.say(format!("Đang chép ảnh sang {}", v.c.name));
            let me = v.clone();
            v.c.send_image(&v.ctx, f, move |e| me.say(explain(&e)));
        } else if !c.text.is_empty() && c.text.len() <= MAX_CLIP_TEXT {
            remember(&c.text);
            v.send([Event { s: c.text, ..event(CLIP_EVENT) }]);
        }
    }

    /* ---- vẽ ---- */

    fn paint(&self, dc: HDC, dirty: &RECT) {
        let (w, h) = self.size();
        if w < 1 || h < 1 {
            return;
        }
        let (mut a, top, dirty) = (self.area(), self.bar(), area_of(dirty));
        let (state, mut message) = {
            let m = self.v.m.lock();
            if m.state == State::Ok && m.dark { (State::Dark, String::new()) } else { (m.state, m.message.clone()) }
        };
        if state == State::Code {
            a = Rect::default(); // chưa được phép xem thì không để lại hình cũ
        }
        if state == State::Dark {
            message = format!(
                "{} gửi sang hình toàn màu đen. Màn hình máy đó có thể đang tắt, HRemote đang thử bật lại. Bạn vẫn bấm và gõ được.",
                self.v.c.name
            );
        }
        // Các lớp nằm đè lên hình được chừa ra rồi vẽ một lần, nên không nháy.
        let layers = Rc::new(self.layers(w, h));
        *self.shown.borrow_mut() = layers.clone();
        for l in layers.iter() {
            exclude(dc, l.at);
        }
        // Tự co giãn rồi chép ra bằng đúng cách vẽ các nút, để không phụ thuộc cách
        // StretchDIBits của từng trình điều khiển. Chỉ tính phần cần vẽ lại.
        let part = a.cut(dirty);
        if part.w > 0 && part.h > 0 {
            match Surface::new(part.w, part.h, BACK) {
                Some(mut s) => {
                    self.v.picture(&mut s, a, part.x, part.y);
                    s.show(dc, part.x, part.y);
                }
                None => log!("không tạo được vùng nhớ vẽ hình {part:?}"),
            }
        }
        let fill = |l, t, r, b| {
            if r > l && b > t {
                unsafe { FillRect(dc, &RECT { left: l, top: t, right: r, bottom: b }, brush(BACK)) };
            }
        };
        if a.w == 0 {
            fill(0, top, w, h);
        } else {
            fill(0, top, w, a.y);
            fill(0, a.bottom(), w, h);
            fill(0, a.y, a.x, a.bottom());
            fill(a.right(), a.y, w, a.bottom());
        }
        if state != State::Ok {
            self.paint_card(dc, a, w, h, top, state, &message);
        }
        unsafe { SelectClipRgn(dc, std::ptr::null_mut()) };
        for l in layers.iter().filter(|l| l.at.meets(dirty)) {
            self.paint_layer(dc, l, a);
        }
    }

    fn state_title(&self, state: State) -> (String, &'static str) {
        let name = &self.v.c.name;
        match state {
            State::Connecting => (format!("Đang vào {name}"), "monitor"),
            State::Locked => (format!("Chưa xem được {name}"), "locked"),
            State::Dark => ("Hình đang toàn màu đen".into(), "monitor"),
            _ if self.v.m.lock().met => (format!("Mất kết nối với {name}"), "lost"),
            _ => (format!("Chưa vào được {name}"), "lost"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_card(&self, dc: HDC, a: Rect, w: i32, h: i32, top: i32, state: State, message: &str) {
        let k = &self.skin;
        let px = |n| k.px(n);
        let (cw, ch) = (px(520).min(w - px(24)), px(if state == State::Code { 190 } else { 156 }));
        let Some(mut s) = Surface::new(cw, ch, BACK) else { return };
        let (x, y) = ((w - cw) / 2, top + (h - top - ch) / 2);
        self.v.picture(&mut s, a, x, y);
        self.card(&mut s, cw, ch, px(16));
        let (left, wide) = (px(24), cw - px(48));
        if state == State::Code {
            s.text(&self.v.c.name, rect(left, px(18), wide, px(24)), k.bold, INK, CENTER);
            s.lines(message, rect(left, px(48), wide, px(44)), k.normal, SOFT, CENTER | WRAP);
            let mut shown = *b"----  ----";
            for (i, c) in self.code.borrow().bytes().enumerate() {
                shown[i + i / 4 * 2] = c;
            }
            s.text(std::str::from_utf8(&shown).unwrap_or(""), rect(left, px(100), wide, px(60)), k.big, ACCENT, CENTER);
        } else {
            let (title, sign) = self.state_title(state);
            s.sign(sign, (cw - px(32)) / 2, px(24), px(32), SOFT);
            s.text(&title, rect(left, px(64), wide, px(24)), k.bold, INK, CENTER);
            s.lines(&sentence(message), rect(left, px(94), wide, ch - px(16) - px(94)), k.small, SOFT, CENTER | WRAP);
        }
        s.show(dc, x, y);
    }

    fn paint_layer(&self, dc: HDC, l: &Layer, a: Rect) {
        let Some(mut s) = Surface::new(l.at.w, l.at.h, BACK) else { return };
        if l.at.y > 0 {
            // thanh đầu cửa sổ không nằm trên hình
            self.v.picture(&mut s, a, l.at.x, l.at.y);
        }
        (l.draw)(self, &mut s);
        s.show(dc, l.at.x, l.at.y);
    }
}

fn exclude(dc: HDC, r: Rect) {
    unsafe { ExcludeClipRect(dc, r.x, r.y, r.right(), r.bottom()) };
}

#[cfg(test)]
mod tests {
    use crate::input::VKEYS;
    use crate::keygrab::vk_name;

    /// Mọi phím máy đích hiểu được đều phải có tên để cửa sổ điều khiển gửi đi.
    #[test]
    fn vk_names() {
        for (name, vk) in VKEYS.iter() {
            assert_eq!(vk_name(*vk), name, "phím {vk:#x}");
        }
        assert!(VKEYS.len() >= 80, "chỉ có {} phím", VKEYS.len());
    }
}
