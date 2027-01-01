//! Cửa sổ của HRemote trên máy đích. Đóng cửa sổ chỉ ẩn nó đi; chương trình vẫn chạy ở biểu
//! tượng cạnh đồng hồ. Các ô vẫn là ô chuẩn của Windows nên phím Tab, Enter và trình đọc màn
//! hình hoạt động như thường.

use super::apps::{redraw, screen_dpi};
use super::misc::*;
use super::os::*;
use super::panel_present::PresentPage;
use super::skin::*;
use super::{lock, view};
use crate::account::Machine;
use crate::auth::Device;
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::lock::LockState;
use crate::online::*;
use crate::present::Outlet;
use crate::server::{Server, VERSION};
use crate::tailscale::TailState;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::SystemServices::{SS_BITMAP, SS_CENTER, SS_CENTERIMAGE};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_SHOW: u32 = WM_APP + 2;
const WM_NEWS: u32 = WM_APP + 3;
const TIMER_HOVER: usize = 2;

const PANEL_WIDTH: i32 = 900;
const PANEL_HEIGHT: i32 = 632;

// Kích thước trong cửa sổ, tính ở tỉ lệ 100%.
const SIDE_WIDTH: i32 = 216;
pub const PAGE_LEFT: i32 = 240;
pub const PAGE_WIDE: i32 = 636;
const MACHINE_TOP: i32 = 84;
const ROW_TALL: i32 = 68;
const DEVICE_TOP: i32 = 326;
const DEVICE_H: i32 = 58;
const LOCK_TOP: i32 = 333;

macro_rules! ids {
    ($from:expr; $($name:ident)*) => { ids!(@ $from; $($name)*); };
    (@ $n:expr; $name:ident $($rest:ident)*) => { pub const $name: i32 = $n; ids!(@ $n + 1; $($rest)*); };
    (@ $n:expr;) => {};
}

#[allow(dead_code)] // có mục chỉ để giữ chỗ trong dãy số
pub mod id {
    ids! { 110;
        STATUS ADDRESS CONNECT CODE DEVICES AUTO HINT QUIT CHECK QR QR_TEXT
        TAB_ALL TAB_THIS TAB_SETTINGS TAB_PRESENT // bốn mục phải liền nhau, đúng thứ tự trang
        MACHINES ACCOUNT TRUST LOCK_NAME LOCK_TEXT INSTALL UNINSTALL SECRET SAVE FORGET SECRET_TEXT
        AUTO_UNLOCK RELOCK UPDATE AUTO_UPDATE AWAKE CHANGE OPEN_TAIL
        PRESENT PRESENT_PICK PRESENT_GO PRESENT_WAIT PRESENT_BREAK PRESENT_THANKS PRESENT_CLOCK PRESENT_ORG
        PRESENT_MEETING PRESENT_IMAGE PRESENT_NO_IMAGE PRESENT_LOGO PRESENT_NO_LOGO PRESENT_PLAIN PRESENT_AREA PRESENT_SHOT
        NOTE // từ đây trở đi là các dòng chữ tĩnh
    }
}

const PAGE_MACHINES: i32 = 0;
const PAGE_THIS: i32 = 1;
const PAGE_SETTINGS: i32 = 2;
pub const PAGE_PRESENT: i32 = 3;
const NO_PAGE: i32 = 99; // ô có sẵn nhưng không hiện, khi chạy làm phần phụ của HRemote 4

/// Lớp cửa sổ khi chạy trong HRemote 4; nhân tìm cửa sổ theo tên này rồi gửi WM_SHOW.
const CORE_CLASS: &str = "HRemote4Tools";

/// Kết quả hỏi danh sách máy gần nhất.
#[derive(Clone, Copy, PartialEq, Default)]
enum Finding {
    #[default]
    Wait,
    Done,
    None,
    Fail,
}

pub struct Panel {
    pub s: Arc<Server>,
    pub wnd: AtomicUsize,
    pub k: Skin,
    pub visible: AtomicBool,
    pub m: Mutex<Shared>,
    pub ui: Slot<Ui>,
}

/// Cập nhật ở luồng khác, vì hỏi Tailscale có thể mất vài giây.
#[derive(Default)]
pub struct Shared {
    tail: TailState,
    auto: bool,
    message: String, // kết quả thao tác gần nhất
    busy: bool,
    login: String,
    lock: LockState,
    busy_lock: bool,
    peers: Vec<Machine>,
    asked: Option<Instant>,
    asking: bool,
    net_err: String,
    seen: HashMap<String, String>, // trạng thái đã ghi vào nhật ký của từng máy
    pub outlets: Vec<Outlet>,
    pub plugged: usize,
    pub present_busy: bool,
}

/// Chỉ luồng cửa sổ dùng.
#[derive(Default)]
pub struct Ui {
    controls: HashMap<i32, Wnd>,
    shown: HashMap<i32, String>, // chữ đang hiện, để không vẽ lại khi không đổi
    qr: usize,
    machines: Vec<Machine>, // theo thứ tự trong danh sách máy
    guests: Vec<Device>,    // theo thứ tự trong danh sách thiết bị
    finding: Finding,
    page: i32,
    page_of: HashMap<i32, i32>, // ô thuộc trang nào; không có là luôn hiện
    away: HashSet<i32>,         // ô đang ẩn vì trạng thái, dù đúng trang
    spots: HashMap<i32, Rect>,  // chỗ đặt ô, tính bằng điểm ảnh thật
    in_card: HashSet<Wnd>,
    headline: HashSet<Wnd>,
    list_procs: HashMap<Wnd, isize>,
    auto_shown: bool,
    editing: bool,                   // đang nhập mật khẩu mới thay mật khẩu đã lưu
    sure: Option<(String, Instant)>, // thiết bị đang chờ bấm gỡ lần hai
    hot: Wnd,                        // nút đang nằm dưới con trỏ
    hot_row: i32,                    // dòng có nút nằm dưới con trỏ
    down_row: i32,
    dot: u32,
    pub present: PresentPage,
}

impl Ui {
    pub fn control(&self, id: i32) -> Wnd {
        self.controls.get(&id).copied().unwrap_or(0)
    }
    pub fn is_away(&self, id: i32) -> bool {
        self.away.contains(&id)
    }
    pub fn page(&self) -> i32 {
        self.page
    }
}

static PANEL: OnceLock<Arc<Panel>> = OnceLock::new();

pub fn panel_wnd() -> Wnd {
    PANEL.get().map_or(0, |p| p.wnd())
}

/// Tạo cửa sổ và trả về hàm hiện nó ra trước.
pub fn start_panel(s: &Arc<Server>, visible: bool) -> Arc<dyn Fn() + Send + Sync> {
    let p = Arc::new(Panel {
        s: s.clone(),
        wnd: AtomicUsize::new(0),
        k: Skin::new(screen_dpi()),
        visible: AtomicBool::new(false),
        m: Mutex::default(),
        ui: Slot::new(Ui { hot_row: -1, down_row: -1, ..Ui::default() }),
    });
    let _ = PANEL.set(p.clone());
    let ready = Signal::new();
    let (me, done) = (p.clone(), ready.clone());
    go("cửa sổ chính", move || {
        me.create(visible);
        done.set();
        let wnd = me.wnd();
        if wnd != 0 {
            pump(|m| unsafe { IsDialogMessageW(hw(wnd), m) } != 0); // phím Tab, Enter giữa các nút
        }
    });
    ready.wait_forever();
    Arc::new(move || {
        log!("mở cửa sổ");
        post(p.wnd(), WM_SHOW, 0, 0);
    })
}

unsafe extern "system" fn panel_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    if let Some(r) = PANEL.get().and_then(|p| p.handle(w as Wnd, msg, a, b)) {
        return r;
    }
    DefWindowProcW(w, msg, a, b)
}

unsafe extern "system" fn list_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match PANEL.get() {
        Some(p) => p.list_message(w as Wnd, msg, a, b),
        None => DefWindowProcW(w, msg, a, b),
    }
}

