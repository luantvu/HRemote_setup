//! Vẽ trong lúc trình chiếu. Hình của vùng đang chiếu được giữ lại trong một cửa sổ phủ đúng
//! vùng đó, người dùng vẽ lên trên. Máy chiếu vốn chép lại vùng này nên tự hiện theo, tiến
//! trình chiếu không phải biết gì. Thanh công cụ là cửa sổ thứ hai, đứng ngoài vùng.

use super::apps::*;
use super::bar::{bar_wnd, hide_from_capture, round_region};
use super::desk::available;
use super::display::monitors_now;
use super::gdip::{open_gdiplus, Area, Face, Paper};
use super::ink::text_bounds;
use super::misc::known;
use super::os::*;
use super::panel::Panel;
use super::panel_present::ask_save;
use super::pick::{no_shot, picking};
use super::skin::*;
use super::stage::NO_STEAL;
use crate::base::*;
use crate::desktop::{rect, Frame, Rect};
use crate::picture::write_png;
use crate::present::area::{holds, tool_spot, Pane, Pt, MIN_AREA};
use crate::present::draw::*;
use crate::present::seat::{canvas_spot, inside};
use crate::present::{Hold, Scene};
use chrono::Local;
use parking_lot::Mutex;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::FOLDERID_Pictures;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const TIMER_CARET: usize = 2;
const NOTICE_TIME: Duration = Duration::from_secs(4);
const STAY: u32 = SWP_NOMOVE | SWP_NOSIZE;

struct Ink {
    p: Arc<Panel>,
    over: Scene, // cảnh đang chiếu lúc bắt đầu vẽ
    at: Rect,    // vùng đang vẽ và màn hình chứa nó, theo tọa độ của Windows
    screen: Rect,
    wnd: Wnd,
    tools: Wnd,
    skin: Skin,
    b: Board,
    shot: Surface, // hình của vùng lúc bắt đầu vẽ
    page: Paper,
    settled: Paper, // hình nền cùng các hình đã xong, dùng lại khi đang kéo một nét
    ready: bool,
    caret: bool,
    half: u16,
    bar: Bar,
    bar_at: Option<Rect>, // chỗ của thanh công cụ
    hot: Option<usize>,
    carry: Option<Pt>, // chỗ nắm khi đang kéo cả thanh công cụ
    secret: bool,
    hidden: bool,
    shape: Option<(i32, i32, Rect)>, // hình dạng cửa sổ thanh công cụ đang dùng
    notice: String,
    notice_until: Instant,
}

struct InkWindow {
    k: RefCell<Ink>,
    shown: Cell<bool>,
}

struct ToolWindow(Rc<InkWindow>);

static OPEN: AtomicBool = AtomicBool::new(false);
static WND: AtomicUsize = AtomicUsize::new(0);
/// Công cụ, cỡ, màu dùng lần trước.
static KEPT: Mutex<Memory> = Mutex::new(Memory::new());

/// Đang mở lớp vẽ.
pub fn inking() -> bool {
    OPEN.load(Ordering::SeqCst)
}

impl Panel {
    /// Mở lớp vẽ lên vùng đang chiếu, hoặc đóng nó.
    pub fn toggle_drawing(self: &Arc<Self>) {
        if OPEN.swap(true, Ordering::SeqCst) {
            return post(WND.load(Ordering::SeqCst), WM_CLOSE, 0, 0);
        }
        self.back("vẽ khi trình chiếu", |p| {
            if let Err(e) = p.draw() {
                log!("trình chiếu, vẽ: {e}");
                p.say(e.text);
            }
            WND.store(0, Ordering::SeqCst);
            OPEN.store(false, Ordering::SeqCst);
        });
    }

    fn draw(self: &Arc<Self>) -> Res<()> {
        let Some(now) = self.s.present.scene().filter(|s| s.area.w > 0) else { return Ok(()) };
        // from là chỗ lấy hình; khác at khi ứng dụng nằm trên máy chiếu
        let (mut at, mut from) = (now.area, now.area);
        if now.pane.full {
            from = self.projector_at();
            if from.w == 0 {
                return Ok(());
            }
            at = canvas_spot(monitor_with(now.area), from);
        } else if now.pane.wnd != 0 {
            at = raise(&now.pane);
            if at.w < MIN_AREA || at.h < MIN_AREA {
                return Err(err("Cửa sổ đang chiếu không còn trên màn hình nên chưa vẽ được."));
            }
            from = at;
        }
        let tied = now.pane.wnd != 0;
        let done = run(self, now, at, from);
        if tied {
            self.s.present.drawing(Pane::default());
        }
        done
    }
}