pub fn edit_text(w: Wnd) -> String {
    let mut b = [0u16; 257];
    unsafe { SendMessageW(hw(w), WM_GETTEXT, b.len(), b.as_mut_ptr() as LPARAM) };
    let s = narrow(&b);
    for u in &mut b {
        unsafe { std::ptr::write_volatile(u, 0) }; // ô này có thể là mật khẩu
    }
    s
}

impl Panel {
    pub fn wnd(&self) -> Wnd {
        self.wnd.load(Ordering::SeqCst)
    }
    pub fn px(&self, n: i32) -> i32 {
        self.k.px(n)
    }
    /// Đang là phần phụ của HRemote 4: nhân lo địa chỉ, ghép máy và cập nhật, nên cửa sổ không
    /// có trang Ghép thiết bị.
    fn core(&self) -> bool {
        self.s.core_key.is_some()
    }
    pub fn ctl(&self, id: i32) -> Wnd {
        self.ui.with(|u| u.control(id))
    }
    pub fn refresh_all(&self) {
        redraw(self.wnd(), None);
    }
    pub fn redraw_one(&self, id: i32) {
        redraw(self.ctl(id), None);
    }

    /// Chạy f ở luồng khác.
    pub fn back(self: &Arc<Self>, name: &str, f: impl FnOnce(&Arc<Panel>) + Send + 'static) {
        let me = self.clone();
        go(name, move || f(&me));
    }

    pub fn set(&self, id: i32, text: &str) {
        let w = self.ui.with(|u| (u.shown.get(&id).map(String::as_str) != Some(text)).then(|| {
            u.shown.insert(id, text.into());
            u.control(id)
        }));
        if let Some(w) = w {
            set_text(w, &text.replace('\n', "\r\n"));
            unsafe { InvalidateRect(hw(w), std::ptr::null(), 1) };
        }
    }

    pub fn say(&self, s: impl Into<String>) {
        self.m.lock().message = s.into();
    }

    /// Hỏi trạng thái Tailscale và registry ở luồng riêng.
    fn poll(&self) {
        let (t, a) = if self.core() { Default::default() } else { (self.s.tail.state(), self.s.autostart()) };
        let l = self.s.desk.lock_state();
        let ask = {
            let mut m = self.m.lock();
            m.lock = l;
            m.tail = t;
            m.auto = a;
            let due = m.asked.is_none_or(|at| at.elapsed() > secs(12) && self.visible.load(Ordering::SeqCst));
            let ask = !m.asking && due;
            m.asking |= ask;
            ask
        };
        self.find_screens();
        if ask {
            self.find_machines();
        }
    }

    /// Hỏi Tailscale các máy cùng tài khoản và thử từng máy.
    fn find_machines(&self) {
        let got = self.s.tail.machines(&Ctx::new().with_timeout(secs(20)));
        let mut m = self.m.lock();
        m.asking = false;
        m.asked = Some(Instant::now());
        m.net_err.clear();
        match got {
            Err(e) => m.net_err = e.text,
            Ok((login, list)) => {
                for x in &list {
                    let mut now = x.status().to_string();
                    if let Some(e) = &x.err {
                        now += &format!(": {e}");
                    }
                    if m.seen.get(&x.host) != Some(&now) {
                        log!("máy {}: {now}", x.name);
                        m.seen.insert(x.host.clone(), now);
                    }
                }
                m.login = login;
                m.peers = list;
            }
        }
    }

    fn show(&self, page: i32) {
        let all: Vec<i32> = self.ui.with(|u| {
            u.page = page;
            u.page_of.keys().copied().collect()
        });
        for id in all {
            self.apply(id);
        }
        self.refresh_all();
        for id in id::TAB_ALL..=id::TAB_PRESENT {
            self.redraw_one(id);
        }
    }

    fn apply(&self, id: i32) {
        let (w, on) = self.ui.with(|u| (u.control(id), u.page_of.get(&id) == Some(&u.page) && !u.is_away(id)));
        unsafe { ShowWindow(hw(w), if on { SW_SHOW } else { SW_HIDE }) };
    }

    /// Ẩn hoặc hiện một ô theo trạng thái của trang.
    pub fn hide(&self, id: i32, away: bool) {
        if self.ui.with(|u| if away { u.away.insert(id) } else { u.away.remove(&id) }) {
            self.apply(id);
            self.refresh_all();
        }
    }

    pub fn enable(&self, id: i32, on: bool) {
        let w = hw(self.ctl(id));
        unsafe {
            if (IsWindowEnabled(w) != 0) != on {
                EnableWindow(w, on as i32);
            }
        }
    }

    /// Dời một ô; các số tính ở tỉ lệ 100%.
    fn put(&self, id: i32, x: i32, y: i32, w: i32, h: i32) {
        let at = rect(self.px(x), self.px(y), self.px(w), self.px(h));
        let moved = self.ui.with(|u| (u.spots.insert(id, at) != Some(at)).then(|| u.control(id)));
        if let Some(w) = moved {
            unsafe { SetWindowPos(hw(w), null_mut(), at.x, at.y, at.w, at.h, SWP_NOZORDER | SWP_NOACTIVATE) };
            redraw(w, None);
        }
    }

    /// Cập nhật trang "Máy của tôi".
    fn refresh_machines(&self) {
        let (login, mut list, asked, failed) = {
            let m = self.m.lock();
            (m.login.clone(), m.peers.clone(), m.asked.is_some(), !m.net_err.is_empty())
        };
        let (now, account) = if failed {
            list.clear();
            (Finding::Fail, "Các máy đăng nhập cùng tài khoản Tailscale".into())
        } else if !asked {
            (Finding::Wait, "Đang tìm các máy cùng tài khoản Tailscale".into())
        } else {
            (if list.is_empty() { Finding::None } else { Finding::Done }, format!("Tài khoản {login}"))
        };
        self.set(id::ACCOUNT, &account);
        if self.ui.with(|u| std::mem::replace(&mut u.finding, now) != now) {
            self.refresh_all();
        }
        self.hide(id::OPEN_TAIL, now != Finding::Fail);
        self.hide(id::MACHINES, list.is_empty());
        let key: String = list.iter().map(|m| format!("{}|{}{}\n", m.host, m.status(), m.version)).collect();
        if self.ui.with(|u| u.shown.get(&id::MACHINES) == Some(&key)) {
            return;
        }
        let n = self.selected(id::MACHINES);
        let names: Vec<String> = list.iter().map(|m| format!("{}, {}", m.name, m.status())).collect();
        let at = self.ui.with(|u| {
            let host = usize::try_from(n).ok().and_then(|n| u.machines.get(n)).map(|m| m.host.clone());
            let at = list.iter().position(|m| Some(&m.host) == host.as_ref()).unwrap_or(0);
            u.shown.insert(id::MACHINES, key);
            u.machines = list;
            at
        });
        self.fill(id::MACHINES, &names, at, MACHINE_TOP, ROW_TALL, 6);
    }

    fn control(&self, n: usize) {
        let Some(m) = self.ui.with(|u| u.machines.get(n).cloned()) else { return };
        if !m.online {
            return self.say(format!("{} đang tắt hoặc mất mạng.", m.name));
        }
        // Vẫn mở khi lần hỏi gần nhất chưa thấy HRemote ở đó: máy kia có thể vừa bật xong, và
        // cửa sổ điều khiển tự thử lại rồi nói rõ lý do.
        self.say("");
        view::open_view(&self.s, m);
    }

    fn open_tailscale(&self) {
        if let Err(e) = launch_tailscale() {
            log!("mở Tailscale: {e}");
            return self.say("Chưa mở được Tailscale. Hãy mở nó từ menu Start của Windows.");
        }
        self.m.lock().asked = Some(long_ago()); // hỏi lại ngay ở lần kiểm tra kế tiếp
    }