/// Màn hình chứa phần giữa của r, không có thì màn hình đầu tiên.
fn monitor_with(r: Rect) -> Rect {
    let list = monitors_now();
    list.iter().find(|m| inside(r, m.at)).or(list.first()).map_or(r, |m| m.at)
}

/// Đưa cửa sổ đang chiếu lên trước để vẽ lên nó, trả về phần của vùng chiếu đang nằm trên
/// màn hình.
fn raise(on: &Pane) -> Rect {
    let wnd = on.wnd as Wnd;
    if !exists(wnd) {
        return Rect::default();
    }
    if iconic(wnd) {
        unsafe { ShowWindowAsync(hw(wnd), SW_RESTORE) };
        wait_for(secs(1), || !iconic(wnd));
    }
    bring_forward(wnd);
    std::thread::sleep(ms(300)); // chờ cửa sổ hiện xong và vẽ lại
    let seen = seen_bounds(wnd);
    let c = on.at(seen.w, seen.h);
    let r = rect(c.x + seen.x, c.y + seen.y, c.w, c.h);
    // lớp vẽ nằm trên một màn hình
    monitors_now().iter().map(|m| r.cut(m.at)).find(|part| part.w * part.h * 2 >= r.w * r.h).unwrap_or_default()
}

fn run(p: &Arc<Panel>, over: Scene, at: Rect, from: Rect) -> Res<()> {
    open_gdiplus()?;
    let list = monitors_now();
    let mut touching = list.iter().filter(|m| m.at.meets(at));
    let screen = touching.clone().find(|m| m.at.has(at.x, at.y)).or_else(|| touching.next_back()).map_or(at, |m| m.at);
    let shot = Surface::new(at.w, at.h, 0).ok_or_else(no_shot)?;
    let page = || Paper::new(at.w, at.h).ok_or_else(no_shot);
    let (page, settled) = (page()?, page()?);
    if available().is_err() || !with_screen(|dc| shot.stretch(rect(0, 0, at.w, at.h), dc, from)) {
        return Err(no_shot());
    }
    let skin = Skin::new(dpi_of(at));
    let look = || ClassLook { style: CS_DBLCLKS, ..ARROW };
    let wnd = popup("HRemoteInk", "HRemote vẽ", look(), WS_EX_TOPMOST | WS_EX_TOOLWINDOW, at, 0)?;
    WND.store(wnd, Ordering::SeqCst);
    let tools = match popup("HRemoteInkTools", "HRemote công cụ vẽ", look(), NO_STEAL, rect(0, 0, 1, 1), wnd) {
        Ok(w) => w,
        Err(e) => {
            destroy(wnd);
            return Err(e);
        }
    };
    let b = Board::new(at.w, at.h, skin.dpi as f64 / 96.0, text_bounds, *KEPT.lock());
    let bar = b.bar();
    let k = Ink {
        p: p.clone(),
        over,
        at,
        screen,
        wnd,
        tools,
        skin,
        b,
        shot,
        page,
        settled,
        ready: false,
        caret: false,
        half: 0,
        bar,
        bar_at: None,
        hot: None,
        carry: None,
        secret: false,
        hidden: false,
        shape: None,
        notice: String::new(),
        notice_until: Instant::now(),
    };
    let w = Rc::new(InkWindow { k: RefCell::new(k), shown: Cell::new(false) });
    own(wnd, w.clone());
    own(tools, Rc::new(ToolWindow(w.clone())));
    w.k.borrow_mut().render();
    show_window(wnd, SW_SHOW);
    bring_forward(wnd);
    if bar_wnd() != 0 {
        place(bar_wnd(), TOP, Rect::default(), STAY); // thanh điều khiển vẫn bấm được khi vẽ kín màn hình
    }
    w.shown.set(true);
    p.s.present.drawing(Pane { wnd: wnd as u64, w: at.w, h: at.h, crop: rect(0, 0, at.w, at.h), full: false });
    w.k.borrow_mut().place_tools();
    timer(wnd, 1, 200);
    timer(wnd, TIMER_CARET, 530);
    pump(|_| false);
    let k = w.k.borrow();
    *KEPT.lock() = k.b.mem;
    k.skin.free();
    Ok(())
}

/* ---- vùng vẽ ---- */

const SHIFT: i32 = VK_SHIFT as i32;
const CONTROL: i32 = VK_CONTROL as i32;

impl Ink {
    fn refresh(&mut self) {
        self.render();
        self.place_tools();
    }

    fn render(&mut self) {
        let b = &self.b;
        let now = b.current.as_ref().filter(|_| b.drag == Drag::Draw);
        if let Some(mark) = now {
            if !self.ready {
                self.settled.pix().copy_from_slice(self.shot.view());
                self.settled.marks_of(b, &self.shot);
                self.settled.flush();
                self.ready = true;
            }
            self.page.pix().copy_from_slice(self.settled.view());
            self.page.mark(mark, Some(&self.shot), b.s);
        } else {
            self.ready = false;
            self.page.pix().copy_from_slice(self.shot.view());
            self.page.marks_of(b, &self.shot);
        }
        if b.mem.clock {
            self.page.stamp_time(b.s, Local::now());
        }
        self.page.helpers(b, self.caret);
        self.page.flush();
        redraw(self.wnd, None);
    }

    /// Những gì đổi theo chỗ chuột đứng, để chuột chạy qua chỗ trống thì không phải vẽ lại.
    fn watched(&self) -> (Option<u32>, Option<usize>, Option<u32>, bool, bool) {
        let b = &self.b;
        (b.hover, b.hover_at, b.grip, b.grip_over, b.text_over)
    }

    fn typed(&mut self, u: u16) {
        let c = match (self.half, u) {
            (0, 0xD800..=0xDFFF) => {
                self.half = u;
                return;
            }
            (h, 0xD800..=0xDFFF) => char::decode_utf16([h, u]).next().and_then(Result::ok),
            _ => char::from_u32(u as u32),
        };
        self.half = 0;
        if let Some(c) = c.filter(|_| self.b.editing.is_some()) {
            self.b.typed(c);
            self.caret = true;
            self.render();
        }
    }

    fn pointer(&self) -> windows_sys::core::PCWSTR {
        let (b, tool) = (&self.b, self.b.mem.tool);
        if b.text_over || b.grip_over || b.hover_at.is_some() {
            IDC_SIZEALL
        } else if b.poly.is_some() || !matches!(tool, Tool::Select | Tool::Text) {
            IDC_CROSS
        } else if tool == Tool::Text {
            IDC_IBEAM
        } else if b.hover.is_some() {
            IDC_SIZEALL
        } else {
            IDC_ARROW
        }
    }

    fn tick(&mut self, id: usize) {
        if id == TIMER_CARET {
            if self.b.editing.is_some() {
                self.caret = !self.caret;
                self.render();
            }
            return;
        }
        // Thôi chiếu hoặc đổi sang vùng khác thì lớp vẽ không còn đúng chỗ.
        if self.p.s.present.scene().is_none_or(|now| (now.area, now.pane) != (self.over.area, self.over.pane)) {
            return destroy(self.wnd);
        }
        let hide = picking();
        if std::mem::replace(&mut self.hidden, hide) != hide {
            self.place_tools();
            if !hide {
                unsafe { SetForegroundWindow(hw(self.wnd)) };
            }
        }
        let c = cursor();
        if self.hot.is_some() && self.b.drag == Drag::None && !self.bar_at.is_some_and(|r| r.has(c.0, c.1)) {
            self.hot = None;
            self.place_tools();
        }
        if !self.notice.is_empty() && Instant::now() > self.notice_until {
            self.notice.clear();
            self.place_tools();
        }
    }

    fn say(&mut self, t: impl Into<String>) {
        (self.notice, self.notice_until) = (t.into(), Instant::now() + NOTICE_TIME);
        self.place_tools();
    }