    fn refresh_core(&self) {
        let on = self.s.present.active();
        self.set(id::STATUS, if on { "Đang trình chiếu" } else { "Chạy cùng HRemote 4" });
        if self.ui.with(|u| std::mem::replace(&mut u.dot, if on { BAD } else { ACCENT })) == 0 {
            self.refresh_all();
        }
        let message = self.m.lock().message.clone();
        self.set(id::HINT, &message);
        self.refresh_machines();
        self.refresh_lock();
        self.refresh_present();
    }

    pub fn refresh(&self) {
        if self.core() {
            return self.refresh_core();
        }
        let (tail, auto, busy) = {
            let m = self.m.lock();
            (m.tail.clone(), m.auto, m.busy)
        };
        let (code, list) = self.s.devices.snapshot();
        let (status, dot) = if self.s.watching() > 0 {
            ("Có thiết bị đang xem", ACCENT)
        } else if !tail.problem.is_empty() {
            ("Tailscale chưa sẵn sàng", BAD)
        } else if tail.serving {
            ("Sẵn sàng, chưa ai xem", ACCENT)
        } else if tail.url.is_empty() {
            ("Đang kiểm tra Tailscale", OFF)
        } else {
            ("Chưa bật kết nối", OFF)
        };
        self.set(id::STATUS, status);
        if self.ui.with(|u| std::mem::replace(&mut u.dot, dot) != dot) {
            self.refresh_all();
        }
        self.set(
            id::ADDRESS,
            if !tail.problem.is_empty() {
                &tail.problem
            } else if tail.serving {
                &tail.url
            } else if !tail.url.is_empty() {
                "Bấm Bật kết nối để có địa chỉ"
            } else {
                "Đang kiểm tra Tailscale..."
            },
        );
        self.set(id::CONNECT, if busy { "Đang bật..." } else { "Bật kết nối" });
        self.enable(id::CONNECT, !busy);
        self.hide(id::CONNECT, tail.serving);
        self.put(id::CHECK, if tail.serving { 466 } else { 618 }, 209, 140, 40);
        self.hide(id::QR, !tail.serving);
        self.hide(id::QR_TEXT, tail.serving);
        self.show_qr(if tail.serving { &tail.url } else { "" });
        self.set(id::CODE, &format!("{} {}", &code[..4], &code[4..]));
        self.show_news();
        if self.ui.with(|u| std::mem::replace(&mut u.auto_shown, auto) != auto) {
            self.redraw_one(id::AUTO);
        }
        self.refresh_machines();
        self.refresh_lock();
        self.refresh_present();

        if self.ui.with(|u| u.sure.take_if(|(_, end)| Instant::now() > *end)).is_some() {
            self.say("");
            self.redraw_one(id::DEVICES);
        }
        let key = list.iter().fold(list.len().to_string(), |k, d| k + " " + &d.id);
        if self.ui.with(|u| u.shown.get(&id::DEVICES) != Some(&key)) {
            let names: Vec<String> = list.iter().map(|d| format!("{}, ghép ngày {}", d.name, d.added.format("%d/%m/%Y"))).collect();
            self.ui.with(|u| {
                u.shown.insert(id::DEVICES, key);
                u.guests = list;
            });
            self.fill(id::DEVICES, &names, 0, DEVICE_TOP, DEVICE_H, 3);
        }
    }

    /// Hiện việc cập nhật ở dòng tin và trên nút Cập nhật.
    fn show_news(&self) {
        let mut message = self.m.lock().message.clone();
        let n = self.s.up.get();
        let label = match n.stage.as_str() {
            NEWS_CHECK => "Đang hỏi bản mới".into(),
            NEWS_DOWNLOAD => format!("Đang tải bản {}: {}%", n.version, n.percent),
            NEWS_INSTALL => format!("Đang cài bản {}", n.version),
            NEWS_OFFER | NEWS_WAIT => format!("Cập nhật lên bản {}", n.version),
            _ => "Cập nhật".into(),
        };
        if n.stage == NEWS_FAIL {
            message = n.note.clone();
        } else if !n.stage.is_empty() && n.stage != NEWS_CHECK {
            message = n.text() + ".";
        }
        let quiet = n.stage.is_empty() || n.stage == NEWS_FAIL;
        self.put(id::UPDATE, 352, 517, if quiet { 104 } else { 220 }, 40);
        self.set(id::UPDATE, &label);
        self.redraw_one(id::UPDATE);
        self.set(id::HINT, &message);
    }

    /// Chạy khi bấm nút Cập nhật trong cửa sổ hoặc trong menu cạnh đồng hồ.
    fn update(&self) {
        self.say("");
        match self.s.update_now(&self.s.release_page) {
            Err(e) => self.say(e.text),
            Ok((message, false)) => self.say(message),
            Ok(_) => {}
        }
        post(self.wnd(), WM_NEWS, 0, 0);
    }

    fn connect(&self) {
        {
            let mut m = self.m.lock();
            if std::mem::replace(&mut m.busy, true) {
                return;
            }
            m.message.clear();
        }
        match self.s.tail.serve() {
            Err(e) => {
                log!("bật kết nối: {e}");
                self.say(e.text);
            }
            Ok(Some(link)) => {
                self.say("Tailscale cần bạn đồng ý một lần trong trang vừa mở. Xong thì bấm Bật kết nối lần nữa.");
                open_link(&link);
            }
            Ok(None) => {
                self.poll();
                self.test();
            }
        }
        self.poll();
        self.m.lock().busy = false;
    }

    fn test(&self) {
        self.say("Đang kiểm tra. Lần đầu có thể mất tới một phút để Tailscale cấp chứng chỉ.");
        self.say(self.s.tail.diagnose());
    }

    fn command(self: &Arc<Self>, id: i32) {
        let set = |f: fn(&mut crate::account::Options)| {
            if let Err(e) = self.s.settings.change(f) {
                self.say(format!("Không lưu được lựa chọn: {e}"));
            }
            self.redraw_one(id);
        };
        match id {
            id::QUIT | id::UPDATE | id::CONNECT | id::CHECK if self.core() => {}
            id::CONNECT => self.back("bật kết nối", |p| p.connect()),
            id::CHECK => self.back("kiểm tra kết nối", |p| p.test()),
            id::AUTO => self.back("tự chạy", |p| {
                let on = !p.m.lock().auto;
                if let Err(e) = p.s.change_autostart(on) {
                    p.say(format!("Không đặt được tự chạy: {e}"));
                }
                p.poll();
            }),
            id::INSTALL | id::UNINSTALL => self.back("cài phần mở khóa", move |p| p.install_lock(id == id::UNINSTALL)),
            id::SAVE => self.save_secret(),
            id::CHANGE => {
                let editing = self.ui.with(|u| {
                    u.editing = !u.editing;
                    u.editing
                });
                self.refresh_lock();
                if editing {
                    unsafe { SetFocus(hw(self.ctl(id::SECRET))) };
                }
            }
            id::OPEN_TAIL => self.back("mở Tailscale", |p| p.open_tailscale()),
            id::FORGET => {
                match lock::forget_secret() {
                    Err(e) => self.say(format!("Chưa xóa được mật khẩu: {e}")),
                    Ok(()) => self.say("Đã xóa mật khẩu đã lưu."),
                }
                self.back("hỏi trạng thái", |p| p.poll());
            }
            id::AUTO_UNLOCK => set(|o| o.auto_unlock = !o.auto_unlock),
            id::RELOCK => set(|o| o.no_relock = !o.no_relock),
            id::TAB_ALL..=id::TAB_PRESENT => {
                self.ui.with(|u| u.sure = None);
                self.say("");
                self.show(id - id::TAB_ALL);
            }
            id::TRUST => set(|o| o.code_only = !o.code_only),
            id::UPDATE => self.back("hỏi bản mới", |p| p.update()),
            id::AUTO_UPDATE => set(|o| o.no_auto_update = !o.no_auto_update),
            id::AWAKE => set(|o| o.may_sleep = !o.may_sleep),
            id::QUIT => self.s.quit.set(),
            _ => self.present_command(id),
        }
        self.refresh();
    }