    /// Hình trong vùng cùng mọi nét vẽ, không có khung chọn hay điểm kéo.
    fn result(&self) -> Option<Frame> {
        let mut out = Paper::new(self.at.w, self.at.h)?;
        out.pix().copy_from_slice(self.shot.view());
        out.marks_of(&self.b, &self.shot);
        if self.b.mem.clock {
            out.stamp_time(self.b.s, Local::now());
        }
        out.flush();
        let mut pix = out.bytes().to_vec();
        pix.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        Some(Frame { w: out.w, h: out.h, pix })
    }
}

/// Lưu ảnh, đuôi tệp quyết định kiểu.
fn write_art(path: &Path, art: &Frame) -> Res<()> {
    let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
    let mut out = vec![];
    if ext == "jpg" || ext == "jpeg" {
        jpeg_encoder::Encoder::new(&mut out, 92)
            .encode(&art.pix, art.w as u16, art.h as u16, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| err(e.to_string()))?;
    } else {
        let rgb: Vec<u8> = art.pix.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        out = write_png(&rgb, art.w as u32, art.h as u32, png::ColorType::Rgb);
    }
    Ok(std::fs::write(path, out)?)
}

/// Tên theo ngày giờ trong Ảnh\Screenshots.
fn shot_path() -> Res<(PathBuf, String)> {
    let dir = known(&FOLDERID_Pictures).ok_or_else(|| err("không tìm thấy thư mục Ảnh"))?.join("Screenshots");
    std::fs::create_dir_all(&dir)?;
    Ok((dir, format!("Anh chup {}", Local::now().format("%Y-%m-%d %H%M%S"))))
}

impl InkWindow {
    /// Làm nốt một thao tác. Không giữ k ở đây, vì hộp thoại lưu tệp vẫn cho cửa sổ nhận tin.
    fn act(&self, a: Act) {
        let mut k = self.k.borrow_mut();
        match a {
            Act::Nothing => return k.refresh(),
            Act::Close => return destroy(k.wnd),
            _ => {}
        }
        k.b.commit_text();
        k.b.commit_poly();
        k.b.picked.clear();
        k.refresh();
        let Some(art) = k.result() else { return k.say("Máy không đủ bộ nhớ để tạo ảnh.") };
        let copied = k.p.s.desk.copy_image(&art);
        let (wnd, p) = (k.wnd, k.p.clone());
        if a == Act::Copy {
            return match copied {
                Ok(()) => destroy(wnd),
                Err(e) => k.say(format!("Chưa chép được ảnh: {e}")),
            };
        }
        drop(k);
        let saved = save(&p, wnd, &art, a == Act::SaveAs);
        let Ok(mut k) = self.k.try_borrow_mut() else { return };
        match saved {
            Err(e) => {
                log!("trình chiếu, lưu ảnh: {e}");
                k.say(format!("Chưa lưu được ảnh: {e}"));
            }
            Ok(None) => k.say("Chưa lưu tệp. Ảnh đã chép, bấm Ctrl+V để dán."),
            Ok(Some(path)) => k.say(format!("Đã lưu và chép ảnh: {}", path.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
}

/// Lưu ảnh vào Ảnh\Screenshots. ask là hỏi nơi lưu; lúc đó máy chiếu đứng hình để người xem
/// không thấy hộp thoại.
fn save(p: &Panel, wnd: Wnd, art: &Frame, ask: bool) -> Res<Option<PathBuf>> {
    let (dir, name) = shot_path()?;
    let mut path = dir.join(format!("{name}.png"));
    if ask {
        let pr = &p.s.present;
        let live = pr.scene().is_some_and(|s| s.hold == Hold::None);
        if live {
            pr.hold(Hold::Still);
            std::thread::sleep(ms(100));
        }
        let to = ask_save(wnd, "Lưu ảnh", &path);
        if live {
            pr.hold(Hold::None);
        }
        let Some(to) = to else { return Ok(None) };
        path = to;
    } else {
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{name} ({n}).png"));
            n += 1;
        }
    }
    write_art(&path, art)?;
    Ok(Some(path))
}

impl Window for InkWindow {
    fn handle(&self, wnd: Wnd, msg: u32, w: usize, l: isize) -> Option<isize> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return Some(0);
            }
            WM_CLOSE => {
                destroy(wnd);
                return Some(0);
            }
            WM_WINDOWPOSCHANGING => {
                // Bấm vào vùng vẽ không được làm nó nổi lên che thanh điều khiển.
                if self.shown.get() {
                    unsafe { (*(l as *mut WINDOWPOS)).flags |= SWP_NOZORDER };
                }
                return Some(0);
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_KEYDOWN | WM_CHAR | WM_SETCURSOR | WM_TIMER | WM_PAINT => {}
            _ => return None,
        }
        let Ok(mut k) = self.k.try_borrow_mut() else { return Some(0) };
        let at = (low(l), high(l));
        match msg {
            WM_PAINT => painting(wnd, |dc, _| k.page.show(dc, 0, 0)),
            WM_MOUSEMOVE => {
                let (was, busy) = (k.watched(), k.b.drag != Drag::None || k.b.poly.is_some());
                if at == k.b.mouse {
                    return Some(0);
                }
                k.b.moved(at, key_held(SHIFT));
                if busy || k.watched() != was {
                    k.render();
                }
            }
            WM_LBUTTONDOWN => {
                unsafe { SetCapture(hw(wnd)) };
                k.b.press(at, key_held(CONTROL));
                k.caret = true;
                k.refresh();
            }
            WM_LBUTTONDBLCLK => {
                k.b.double(at);
                k.refresh();
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                k.b.release(at);
                k.b.look(at);
                k.refresh();
            }
            WM_RBUTTONDOWN => {
                k.b.right(at);
                k.refresh();
            }
            WM_KEYDOWN => {
                if !picking() {
                    // phím Esc lúc đang chọn vùng là của khung chọn
                    let a = k.b.key(w as u32, key_held(CONTROL), key_held(SHIFT));
                    drop(k);
                    self.act(a);
                }
            }
            WM_CHAR => k.typed(w as u16),
            WM_SETCURSOR => {
                unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), k.pointer())) };
                return Some(1);
            }
            _ => k.tick(w),
        }
        Some(0)
    }
}

/* ---- thanh công cụ ---- */

impl Ink {
    fn tip_room(&self) -> i32 {
        self.skin.px(42)
    }

    /// Xếp lại các nút, đặt cửa sổ và vẽ lại. Cửa sổ chừa chỗ ở trên và dưới thanh cho dòng
    /// nhắc, phần không dùng bị cắt khỏi hình dạng cửa sổ.
    fn place_tools(&mut self) {
        if self.hidden {
            return place(self.tools, 0, Rect::default(), STAY | SWP_HIDEWINDOW);
        }
        self.bar = self.b.bar();
        let px = |n| self.skin.px(n);
        let mut r = self.bar_at.unwrap_or_else(|| {
            let taken = if bar_wnd() != 0 { outer(bar_wnd()) } else { Rect::default() };
            // Chừa đủ cho thanh ở lúc rộng nhất, để nó không nhảy chỗ khi đổi công cụ.
            tool_spot(self.at, self.screen, taken, px(756), px(124), px(10))
        });
        (r.w, r.h) = (self.bar.w, self.bar.h);
        self.bar_at = Some(r);
        let secret = self.over.pane.wnd == 0 && r.meets(self.at);
        if std::mem::replace(&mut self.secret, secret) != secret {
            hide_from_capture(self.tools, secret, "thanh công cụ vẽ");
        }
        let room = self.tip_room();
        place(self.tools, 0, rect(r.x, r.y - room, r.w, r.h + 2 * room), SWP_SHOWWINDOW | SWP_NOZORDER);
        redraw(self.tools, None);
    }

    fn tip(&self) -> String {
        if !self.notice.is_empty() {
            return self.notice.clone();
        }
        if let Some(c) = self.hot.and_then(|i| self.bar.spots.get(i)) {
            return self.b.tip(c.id);
        }
        if self.b.poly.is_some() {
            return "Bấm lại điểm đầu để khép kín  ·  Enter: kết thúc".into();
        }
        String::new()
    }