    /// Vẽ địa chỉ thành mã QR; chỉ vẽ lại khi địa chỉ đổi.
    fn show_qr(&self, url: &str) {
        if self.ui.with(|u| u.shown.insert(id::QR, url.into()).unwrap_or_default() == url) {
            return;
        }
        let mut bitmap: HBITMAP = null_mut();
        if !url.is_empty() {
            let c = match qrcodegen::QrCode::encode_text(url, qrcodegen::QrCodeEcc::Medium) {
                Ok(c) => c,
                Err(e) => return log!("tạo mã QR: {e}"),
            };
            const QUIET: i32 = 2; // ô trắng quanh mã rộng thêm, tổng viền vẫn trên 4 ô
            let side = c.size() + 2 * QUIET;
            let scale = (self.px(178) / side).max(1);
            let n = side * scale;
            unsafe {
                let mut bits = null_mut();
                bitmap = CreateDIBSection(null_mut(), &super::desk::header(n, -n, 32), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                if bitmap.is_null() {
                    return;
                }
                let pix = std::slice::from_raw_parts_mut(bits as *mut u32, (n * n) as usize);
                for (i, p) in (0..).zip(pix) {
                    *p = if c.get_module(i % n / scale - QUIET, i / n / scale - QUIET) { 0 } else { 0xFFFFFF };
                }
            }
        }
        unsafe { SendMessageW(hw(self.ctl(id::QR)), STM_SETIMAGE, IMAGE_BITMAP as usize, bitmap as LPARAM) };
        let old = self.ui.with(|u| std::mem::replace(&mut u.qr, bitmap as usize));
        if old != 0 {
            unsafe { DeleteObject(old as HGDIOBJ) };
        }
        self.refresh_all();
    }

    fn handle(self: &Arc<Self>, wnd: Wnd, msg: u32, w: usize, l: isize) -> Option<isize> {
        match msg {
            WM_COMMAND => {
                let (id, what) = ((w & 0xFFFF) as i32, w >> 16 & 0xFFFF);
                if what == 0 {
                    self.command(id); // bấm nút, không phải đổi lựa chọn trong danh sách
                } else if what == LBN_DBLCLK as usize && id == id::MACHINES {
                    self.press_row(id, self.selected(id));
                }
            }
            WM_TIMER if w == TIMER_HOVER => self.check_hover(),
            WM_TIMER => {
                self.back("hỏi trạng thái", |p| p.poll());
                self.refresh();
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => painting(wnd, |dc, _| {
                let (w, h) = client(wnd);
                if let Some(mut s) = Surface::new(w, h, BACK) {
                    self.ui.with(|u| self.scenery(u, &mut s, 0, 0));
                    s.show(dc, 0, 0);
                }
            }),
            WM_DRAWITEM => {
                let d = unsafe { &*(l as *const DRAWITEMSTRUCT) };
                let at = area_of(&d.rcItem);
                if let Some(mut s) = Surface::new(at.w, at.h, BACK) {
                    self.ui.with(|u| self.draw_item(u, &mut s, d));
                    s.show(d.hDC, at.x, at.y);
                }
                return Some(1);
            }
            WM_MEASUREITEM => {
                let m = unsafe { &mut *(l as *mut MEASUREITEMSTRUCT) };
                m.itemHeight = self.px(if m.CtlID as i32 == id::MACHINES { ROW_TALL } else { DEVICE_H }) as u32;
                return Some(1);
            }
            WM_SETCURSOR => {
                self.hover(w);
                return None;
            }
            WM_NEWS => self.show_news(),
            WM_SHOW => {
                self.visible.store(true, Ordering::SeqCst);
                self.s.open.store(true, Ordering::SeqCst);
                self.refresh();
                unsafe {
                    ShowWindow(hw(wnd), SW_RESTORE);
                    SetForegroundWindow(hw(wnd));
                }
            }
            WM_CLOSE => {
                log!("ẩn cửa sổ");
                self.visible.store(false, Ordering::SeqCst);
                self.s.open.store(false, Ordering::SeqCst);
                unsafe { ShowWindow(hw(wnd), SW_HIDE) };
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => return Some(self.colors(w as HDC, l as Wnd)),
            _ => return None,
        }
        Some(0)
    }

    fn create(self: &Arc<Self>, visible: bool) {
        let px = |n| self.px(n);
        let class = if self.core() { CORE_CLASS } else { "HRemotePanel" };
        register(class, Some(panel_proc), ClassLook { icon: app_hicon(px(32)), back: brush(BACK), ..ARROW });
        const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut r = RECT { right: px(PANEL_WIDTH), bottom: px(PANEL_HEIGHT), ..NO_RECT };
        unsafe { AdjustWindowRectEx(&mut r, STYLE, 0, 0) };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let at = rect(((metric(0) - w) / 2).max(0), ((metric(1) - h) / 2).max(0), w, h);
        let title = if self.core() { "HRemote 4: máy của tôi, trình chiếu, mở khóa".to_string() } else { format!("HRemote {VERSION}") };
        let wnd = create(0, class, &title, STYLE, at, 0, 0);
        if wnd == 0 {
            return log!("tạo cửa sổ: {}", last());
        }
        self.wnd.store(wnd, Ordering::SeqCst);
        dark_title(wnd);
        self.controls(wnd);

        if let Some(c) = &self.s.crash {
            self.say(format!("Lần chạy trước HRemote dừng vì lỗi, xem tệp {}", c.display()));
        }
        if let Some(from) = &self.s.from {
            self.say(format!("Đã cập nhật từ bản {from} lên bản {VERSION}."));
        }
        *self.s.up.tell.lock() = Some(Arc::new(move || post(wnd, WM_NEWS, 0, 0)));
        let me = self.clone();
        self.s.hooks.lock().ask_update = Arc::new(move || me.update());
        self.back("hỏi trạng thái lần đầu", |p| {
            p.poll();
            if p.core() {
                return;
            }
            p.s.tail.serve_plain();
            if p.s.tail.state().serving {
                p.test();
            }
        });
        self.refresh();
        unsafe { SetTimer(hw(wnd), 1, 1000, None) };
        self.show(PAGE_MACHINES);
        self.visible.store(visible, Ordering::SeqCst);
        self.s.open.store(visible, Ordering::SeqCst);
        if visible {
            unsafe {
                ShowWindow(hw(wnd), SW_SHOW);
                SetForegroundWindow(hw(wnd));
            }
        }
    }

    fn controls(self: &Arc<Self>, wnd: Wnd) {
        let (k, core) = (self.k, self.core());
        let only_alone = |page| if core { NO_PAGE } else { page };
        let (normal, bold, small, big) = (k.normal, k.bold, k.small, k.big);
        let title = make_font(self.px(18), 600);
        // Trang và nền của các ô sắp tạo; trang -1 là luôn hiện.
        let place = std::cell::Cell::new((-1, false));
        let add = |id: i32, class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, f: Font| -> Wnd {
            let at = rect(self.px(x), self.px(y), self.px(w), self.px(h));
            let c = create(0, class, text, style | WS_CHILD | WS_VISIBLE, at, wnd, id as usize);
            if c == 0 {
                log!("tạo ô {id}: {}", last());
            }
            unsafe { SendMessageW(hw(c), WM_SETFONT, f, 1) };
            let (page, card) = place.get();
            self.ui.with(|u| {
                u.controls.insert(id, c);
                u.shown.insert(id, text.into());
                u.spots.insert(id, at);
                if card {
                    u.in_card.insert(c);
                }
                if page >= 0 {
                    u.page_of.insert(id, page);
                }
            });
            c
        };
        const READ_ONLY: u32 = (ES_READONLY | ES_AUTOHSCROLL) as u32;
        const MULTILINE: u32 = (ES_READONLY | ES_MULTILINE) as u32;
        const OWN: u32 = BS_OWNERDRAW as u32 | WS_TABSTOP;
        const ROWS: u32 = (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32 | WS_VSCROLL | WS_TABSTOP;
        let notes = std::cell::Cell::new(id::NOTE);
        let note = |text: &str, x, y, w, h, f| {
            notes.set(notes.get() + 1);
            add(notes.get(), "STATIC", text, 0, x, y, w, h, f)
        };
        let heading = |text: &str| {
            let c = note(text, PAGE_LEFT, 22, PAGE_WIDE, 28, title);
            self.ui.with(|u| u.headline.insert(c));
        };
        let button = |id, text: &str, x, y, w, h| {
            add(id, "BUTTON", text, OWN, x, y, w, h, normal);
        };

        for (i, text) in (0..).zip(["Máy của tôi", "Ghép thiết bị", "Cài đặt", "Trình chiếu"]) {
            let (page, row) = match (core, i) {
                (false, _) => (-1, i),
                (true, PAGE_THIS) => (NO_PAGE, i),
                (true, _) => (-1, i.min(1).max(i - 1)),
            };
            place.set((page, false));
            button(id::TAB_ALL + i, text, 12, 65 + 44 * row, 192, 40);
        }
        place.set((-1, false));
        add(id::STATUS, "STATIC", "", 0, 42, 573, 168, 20, small);
        place.set((only_alone(-1), false));
        note(&format!("Bản {VERSION}"), 28, 593, 180, 20, small);

        place.set((PAGE_MACHINES, false));
        heading("Máy của tôi");
        add(id::ACCOUNT, "STATIC", "", 0, PAGE_LEFT, 50, PAGE_WIDE, 20, small);
        add(id::MACHINES, "LISTBOX", "", ROWS, PAGE_LEFT, MACHINE_TOP, PAGE_WIDE, ROW_TALL, normal);
        button(id::OPEN_TAIL, "Mở Tailscale", 493, MACHINE_TOP + 128, 130, 40);

        place.set((only_alone(PAGE_THIS), false));
        heading("Ghép thiết bị");
        place.set((only_alone(PAGE_THIS), true));
        add(id::QR, "STATIC", "", SS_BITMAP | SS_CENTERIMAGE, 256, 81, 178, 178, normal);
        add(id::QR_TEXT, "STATIC", "Mã QR hiện ở đây sau khi bật kết nối", SS_CENTER, 268, 148, 154, 44, small);
        note("1. Quét bằng camera, hoặc mở địa chỉ", 466, 87, 400, 20, small);
        add(id::ADDRESS, "EDIT", "", READ_ONLY | WS_TABSTOP, 462, 107, 398, 22, bold);
        note("2. Nhập mã này, dùng một lần", 466, 138, 400, 20, small);
        add(id::CODE, "STATIC", "", 0, 464, 157, 400, 46, big);
        button(id::CONNECT, "Bật kết nối", 466, 209, 140, 40);
        button(id::CHECK, "Kiểm tra kết nối", 618, 209, 140, 40);
        place.set((only_alone(PAGE_THIS), false));
        note("Được điều khiển máy này", PAGE_LEFT, 293, PAGE_WIDE, 20, small);
        add(id::DEVICES, "LISTBOX", "", ROWS, PAGE_LEFT, DEVICE_TOP, PAGE_WIDE, DEVICE_H, normal);

        place.set((PAGE_SETTINGS, false));
        heading("Cài đặt");
        note(if core { "Nguồn điện" } else { "Chạy và kết nối" }, PAGE_LEFT, 64, PAGE_WIDE, 20, small);
        button(id::AWAKE, "Giữ máy thức khi cắm điện", PAGE_LEFT, if core { 92 } else { 240 }, PAGE_WIDE, 52);
        place.set((only_alone(PAGE_SETTINGS), false));
        button(id::AUTO, "Tự chạy cùng Windows", PAGE_LEFT, 92, PAGE_WIDE, 48);
        button(id::TRUST, "Máy của tôi vào không cần mã", PAGE_LEFT, 140, PAGE_WIDE, 52);
        button(id::AUTO_UPDATE, "Tự cập nhật bản mới", PAGE_LEFT, 192, PAGE_WIDE, 48);
        place.set((PAGE_SETTINGS, false));
        note("Mở khóa máy này từ xa", PAGE_LEFT, LOCK_TOP - 28, PAGE_WIDE, 20, small);
        place.set((PAGE_SETTINGS, true));
        add(id::LOCK_NAME, "STATIC", "", 0, 256, LOCK_TOP + 13, 228, 21, bold);
        add(id::LOCK_TEXT, "STATIC", "", 0, 256, LOCK_TOP + 34, 228, 20, small);
        add(id::SECRET, "EDIT", "", (ES_PASSWORD | ES_AUTOHSCROLL) as u32 | WS_TABSTOP, 504, LOCK_TOP + 24, 136, 20, normal);
        button(id::SAVE, "Lưu", 660, LOCK_TOP + 14, 80, 40);
        button(id::CHANGE, "Đổi", 728, LOCK_TOP + 14, 60, 40);
        button(id::FORGET, "Xóa", 796, LOCK_TOP + 14, 64, 40);
        button(id::INSTALL, "Cài phần này", 740, LOCK_TOP + 14, 120, 40);
        button(id::UNINSTALL, "Gỡ cài đặt", 752, LOCK_TOP + 14, 108, 40);
        place.set((PAGE_SETTINGS, false));
        button(id::AUTO_UNLOCK, "Tự mở khóa khi bắt đầu điều khiển", PAGE_LEFT, LOCK_TOP + 68, PAGE_WIDE, 48);
        button(id::RELOCK, "Khóa lại khi không ai dùng", PAGE_LEFT, LOCK_TOP + 116, PAGE_WIDE, 52);
        place.set((only_alone(PAGE_SETTINGS), false));
        note(&format!("HRemote {VERSION}"), PAGE_LEFT, 527, 110, 20, small);
        button(id::UPDATE, "", 352, 517, 220, 40);
        button(id::QUIT, "Thoát hẳn", 742, 517, 134, 40);

        place.set((PAGE_PRESENT, false));
        heading("Trình chiếu");
        self.create_present(&|id, class: &str, text: &str, style, x, y, w, h| {
            add(id, class, text, style, x, y, w, h, normal);
        });

        place.set((-1, false));
        add(id::HINT, "EDIT", "", MULTILINE, PAGE_LEFT - 4, 573, PAGE_WIDE + 4, 42, small);
        for id in [id::DEVICES, id::MACHINES] {
            let w = self.ctl(id);
            unsafe {
                SetWindowTheme(hw(w), wide("DarkMode_Explorer").as_ptr(), std::ptr::null());
                let old = GetWindowLongPtrW(hw(w), GWLP_WNDPROC);
                self.ui.with(|u| u.list_procs.insert(w, old));
                SetWindowLongPtrW(hw(w), GWLP_WNDPROC, list_proc as *const () as isize);
            }
        }
    }

    /* ---- vẽ ---- */

    /// Vẽ nền, các thẻ và chữ tĩnh của trang đang mở, với gốc của s ở điểm (ox, oy) của cửa
    /// sổ. Các nút cũng gọi nó để có đúng phần nền nằm dưới mình.
    fn scenery(&self, u: &Ui, s: &mut Surface, ox: i32, oy: i32) {
        let k = self.k;
        let px = |n| k.px(n);
        let card = |s: &mut Surface, y: i32, h: i32| {
            // y, h là điểm ảnh thật
            let (x, w) = (px(PAGE_LEFT), px(PAGE_WIDE));
            s.round(x - ox, y - oy, w, h, px(16), EDGE);
            s.round(x + 1 - ox, y + 1 - oy, w - 2, h - 2, px(16) - 1, CARD);
        };
        let text = |s: &mut Surface, t: &str, y: i32, font, c| {
            s.text(t, rect(px(PAGE_LEFT + 16) - ox, px(y) - oy, px(PAGE_WIDE - 32), px(22)), font, c, CENTER);
        };
        s.round(px(SIDE_WIDTH) - 1 - ox, -oy, 1, px(PANEL_HEIGHT), 0, EDGE);
        s.logo(px(20) - ox, px(17) - oy, px(28));
        s.text("HRemote", rect(px(58) - ox, px(17) - oy, px(140), px(28)), k.head, INK, LEFT);
        s.round(px(28) - ox, px(579) - oy, px(8), px(8), px(4), u.dot);
        match u.page {
            PAGE_MACHINES => match u.finding {
                Finding::Done => card(s, px(MACHINE_TOP), (u.machines.len() as i32).min(6) * px(ROW_TALL)),
                Finding::Wait => {
                    card(s, px(MACHINE_TOP), 3 * px(ROW_TALL));
                    for (i, w) in (0..).zip([210, 170, 240]) {
                        let y = px(MACHINE_TOP) + i * px(ROW_TALL) - oy;
                        s.round(px(PAGE_LEFT + 16) - ox, y + px(22), px(24), px(24), px(6), KEY);
                        s.round(px(PAGE_LEFT + 52) - ox, y + px(27), px(w), px(14), px(7), KEY);
                    }
                }
                Finding::None => {
                    card(s, px(MACHINE_TOP), px(160));
                    s.sign("monitor", px(546) - ox, px(MACHINE_TOP + 28) - oy, px(24), SOFT);
                    text(s, "Chưa có máy nào khác", MACHINE_TOP + 62, k.bold, INK);
                    text(s, "Cài Tailscale và HRemote trên máy kia, đăng nhập cùng tài khoản.", MACHINE_TOP + 88, k.small, SOFT);
                    text(s, "Máy sẽ tự hiện ở đây.", MACHINE_TOP + 108, k.small, SOFT);
                }
                Finding::Fail => {
                    card(s, px(MACHINE_TOP), px(200));
                    s.sign("lost", px(546) - ox, px(MACHINE_TOP + 28) - oy, px(24), SOFT);
                    text(s, "Chưa đọc được danh sách máy", MACHINE_TOP + 62, k.bold, INK);
                    text(s, "Tailscale trên máy này đang tắt hoặc chưa đăng nhập.", MACHINE_TOP + 88, k.small, SOFT);
                }
            },
            PAGE_THIS => {
                card(s, px(65), px(210));
                s.round(px(252) - ox, px(77) - oy, px(186), px(186), px(12), qr_back(u));
                if u.guests.is_empty() {
                    card(s, px(DEVICE_TOP), px(DEVICE_H));
                    text(s, "Chưa có thiết bị nào. Quét mã ở trên để ghép iPhone hoặc iPad.", DEVICE_TOP + 18, k.small, SOFT);
                } else {
                    card(s, px(DEVICE_TOP), (u.guests.len() as i32).min(3) * px(DEVICE_H));
                }
            }
            PAGE_SETTINGS => {
                card(s, px(92), px(if self.core() { 52 } else { 200 }));
                card(s, px(LOCK_TOP), px(168));
                for &y in &[92 + 48, 92 + 100, 92 + 148, LOCK_TOP + 68, LOCK_TOP + 116][if self.core() { 3 } else { 0 }..] {
                    s.round(px(PAGE_LEFT) + 1 - ox, px(y) - oy, px(PAGE_WIDE) - 2, 1, 0, EDGE);
                }
                if !u.is_away(id::SECRET) {
                    s.round(px(492) - ox, px(LOCK_TOP + 14) - oy, px(160), px(40), px(12), KEY);
                }
            }
            _ => self.present_scenery(u, s, ox, oy),
        }
    }

    /// Chọn màu chữ và nền cho ô chữ, ô địa chỉ và danh sách.
    fn colors(&self, dc: HDC, control: Wnd) -> isize {
        let (ink, back) = self.ui.with(|u| {
            let is = |list: &[i32]| list.iter().any(|&id| u.control(id) == control);
            let mut ink = if u.headline.contains(&control) || is(&[id::ADDRESS, id::CODE, id::LOCK_NAME, id::HINT]) { INK } else { SOFT };
            let mut back = if u.in_card.contains(&control) { CARD } else { BACK };
            if is(&[id::SECRET, id::PRESENT_ORG, id::PRESENT_MEETING]) {
                (ink, back) = (INK, KEY);
            } else if is(&[id::QR]) {
                back = qr_back(u);
            } else if is(&[id::QR_TEXT]) {
                back = KEY;
            }
            (ink, back)
        });
        unsafe {
            SetTextColor(dc, color_ref(ink));
            SetBkColor(dc, color_ref(back));
        }
        brush(back) as isize
    }

    fn draw_item(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT) {
        let id = d.CtlID as i32;
        let k = self.k;
        let px = |n| k.px(n);
        let at = u.spots.get(&id).copied().unwrap_or_default();
        self.scenery(u, s, at.x + d.rcItem.left, at.y + d.rcItem.top);
        let (w, h) = (s.w, s.h);
        let disabled = d.itemState & ODS_DISABLED != 0;
        match id {
            id::MACHINES => return self.draw_machine(u, s, d),
            id::DEVICES => return self.draw_guest(u, s, d),
            id::AUTO | id::TRUST | id::AUTO_UPDATE | id::AWAKE | id::AUTO_UNLOCK | id::RELOCK | id::PRESENT | id::PRESENT_CLOCK => {
                return self.draw_switch(u, s, d)
            }
            _ => {}
        }
        let hot = u.hot == d.hwndItem as Wnd && !disabled || d.itemState & ODS_SELECTED != 0;
        if (id::TAB_ALL..=id::TAB_PRESENT).contains(&id) {
            return self.draw_tab(u, s, d, hot);
        }
        let n = self.s.up.get();
        let look = match id {
            id::CONNECT | id::SAVE | id::INSTALL | id::OPEN_TAIL => Look::Main,
            id::UPDATE if n.can_start() => Look::Main,
            id::PRESENT_GO => if self.s.present.active() { Look::Bad } else { Look::Main },
            id::QUIT | id::FORGET | id::UNINSTALL => Look::Bad,
            _ => Look::Key,
        };
        let r = rect(0, 0, w, h);
        button(s, &k, r, "", look, hot, ring(d));
        let mut ink = look.ink();
        if disabled || self.present_chosen(id) {
            s.fill(r, px(12), TINT);
            ink = ACCENT;
        }
        if id == id::UPDATE && n.stage == NEWS_DOWNLOAD && n.percent > 0 {
            s.round(0, 0, (w * n.percent / 100).max(px(24)).min(w), h, px(12), TINT);
        }
        let mut left = 0;
        if id == id::QUIT {
            s.sign("power", px(18), (h - px(18)) / 2, px(18), ink);
            left = px(30);
        }
        let label = u.shown.get(&id).map_or("", String::as_str);
        s.text(label, rect(left, 0, w - left, h), look.font(&k), ink, CENTER);
    }

    /// Vẽ một mục của menu bên trái.
    fn draw_tab(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT, hot: bool) {
        let (id, k, w, h) = (d.CtlID as i32, self.k, s.w, s.h);
        let px = |n| k.px(n);
        let (mut ink, mut font) = (SOFT, k.normal);
        if id - id::TAB_ALL == u.page {
            s.round(0, 0, w, h, px(12), TINT);
            (ink, font) = (ACCENT, k.bold);
        } else if hot {
            s.round(0, 0, w, h, px(12), KEY);
            ink = INK;
        }
        if ring(d) {
            s.round(0, h / 2 - px(8), px(3), px(16), px(2), ACCENT);
        }
        let sign = ["monitor", "pair", "gear", "project"][(id - id::TAB_ALL) as usize];
        s.sign(sign, px(12), (h - px(20)) / 2, px(20), ink);
        s.text(&u.shown[&id], rect(px(42), 0, w - px(46), h), font, ink, LEFT);
    }

    /// Vẽ một dòng có công tắc, bấm vào đâu trên dòng cũng được.
    fn draw_switch(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT) {
        let (k, w, h) = (self.k, s.w, s.h);
        let px = |n| k.px(n);
        let o = self.s.settings.get();
        let (name, hint, on) = match d.CtlID as i32 {
            id::AUTO => ("Tự chạy cùng Windows", "", self.m.lock().auto),
            id::TRUST => ("Máy của tôi vào không cần mã", "Áp dụng cho máy cùng tài khoản Tailscale", !o.code_only),
            id::AUTO_UPDATE => ("Tự cập nhật bản mới", "", !o.no_auto_update),
            id::AWAKE => ("Giữ máy thức khi cắm điện", "Để lúc nào cũng vào được từ xa. Màn hình vẫn tự tắt.", !o.may_sleep),
            id::AUTO_UNLOCK => ("Tự mở khóa khi bắt đầu điều khiển", "", o.auto_unlock),
            id::RELOCK => ("Khóa lại khi không ai dùng", "Sau 2 phút không ai điều khiển và không ai dùng máy", !o.no_relock),
            id => self.present_switch(id),
        };
        if u.hot == d.hwndItem as Wnd || ring(d) {
            s.round(px(4), px(4), w - px(8), h - px(8), px(12), KEY);
        }
        let right = w - px(16);
        s.toggle(right - px(40), (h - px(24)) / 2, px(40), px(24), on);
        self.two_lines(s, name, hint, k.normal, px(16), right - px(56));
    }

    /// Viết tên và dòng giải thích, cả cụm nằm giữa chiều cao của dòng.
    fn two_lines(&self, s: &mut Surface, name: &str, hint: &str, font: Font, left: i32, right: i32) {
        let px = |n| self.px(n);
        if hint.is_empty() {
            return s.text(name, rect(left, 0, right - left, s.h), font, INK, LEFT);
        }
        let top = s.h / 2 - px(20);
        s.text(name, rect(left, top, right - left, px(21)), font, INK, LEFT);
        s.text(hint, rect(left, top + px(20), right - left, px(20)), self.k.small, SOFT, LEFT);
    }

    /// Nút nằm trong một dòng của danh sách.
    fn row_button(&self, list: i32, w: i32, h: i32) -> Rect {
        let px = |n| self.px(n);
        let wide = if list == id::DEVICES { 76 } else { 104 };
        rect(w - px(16) - px(wide), (h - px(40)) / 2, px(wide), px(40))
    }

    /// Vẽ vạch ngăn, viền chọn của một dòng và cho biết nút có đang sáng không.
    fn row_base(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT) -> bool {
        let px = |n| self.px(n);
        if d.itemID > 0 {
            s.round(1, 0, s.w - 2, 1, 0, EDGE);
        }
        if ring(d) && d.itemState & ODS_SELECTED != 0 {
            s.round(px(4), px(4), s.w - px(8), s.h - px(8), px(12), KEY);
        }
        u.hot == d.hwndItem as Wnd && u.hot_row == d.itemID as i32
    }

    fn draw_machine(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT) {
        let Some(m) = u.machines.get(d.itemID as usize) else { return };
        let (k, w, h) = (self.k, s.w, s.h);
        let px = |n| k.px(n);
        let hot = self.row_base(u, s, d);
        let ready = m.online && !m.version.is_empty();
        let (line, dot) = if ready { (INK, ACCENT) } else { (SOFT, OFF) };
        s.sign("monitor", px(16), (h - px(20)) / 2, px(20), line);
        let mut right = w - px(16);
        if m.online {
            let b = self.row_button(id::MACHINES, w, h);
            // Máy sẵn sàng luôn đứng đầu.
            button(s, &k, b, "Điều khiển", if ready && d.itemID == 0 { Look::Main } else { Look::Key }, hot, false);
            right = b.x - px(14);
        }
        if !m.version.is_empty() {
            let t = format!("Bản {}", m.version);
            let tw = s.width(&t, k.small) + 2;
            s.text(&t, rect(right - tw, 0, tw, h), k.small, SOFT, LEFT);
            right -= tw + px(12);
        }
        let (left, top) = (px(50), h / 2 - px(22));
        s.text(&m.name, rect(left, top, right - left, px(22)), k.bold, INK, LEFT);
        s.round(left, top + px(29), px(8), px(8), px(4), dot);
        s.text(m.status(), rect(left + px(14), top + px(22), right - left - px(14), px(22)), k.small, SOFT, LEFT);
    }

    fn draw_guest(&self, u: &Ui, s: &mut Surface, d: &DRAWITEMSTRUCT) {
        let Some(g) = u.guests.get(d.itemID as usize) else { return };
        let (w, h) = (s.w, s.h);
        let px = |n| self.px(n);
        let hot = self.row_base(u, s, d);
        s.sign(if g.node.is_empty() { "phone" } else { "monitor" }, px(16), (h - px(20)) / 2, px(20), INK);
        let b = self.row_button(id::DEVICES, w, h);
        let sure = u.sure.as_ref().is_some_and(|(id, _)| *id == g.id);
        button(s, &self.k, b, if sure { "Gỡ hẳn" } else { "Gỡ" }, Look::Bad, hot, false);
        self.two_lines(s, &g.name, &format!("Ghép ngày {}", g.added.format("%d/%m/%Y")), self.k.bold, px(50), b.x - px(12));
    }

    /// Được gọi mỗi khi con trỏ di trên cửa sổ hoặc một ô bên trong.
    fn hover(&self, control: Wnd) {
        let control = if control == self.wnd() { 0 } else { control };
        let old = self.ui.with(|u| std::mem::replace(&mut u.hot, control));
        if old == control {
            return;
        }
        for c in [old, control] {
            if c != 0 {
                redraw(c, None);
            }
        }
        unsafe {
            if control != 0 {
                SetTimer(hw(self.wnd()), TIMER_HOVER, 120, None); // Windows không báo khi con trỏ ra khỏi cửa sổ
            } else {
                KillTimer(hw(self.wnd()), TIMER_HOVER);
            }
        }
    }

    fn check_hover(&self) {
        let (x, y) = cursor();
        if unsafe { WindowFromPoint(POINT { x, y }) } as Wnd != self.ui.with(|u| u.hot) {
            self.hover(0);
        }
    }

    /* ---- hai danh sách: máy cùng tài khoản và thiết bị đã ghép ---- */

    // Mỗi dòng có một nút vẽ sẵn; bấm chuột vào nút, hoặc chọn dòng rồi nhấn Enter.
    fn list_message(self: &Arc<Self>, wnd: Wnd, msg: u32, w: usize, l: isize) -> isize {
        let old = self.ui.with(|u| u.list_procs.get(&wnd).copied().unwrap_or(0));
        let pass = || unsafe {
            let f: WNDPROC = std::mem::transmute(old);
            CallWindowProcW(f, hw(wnd), msg, w, l)
        };
        let id = if wnd == self.ctl(id::DEVICES) { id::DEVICES } else { id::MACHINES };
        // Dòng có nút nằm dưới con trỏ, -1 khi con trỏ không ở trên nút nào.
        let row = || unsafe {
            let at = SendMessageW(hw(wnd), LB_ITEMFROMPOINT, 0, l);
            let h = SendMessageW(hw(wnd), LB_GETITEMHEIGHT, 0, 0) as i32;
            let top = SendMessageW(hw(wnd), LB_GETTOPINDEX, 0, 0) as i32;
            let n = (at & 0xFFFF) as i32;
            if at >> 16 & 0xFFFF != 0 || h == 0 || !self.row_has_button(id, n) {
                return -1;
            }
            if self.row_button(id, client(wnd).0, h).has(low(l), high(l) - (n - top) * h) { n } else { -1 }
        };
        match msg {
            WM_GETDLGCODE if l != 0 && unsafe { (*(l as *const MSG)).wParam } == VK_RETURN as usize => {
                return pass() | DLGC_WANTMESSAGE as isize; // giữ phím Enter lại cho danh sách
            }
            WM_KEYDOWN if w == VK_RETURN as usize || w == VK_DELETE as usize && id == id::DEVICES => {
                self.press_row(id, self.selected(id));
                return 0;
            }
            WM_MOUSEMOVE => {
                let n = row();
                if self.ui.with(|u| std::mem::replace(&mut u.hot_row, n)) != n {
                    redraw(wnd, None);
                }
            }
            WM_LBUTTONDOWN => {
                let n = row();
                self.ui.with(|u| u.down_row = n);
            }
            WM_LBUTTONDBLCLK if row() >= 0 => return 0, // lần bấm đầu đã làm việc của nút
            WM_LBUTTONUP => {
                let down = self.ui.with(|u| std::mem::replace(&mut u.down_row, -1));
                let r = pass();
                if down >= 0 && row() == down {
                    self.press_row(id, down);
                }
                return r;
            }
            _ => {}
        }
        let r = pass();
        if matches!(msg, WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYDOWN) {
            redraw(wnd, None);
        }
        r
    }

    fn row_has_button(&self, id: i32, n: i32) -> bool {
        self.ui.with(|u| if id == id::MACHINES { u.machines.get(n as usize).is_some_and(|m| m.online) } else { (n as usize) < u.guests.len() })
    }

    fn selected(&self, id: i32) -> i32 {
        unsafe { SendMessageW(hw(self.ctl(id)), LB_GETCURSEL, 0, 0) as i32 }
    }

    fn press_row(&self, id: i32, n: i32) {
        if let Ok(n) = usize::try_from(n) {
            if id == id::MACHINES {
                self.control(n);
            } else if let Some(g) = self.ui.with(|u| u.guests.get(n).cloned()) {
                self.remove(&g);
            }
        }
        self.refresh();
    }

    /// Gỡ một thiết bị sau hai lần bấm, vì gỡ nhầm thì phải ghép lại từ đầu.
    fn remove(&self, g: &Device) {
        let sure = self.ui.with(|u| {
            let sure = u.sure.take().is_some_and(|(id, _)| id == g.id);
            if !sure {
                u.sure = Some((g.id.clone(), Instant::now() + secs(6)));
            }
            sure
        });
        self.redraw_one(id::DEVICES);
        if !sure {
            return self.say(format!("Bấm Gỡ hẳn để gỡ {}. Muốn điều khiển lại thì phải ghép lại bằng mã.", g.name));
        }
        match self.s.devices.remove(&g.id) {
            Err(e) => self.say(format!("Không gỡ được: {e}")),
            Ok(()) => self.say(format!("Đã gỡ {}.", g.name)),
        }
    }

    /// Nạp lại một danh sách và chỉnh chiều cao cho vừa số dòng.
    fn fill(&self, id: i32, names: &[String], chosen: usize, top: i32, row_high: i32, most: i32) {
        let list = hw(self.ctl(id));
        let px = |n| self.px(n);
        unsafe {
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for n in names {
                SendMessageW(list, LB_ADDSTRING, 0, wide(n).as_ptr() as LPARAM);
            }
            SendMessageW(list, LB_SETCURSEL, chosen, 0);
            let h = (names.len() as i32).max(1).min(most) * px(row_high);
            SetWindowPos(list, null_mut(), px(PAGE_LEFT), px(top), px(PAGE_WIDE), h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.hide(id, names.is_empty());
        self.refresh_all();
    }

    /* ---- thẻ "Mở khóa máy này từ xa" trong trang Cài đặt ---- */

    /// Dòng đầu của thẻ đổi theo trạng thái: chưa cài, cần cài lại, nhập mật khẩu, hoặc đã
    /// lưu. Mỗi lúc chỉ hiện đúng các nút dùng được.
    fn refresh_lock(&self) {
        let st = self.m.lock().lock;
        let ready = st.installed && !st.old;
        let editing = self.ui.with(|u| {
            u.editing &= ready && st.saved;
            u.editing
        });
        let entry = ready && (!st.saved || editing);
        let (name, text, wide) = if st.old {
            ("Phần Mở khóa cần cài lại", "Bấm Cài lại để tự mở khóa. Mật khẩu vẫn được giữ.", 350)
        } else if !st.installed {
            ("Phần Mở khóa chưa cài", "Windows hỏi quyền quản trị một lần. Hãy cài khi đang ngồi ở máy này.", 474)
        } else if entry {
            ("Mật khẩu Windows", "Mật khẩu hoặc PIN ở màn hình khóa", 228)
        } else if st.failed {
            ("Mật khẩu Windows", "Mật khẩu đã lưu không mở được máy. Bấm Đổi để nhập lại.", 460)
        } else {
            ("Mật khẩu Windows", "Đã lưu, mã hóa trên máy này", 460)
        };
        self.set(id::LOCK_NAME, name);
        self.put(id::LOCK_TEXT, 256, LOCK_TOP + 34, wide, 20);
        self.set(id::LOCK_TEXT, text);
        self.set(id::INSTALL, if st.old { "Cài lại" } else { "Cài phần này" });
        self.put(id::INSTALL, if st.old { 620 } else { 740 }, LOCK_TOP + 14, 120, 40);
        self.hide(id::INSTALL, ready);
        self.hide(id::UNINSTALL, !st.installed || ready && st.saved);
        self.hide(id::SECRET, !entry);
        self.hide(id::SAVE, !entry);
        self.hide(id::FORGET, !ready || !st.saved || entry);
        self.hide(id::CHANGE, !ready || !st.saved);
        self.set(id::CHANGE, if editing { "Hủy" } else { "Đổi" });
        if editing {
            self.put(id::CHANGE, 748, LOCK_TOP + 14, 112, 40);
        } else {
            self.put(id::CHANGE, 728, LOCK_TOP + 14, 60, 40);
        }
    }

    fn install_lock(&self, remove: bool) {
        if std::mem::replace(&mut self.m.lock().busy_lock, true) {
            return;
        }
        self.say(self.change_lock(remove));
        self.m.lock().busy_lock = false;
    }

    fn change_lock(&self, remove: bool) -> String {
        self.say("Hãy bấm Có trong hộp thoại của Windows.");
        if let Err(e) = lock::ask_admin(remove) {
            log!("phần Mở khóa: {e}");
            return e.text;
        }
        let end = Instant::now() + secs(40);
        while Instant::now() < end {
            self.poll();
            let st = self.m.lock().lock;
            if remove && !st.installed {
                return "Đã gỡ phần Mở khóa và xóa mật khẩu đã lưu.".into();
            }
            if !remove && st.installed && !st.old {
                return "Đã cài phần Mở khóa.".into();
            }
            std::thread::sleep(secs(1));
        }
        "Chưa làm xong. Thử lại, và kiểm tra phần mềm diệt virus có chặn HRemoteLock.exe không.".into()
    }

    fn save_secret(self: &Arc<Self>) {
        let secret = edit_text(self.ctl(id::SECRET));
        if secret.is_empty() {
            return self.say("Nhập mật khẩu trước rồi bấm Lưu.");
        }
        if let Err(e) = lock::save_secret(secret) {
            return self.say(format!("Chưa lưu được mật khẩu: {e}"));
        }
        set_text(self.ctl(id::SECRET), "");
        self.ui.with(|u| u.editing = false);
        let _ = self.s.settings.change(|o| o.auto_unlock = true);
        self.redraw_one(id::AUTO_UNLOCK);
        self.say("Đã lưu. Lần tới bắt đầu điều khiển, máy này tự mở khóa.");
        self.back("hỏi trạng thái", |p| p.poll());
    }
}

fn ring(d: &DRAWITEMSTRUCT) -> bool {
    d.itemState & (ODS_FOCUS | ODS_NOFOCUSRECT) == ODS_FOCUS
}

fn qr_back(u: &Ui) -> u32 {
    if u.qr != 0 { 0xFFFFFF } else { KEY }
}