    fn paint_tools(&mut self, dc: HDC) {
        let (s, room, wide) = (self.b.s, self.tip_room(), self.bar.w as f64);
        let Some(mut p) = Paper::new(self.bar.w, self.bar.h + 2 * room) else { return };
        p.pix().fill(0x18181B);
        let mut note = Rect::default();
        let t = self.tip();
        if !t.is_empty() {
            let f = Face::new(12.5 * s, false);
            let (w, h) = p.measure(&t, &f);
            let (pad_x, pad_y) = (10.0 * s, 5.0 * s);
            let over = self.hot.filter(|_| self.notice.is_empty()).and_then(|i| self.bar.spots.get(i));
            let mid = over.map_or(wide / 2.0, |c| c.at.x as f64 + c.at.w as f64 / 2.0);
            let x = (mid - w / 2.0 - pad_x).min(wide - w - 2.0 * pad_x).max(0.0);
            let mut y = (room + self.bar.h) as f64 + 8.0 * s;
            // Dòng nhắc cũng không được nằm vào vùng đang chiếu.
            let at = self.bar_at.unwrap_or_default();
            let under = rect(at.x, at.bottom(), at.w, room);
            if under.meets(self.at) || !holds(self.screen, under) {
                y = room as f64 - 8.0 * s - h - 2.0 * pad_y;
            }
            let a = Area { x: x as f32, y: y as f32, w: (w + 2.0 * pad_x) as f32, h: (h + 2.0 * pad_y) as f32 };
            note = a.ceil();
            p.pill(&t, &f, x, y, (pad_x, pad_y), 6.0 * s, s);
        }
        let shape = (self.bar.w, self.bar.h, note);
        if self.shape != Some(shape) {
            self.shape = Some(shape);
            unsafe {
                let all = round_region(rect(0, room, self.bar.w, self.bar.h), (7.0 * s) as i32);
                if note.w > 0 {
                    let extra = round_region(note, (6.0 * s) as i32);
                    CombineRgn(all, all, extra, RGN_OR);
                    DeleteObject(extra);
                }
                SetWindowRgn(hw(self.tools), all, 1);
            }
        }
        p.shift(0.0, room as f64);
        p.toolbar(&self.b, &self.bar, self.hot);
        p.flush();
        p.show(dc, 0, 0);
    }
}

impl Window for ToolWindow {
    fn handle(&self, wnd: Wnd, msg: u32, _: usize, l: isize) -> Option<isize> {
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as isize),
            WM_CLOSE => return Some(0),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_PAINT => {}
            _ => return None,
        }
        if let Some(a) = self.mouse(wnd, msg, l) {
            self.0.act(a);
        }
        Some(0)
    }
}

impl ToolWindow {
    /// Trả về việc phải làm tiếp sau khi bấm một nút.
    fn mouse(&self, wnd: Wnd, msg: u32, l: isize) -> Option<Act> {
        let mut k = self.0.k.try_borrow_mut().ok()?;
        let k = &mut *k;
        let at = (low(l), high(l) - k.tip_room());
        let sliding = matches!(k.b.drag, Drag::Size | Drag::Edge);
        match msg {
            WM_PAINT => painting(wnd, |dc, _| k.paint_tools(dc)),
            WM_MOUSEMOVE => {
                if sliding {
                    k.b.slide(at.0);
                    k.refresh();
                } else if let (Some(from), Some(r)) = (k.carry, &mut k.bar_at) {
                    if at != from {
                        r.x += at.0 - from.0;
                        r.y += at.1 - from.1;
                        k.place_tools();
                    }
                } else if k.bar.at(at) != k.hot {
                    k.hot = k.bar.at(at);
                    k.place_tools();
                }
            }
            WM_LBUTTONUP => {
                if k.carry.take().is_some() || sliding {
                    k.b.drag = Drag::None;
                    unsafe { ReleaseCapture() };
                    k.refresh();
                }
            }
            _ => {
                if k.b.drag != Drag::None {
                    return None;
                }
                let Some(id) = k.bar.at(at).map(|i| k.bar.spots[i].id) else {
                    k.carry = Some(at);
                    unsafe { SetCapture(hw(wnd)) };
                    return None;
                };
                k.notice.clear();
                let a = k.b.tap(id, at.0, key_held(SHIFT));
                if k.b.drag != Drag::None {
                    unsafe { SetCapture(hw(wnd)) };
                }
                if a != Act::Close {
                    unsafe { SetForegroundWindow(hw(k.wnd)) }; // để phím tắt và chữ vào vùng vẽ
                }
                return Some(a);
            }
        }
        None
    }
}
