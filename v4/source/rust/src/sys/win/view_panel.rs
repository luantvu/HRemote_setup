//! Những thứ nằm đè lên hình của máy đích: thanh đầu cửa sổ, bộ điều khiển ở góc khi toàn
//! màn hình, bảng Cài đặt và câu hỏi giữ độ phân giải.

use super::os::*;
use super::skin::*;
use super::view::*;
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::display::{ScreenMode, MODE_TRIAL};
use crate::input::{event, Event};
use crate::lock::{LOCK_FAILED, LOCK_SAVED};
use crate::online::{News, NEWS_DOWNLOAD, NEWS_FAIL, NEWS_INSTALL};
use std::rc::Rc;
use std::time::Instant;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::WM_CLOSE;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Do {
    #[default]
    None, // nằm trên một lớp nhưng không trúng nút nào
    Settings,
    Full,
    FullStart,
    Fast,
    Monitor,
    Clip,
    System,
    History,
    Send,
    Stop,
    Modes,
    Shot,
    Desktop,
    Leave,
    Back,
    Close,
    Keep,
    Undo,
    Forget,
    Unlock,
    Update,
    Later,
    Fold,
    Unfold,
    Done,
    Drag, // nền của bộ điều khiển ở góc: kéo để dời
    Mode(usize),
    Old(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Page {
    #[default]
    None,
    Main,
    Modes,
    History,
}

#[derive(Clone, Copy)]
pub struct Btn {
    id: Do,
    label: &'static str,
    sign: &'static str, // biểu tượng đứng trước chữ
    at: Rect,
    on: bool,
}

impl Btn {
    pub const fn new(id: Do, label: &'static str) -> Btn {
        Btn { id, label, sign: "", at: rect(0, 0, 0, 0), on: false }
    }
    pub const fn lit(self, on: bool) -> Btn {
        Btn { on, ..self }
    }
    const fn with(self, sign: &'static str) -> Btn {
        Btn { sign, ..self }
    }
    const fn put(self, at: Rect) -> Btn {
        Btn { at, ..self }
    }
}

type Paint = Box<dyn Fn(&Win, &mut Surface)>;

/// Một mảng vẽ đè lên hình, kèm các nút của nó theo tọa độ trong mảng.
pub struct Layer {
    pub at: Rect,
    pub draw: Paint,
    pub buttons: Vec<Btn>,
    pub card: bool, // là thẻ tiến trình chép tệp
    pub live: bool, // có số chạy, vẽ lại liên tục khi đang chép tệp
}

impl Layer {
    fn new(at: Rect, buttons: Vec<Btn>, draw: impl Fn(&Win, &mut Surface) + 'static) -> Layer {
        Layer { at, draw: Box::new(draw), buttons, card: false, live: false }
    }
}

// Góc đặt bộ điều khiển khi toàn màn hình. Mặc định là dưới bên phải, cao hơn thanh tác
// vụ, để không che nút đóng của cửa sổ đang phóng to.
const BOTTOM_RIGHT: i32 = 0;
const BOTTOM_LEFT: i32 = 1;
const TOP_LEFT: i32 = 2;
const TOP_RIGHT: i32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Head,
    Switch,
    Go,
    Pick,
    Act,
    Note,
    Leave, // nút đỏ nhạt rộng hết bảng
}

struct Row {
    kind: RowKind,
    id: Do,
    label: String,
    value: String,
    on: bool,
    hint: &'static str,
}

impl Row {
    fn new(kind: RowKind, id: Do, label: impl Into<String>) -> Row {
        Row { kind, id, label: label.into(), value: String::new(), on: false, hint: "" }
    }
    fn value(self, value: impl Into<String>) -> Row {
        Row { value: value.into(), ..self }
    }
    fn on(self, on: bool) -> Row {
        Row { on, ..self }
    }
}

const PAD: i32 = 12;

impl Win {
    pub fn layers_now(&self) -> Rc<Vec<Layer>> {
        self.shown.borrow().clone()
    }

    /// Dựng lại mọi lớp đang hiện, lớp sau nằm trên lớp trước.
    pub fn layers(&self, w: i32, h: i32) -> Vec<Layer> {
        let px = |n| self.skin.px(n);
        let mut list = vec![];
        let mut top = self.bar() + px(12); // chỗ trống kế tiếp ở giữa, phía trên
        if self.full.get() {
            if let Some(t) = self.toast_text() {
                list.push(self.toast_layer(w, t));
                top += px(48);
            }
            list.push(self.pill_layer(w, h));
        } else {
            list.push(self.bar_layer(w));
        }
        let control = list[list.len() - 1].at;
        if let Some(c) = self.job_card() {
            let l = self.job_layer(w, top, c);
            top += l.at.h + px(8);
            list.push(l);
        }
        if self.page.get() != Page::None {
            list.push(self.panel_layer(w, h, control));
        }
        let (ask, later, lock) = {
            let m = self.v.m.lock();
            let lock = (!m.lock.is_empty() && m.state == State::Ok).then(|| (m.lock.clone(), m.opening));
            (m.ask.clone(), m.later.clone(), lock)
        };
        if let Some((lock, opening)) = lock {
            list.push(self.lock_layer(w, h, &lock, opening));
        }
        let n = self.v.c.heard().0;
        let running = n.stage == NEWS_DOWNLOAD || n.stage == NEWS_INSTALL;
        if !n.stage.is_empty() && (running || n.version != later) {
            list.push(self.news_layer(w, top.max(px(BAR + 12)), n));
        }
        if let Some(ask) = ask {
            list.push(self.ask_layer(w, h, ask));
        }
        list
    }

    pub fn width(&self, t: &str, font: Font) -> i32 {
        self.meter.width(t, font)
    }

    /// Vẽ các nút chữ.
    pub fn draw_chips(&self, s: &mut Surface, list: &[Btn]) {
        let px = |n| self.skin.px(n);
        for b in list {
            let (mut back, ink) = if b.on { (TINT, ACCENT) } else { (KEY, INK) };
            if self.hot.get() == b.id {
                back = HOVER;
            }
            let mut r = b.at;
            s.fill(r, px(12), back);
            if !b.sign.is_empty() {
                s.sign(b.sign, r.x + px(14), r.y + (r.h - px(18)) / 2, px(18), ink);
                (r.x, r.w) = (r.x + px(24), r.w - px(24));
            }
            s.text(b.label, r, self.skin.normal, ink, CENTER);
        }
    }

    fn chip_width(&self, b: &Btn) -> i32 {
        self.width(b.label, self.skin.normal) + self.skin.px(if b.sign.is_empty() { 26 } else { 52 })
    }

    /// Xếp các nút sát mép phải và trả về mép trái còn trống.
    pub fn chips(&self, mut list: Vec<Btn>, mut right: i32, y: i32, h: i32) -> (Vec<Btn>, i32) {
        for b in list.iter_mut().rev() {
            let w = self.chip_width(b);
            b.at = rect(right - w, y, w, h);
            right -= w + self.skin.px(6);
        }
        (list, right)
    }

    fn dot(&self) -> u32 {
        if self.v.state() == State::Ok { ACCENT } else { SOFT }
    }

    fn toast_text(&self) -> Option<String> {
        let toast = self.v.m.lock().toast.as_ref().map(|t| t.0.clone());
        toast.or_else(|| self.job_brief().filter(|_| !self.full.get()))
    }

    fn bar_layer(&self, w: i32) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let h = px(BAR);
        let folded = self.job_percent();
        let mut list = self.job_buttons();
        list.push(Btn::new(Do::Settings, "Cài đặt").with("gear").lit(self.page.get() != Page::None));
        let (list, x) = self.chips(list, w - px(8), px(4), h - px(8));
        let route = {
            let m = self.v.m.lock();
            if m.state == State::Ok { m.route.clone() } else { String::new() }
        };
        let buttons = list.clone();
        let mut l = Layer::new(rect(0, 0, w, h), buttons, move |v, s| {
            s.round(0, 0, w, h, 0, BACK);
            if let Some(p) = folded {
                s.round(0, h - px(3), w, px(3), 0, PRESS);
                s.round(0, h - px(3), w * p / 100, px(3), 0, ACCENT);
            }
            v.draw_chips(s, &list);
            let (left, name) = (px(16), &v.v.c.name);
            let mut nw = v.width(name, k.bold).min((x - left).max(0));
            s.text(name, rect(left, 0, nw, h), k.bold, INK, LEFT);
            s.round(left + nw + px(12), h / 2 - px(4), px(8), px(8), px(4), v.dot());
            nw += px(20);
            if !route.is_empty() {
                let (rw, at) = (v.width(&route, k.small), left + nw + px(6));
                if at + rw < x {
                    s.text(&route, rect(at, 0, rw, h), k.small, SOFT, LEFT);
                    nw += px(6) + rw;
                }
            }
            let at = left + nw + px(14);
            if let Some(t) = v.toast_text().filter(|_| at < x) {
                s.text(&t, rect(at, 0, x - at, h), k.normal, INK, LEFT);
            }
        });
        l.live = true;
        l
    }

    fn toast_layer(&self, w: i32, t: String) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let tw = (self.width(&t, k.normal) + px(36)).min(w - px(24));
        Layer::new(rect((w - tw) / 2, px(12), tw, px(40)), vec![], move |_, s| {
            s.round(0, 0, tw, px(40), px(20), INK);
            s.text(&t, rect(px(12), 0, tw - px(24), px(40)), k.normal, SHEET, CENTER);
        })
    }

    pub fn card(&self, s: &mut Surface, w: i32, h: i32, radius: i32) {
        s.round(0, 0, w, h, radius, EDGE);
        s.round(1, 1, w - 2, h - 2, radius - 1, CARD);
    }

    fn pill_layer(&self, w: i32, h: i32) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let ph = px(38);
        let mut title = self.v.c.name.clone();
        let mut name = self.width(&title, k.bold).min(px(220));
        if let Some(p) = self.job_percent() {
            // Chừa sẵn chỗ cho 100% để bộ điều khiển không co giãn theo số.
            name = self.width(&format!("100%  {title}"), k.bold).min(px(220));
            title = format!("{p}%  {title}");
        }
        let mut pw = px(32) + name + px(16);
        let mut list = self.job_buttons();
        let open = self.page.get() != Page::None;
        if self.pill_open.get() || open {
            list.push(Btn::new(Do::Settings, "Cài đặt").lit(open));
            list.push(Btn::new(Do::Full, "Thu nhỏ"));
        }
        if !list.is_empty() {
            pw += list.iter().map(|b| self.chip_width(b) + px(6)).sum::<i32>() - px(8);
            list = self.chips(list, pw - px(5), px(5), ph - px(10)).0;
        }
        let (mut x, mut y, mut name_at) = (px(14), px(14), 0);
        let corner = self.v.s.settings.get().corner;
        if corner == BOTTOM_RIGHT || corner == TOP_RIGHT {
            x = w - pw - px(14);
            // Các nút mở ra ở phía trong, để tên máy vẫn nằm yên dưới con trỏ và người dùng
            // không bấm nhầm vào nút vừa hiện.
            if !list.is_empty() {
                name_at = pw - px(48) - name;
                let mut at = px(5);
                for b in &mut list {
                    b.at.x = at;
                    at += b.at.w + px(6);
                }
            }
        }
        if corner == BOTTOM_RIGHT || corner == BOTTOM_LEFT {
            y = h - ph - px(62);
        }
        if self.dragged.get() {
            let (p, g) = (self.pointer.get(), self.grab.get());
            (x, y) = ((p.0 - g.0).max(0).min(w - pw), (p.1 - g.1).max(0).min(h - ph));
        }
        let mut buttons = list.clone();
        buttons.push(Btn::new(Do::Drag, "").put(rect(0, 0, pw, ph)));
        let mut l = Layer::new(rect(x, y, pw, ph), buttons, move |v, s| {
            v.card(s, pw, ph, ph / 2);
            s.round(name_at + px(15), ph / 2 - px(5), px(10), px(10), px(5), v.dot());
            s.text(&title, rect(name_at + px(32), 0, name, ph), k.bold, INK, LEFT);
            v.draw_chips(s, &list);
        });
        l.live = true;
        l
    }

    /// Đặt bộ điều khiển vào góc gần chỗ thả nhất.
    pub fn drop_pill(&self) {
        let ((w, h), p) = (self.size(), self.pointer.get());
        let corner = match (p.0 < w / 2, p.1 < h / 2) {
            (true, true) => TOP_LEFT,
            (true, false) => BOTTOM_LEFT,
            (false, true) => TOP_RIGHT,
            (false, false) => BOTTOM_RIGHT,
        };
        let _ = self.v.s.settings.change(|o| o.corner = corner);
    }

    fn rows(&self) -> (&'static str, Vec<Row>) {
        use RowKind::*;
        let (mon, monitors, modes, failed) = {
            let m = self.v.m.lock();
            (m.mon, m.monitors, m.modes.clone(), m.modes_err.clone())
        };
        match self.page.get() {
            Page::Modes => {
                let list = match modes {
                    _ if !failed.is_empty() => vec![Row::new(Note, Do::None, failed)],
                    None => vec![Row::new(Note, Do::None, format!("Đang hỏi {}", self.v.c.name))],
                    Some(all) => {
                        let row = |(i, m): (usize, &ScreenMode)| {
                            Row::new(Pick, Do::Mode(i), m.to_string()).on(m.same(&all.now)).value(if m.best { "Khuyên dùng" } else { "" })
                        };
                        all.list.iter().enumerate().map(row).collect()
                    }
                };
                return ("Độ phân giải máy kia", list);
            }
            Page::History => {
                let one = |(i, s): (usize, &String)| Row::new(Act, Do::Old(i), s.split_whitespace().collect::<Vec<_>>().join(" "));
                let mut list: Vec<Row> = HISTORY.lock().iter().enumerate().map(one).collect();
                list.push(if list.is_empty() {
                    Row::new(Note, Do::None, "Chưa có đoạn chữ nào")
                } else {
                    Row::new(Leave, Do::Forget, "Xóa danh sách")
                });
                return ("Đã chép gần đây", list);
            }
            _ => {}
        }
        let o = self.v.s.settings.get();
        // không lấy cỡ hình nhận được, vì chế độ hình nhanh gửi hình thu nhỏ
        let mut list = vec![Row::new(Go, Do::Modes, "Độ phân giải").value(modes.map_or(String::new(), |m| m.now.to_string()))];
        if monitors > 1 {
            list.push(Row::new(Go, Do::Monitor, "Màn hình đang xem").value(format!("{} trên {monitors}", mon + 1)));
        }
        list.extend([
            Row::new(Go, Do::Update, "Cập nhật HRemote máy kia").value(self.v.c.heard().1),
            Row::new(Head, Do::None, "Cửa sổ này"),
            Row::new(Switch, Do::FullStart, "Luôn mở toàn màn hình").on(o.full_start),
            Row::new(Switch, Do::Fast, "Hình nhanh hơn, bớt nét").on(o.fast),
            Row { hint: "Ctrl + Alt + Home để về máy này", ..Row::new(Switch, Do::System, "Phím tắt sang máy đích").on(!o.keep_system) },
            Row::new(Switch, Do::Clip, "Chép chữ, ảnh, tệp giữa hai máy").on(!o.no_clip),
            Row::new(Leave, Do::Leave, "Ngắt kết nối"),
        ]);
        ("", list)
    }

    /// Bốn việc hay dùng, nằm trên cùng bảng Cài đặt.
    fn tiles(&self) -> [Btn; 4] {
        let (label, sign) = if self.full.get() { ("Thu nhỏ", "shrink") } else { ("Toàn màn", "full") };
        [
            Btn::new(Do::Full, label).with(sign),
            Btn::new(Do::Shot, "Chụp hình").with("camera"),
            Btn::new(Do::Desktop, "Màn hình\nnền").with("monitor"),
            Btn::new(Do::History, "Đã chép").with("copy"),
        ]
    }

    fn panel_layer(&self, w: i32, h: i32, by: Rect) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let (title, rows) = self.rows();
        let main = self.page.get() == Page::Main;
        let (pw, row_h) = (px(340).min(w - px(16)), px(48));
        // Trang đầu không cần tên: bảng mở ngay dưới nút Cài đặt.
        let (head, tile_h) = if main { (px(PAD), px(76 + 8)) } else { (px(52), 0) };
        let height = move |r: &Row| match r.kind {
            RowKind::Head => px(38),
            RowKind::Leave => px(64),
            _ if !r.hint.is_empty() => px(52),
            _ => row_h,
        };
        let total = tile_h + rows.iter().map(height).sum::<i32>();
        // Bảng mở sát nút Cài đặt: dưới thanh đầu cửa sổ, hoặc cạnh bộ điều khiển ở góc.
        let (mut x, mut y, mut room) = (w - pw - px(8), by.h + px(6), h - by.h - px(14));
        if self.full.get() {
            x = if by.x < w / 2 { by.x.max(px(8)) } else { (by.right() - pw).max(px(8)).min(w - pw - px(8)) };
            if by.y > h / 2 {
                room = by.y - px(14);
                y = by.y - px(6) - (head + total).min(room);
            } else {
                y = by.bottom() + px(6);
                room = h - y - px(8);
            }
        }
        let ph = (head + total).min(room).max(head + row_h);
        let most = (head + total - ph).max(0);
        self.scroll_max.set(most);
        let scroll = self.scroll.get().max(0).min(most);
        self.scroll.set(scroll);
        let mut buttons = vec![];
        if !main {
            buttons.push(Btn::new(Do::Back, "").with("left").put(rect(px(6), px(6), px(40), px(40))));
            buttons.push(Btn::new(Do::Close, "").with("close").put(rect(pw - px(46), px(6), px(40), px(40))));
        }
        let heads = buttons.clone();
        let mut tiles = vec![];
        if main {
            let wide = (pw - px(2 * PAD) - 3 * px(8)) / 4;
            for (i, t) in (0..).zip(self.tiles()) {
                tiles.push(t.put(rect(px(PAD) + i * (wide + px(8)), head - scroll, wide, px(76))));
            }
            buttons.extend(&tiles);
        }
        let mut at = head + tile_h - scroll;
        for r in &rows {
            let rh = height(r);
            let (top, end) = (at.max(head), (at + rh).min(ph));
            if r.id != Do::None && end > top {
                buttons.push(Btn::new(r.id, "").put(rect(px(8), top, pw - px(16), end - top)));
            }
            at += rh;
        }
        Layer::new(rect(x, y, pw, ph), buttons, move |v, s| {
            s.round(0, 0, pw, ph, px(16), EDGE);
            s.round(1, 1, pw - 2, ph - 2, px(16) - 1, SHEET);
            for t in &tiles {
                v.paint_tile(s, t);
            }
            let mut y = head + tile_h - scroll;
            for r in &rows {
                let rh = height(r);
                if y + rh > head && y < ph {
                    v.paint_row(s, r, y, pw, rh);
                }
                y += rh;
            }
            // Phần đầu vẽ sau để che các dòng đang cuộn qua bên dưới.
            if !main {
                s.round(1, 1, pw - 2, head - 2, px(16) - 1, SHEET);
                s.round(1, px(17), pw - 2, head - px(17), 0, SHEET);
                for b in &heads {
                    if v.hot.get() == b.id {
                        s.fill(b.at, px(12), HOVER);
                    }
                    s.sign(b.sign, b.at.x + px(10), b.at.y + px(10), px(20), INK);
                }
                s.text(title, rect(px(50), 0, pw - px(100), head), k.bold, INK, LEFT);
            }
            if most > 0 {
                let track = ph - head - px(12);
                let bar = (track * (ph - head) / total).max(px(24));
                s.round(pw - px(6), head + px(6) + (track - bar) * scroll / most, px(3), bar, px(2), PRESS);
            }
        })
    }

    fn paint_tile(&self, s: &mut Surface, t: &Btn) {
        let k = self.skin;
        let (px, r) = (|n| k.px(n), t.at);
        s.fill(r, px(12), if self.hot.get() == t.id { HOVER } else { KEY });
        let lines = t.label.lines().count() as i32;
        let y = r.y + (r.h - px(20) - px(6) - lines * px(16)) / 2;
        s.sign(t.sign, r.x + (r.w - px(20)) / 2, y, px(20), ACCENT);
        for (i, line) in (0..).zip(t.label.lines()) {
            s.text(line, rect(r.x, y + px(26) + i * px(16), r.w, px(16)), k.small, INK, CENTER);
        }
    }

    fn paint_row(&self, s: &mut Surface, r: &Row, y: i32, w: i32, h: i32) {
        let k = self.skin;
        let px = |n| k.px(n);
        let (mut left, mut right) = (px(16), w - px(16));
        let hot = r.id != Do::None && self.hot.get() == r.id;
        if hot && r.kind != RowKind::Leave {
            s.round(px(8), y + px(2), w - px(16), h - px(4), px(12), KEY);
        }
        match r.kind {
            RowKind::Head => return s.text(&r.label, rect(left, y + px(10), right - left, h - px(10)), k.small, SOFT, LEFT),
            RowKind::Leave => {
                let at = rect(left, y + px(8), right - left, px(40));
                s.fill(at, px(12), bad_back(SHEET, hot));
                return s.text(&r.label, at, k.normal, BAD, CENTER);
            }
            RowKind::Note => return s.text(&r.label, rect(left, y, right - left, h), k.small, SOFT, LEFT),
            RowKind::Switch => {
                let (tw, th) = (px(40), px(24));
                s.toggle(right - tw, y + (h - th) / 2, tw, th, r.on);
                right -= tw + px(12);
            }
            RowKind::Go => {
                s.sign("right", right - px(18), y + (h - px(18)) / 2, px(18), SOFT);
                right -= px(28);
            }
            RowKind::Pick => {
                let mid = y + h / 2;
                s.round(left, mid - px(8), px(16), px(16), px(8), if r.on { ACCENT } else { OFF });
                if r.on {
                    s.round(left + px(5), mid - px(3), px(6), px(6), px(3), ON);
                } else {
                    s.round(left + px(2), mid - px(6), px(12), px(12), px(6), SHEET);
                }
                left += px(28);
            }
            RowKind::Act => {}
        }
        if !r.value.is_empty() {
            let font = if r.kind == RowKind::Go { k.normal } else { k.small };
            let vw = self.width(&r.value, font) + px(2);
            if vw < right - left - self.width(&r.label, k.normal) - px(8) {
                s.text(&r.value, rect(right - vw, y, vw, h), font, SOFT, RIGHT);
                right -= vw + px(8);
            }
        }
        if !r.hint.is_empty() {
            s.text(&r.label, rect(left, y + h / 2 - px(20), right - left, px(21)), k.normal, INK, LEFT);
            return s.text(r.hint, rect(left, y + h / 2, right - left, px(20)), k.small, SOFT, LEFT);
        }
        s.text(&r.label, rect(left, y, right - left, h), k.normal, INK, LEFT);
    }

    /// Hiện ở dưới cùng khi máy đích đang ở màn hình khóa.
    fn lock_layer(&self, w: i32, h: i32, lock: &str, opening: bool) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let unlock = |label| vec![Btn::new(Do::Unlock, label).lit(true)];
        let (text, list) = if opening {
            (format!("Đang mở khóa {}", self.v.c.name), vec![])
        } else if lock == LOCK_SAVED {
            ("Máy kia đang khóa".into(), unlock("Mở khóa"))
        } else if lock == LOCK_FAILED {
            ("Lần trước chưa mở khóa được máy kia".into(), unlock("Thử lại"))
        } else {
            ("Máy kia đang khóa. Gõ mật khẩu thẳng vào hình, hoặc lưu sẵn trong Cài đặt của HRemote trên máy đó".into(), vec![])
        };
        let lh = px(52);
        let wide = self.width(&text, k.normal) + px(36) + list.iter().map(|b| self.width(b.label, k.normal) + px(26)).sum::<i32>();
        let lw = wide.min(w - px(24));
        let (list, right) = self.chips(list, lw - px(6), px(6), lh - px(12));
        let buttons = list.clone();
        Layer::new(rect((w - lw) / 2, h - lh - px(20), lw, lh), buttons, move |v, s| {
            v.card(s, lw, lh, px(14));
            s.text(&text, rect(px(16), 0, right - px(16), lh), k.normal, INK, LEFT);
            v.draw_chips(s, &list);
        })
    }

    /// Hiện ở trên cùng khi máy kia đang cập nhật hoặc có bản mới.
    fn news_layer(&self, w: i32, top: i32, n: News) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let (text, loading) = (n.text(), n.stage == NEWS_DOWNLOAD);
        let list = if n.can_start() {
            vec![Btn::new(Do::Update, "Cập nhật ngay").lit(true), Btn::new(Do::Later, "Để sau")]
        } else if n.stage == NEWS_FAIL {
            vec![Btn::new(Do::Later, "Đóng")]
        } else {
            vec![]
        };
        let (lh, wide) = if loading {
            (px(56), px(340))
        } else {
            (px(52), self.width(&text, k.normal) + px(36) + list.iter().map(|b| self.width(b.label, k.normal) + px(32)).sum::<i32>())
        };
        let lw = wide.min(w - px(24));
        let (list, right) = self.chips(list, lw - px(6), px(6), lh - px(12));
        let buttons = list.clone();
        Layer::new(rect((w - lw) / 2, top, lw, lh), buttons, move |v, s| {
            v.card(s, lw, lh, px(14));
            if loading {
                let full = lw - px(32);
                s.round(px(16), px(38), full, px(6), px(3), PRESS);
                s.round(px(16), px(38), (full * n.percent.min(100) / 100).max(px(6)), px(6), px(3), ACCENT);
            }
            s.text(&text, rect(px(16), 0, right - px(16), if loading { px(38) } else { lh }), k.normal, INK, LEFT);
            v.draw_chips(s, &list);
        })
    }

    fn unlock(&self) {
        if std::mem::replace(&mut self.v.m.lock().opening, true) {
            return;
        }
        let v = self.v.clone();
        go("mở khóa máy kia", move || {
            let r = v.c.unlock(&v.ctx);
            v.m.lock().opening = false;
            match r {
                Err(e) => v.say_for(explain(&e), 12),
                Ok(()) => v.say(format!("Đã mở khóa {}", v.c.name)),
            }
        });
    }

    fn ask_layer(&self, w: i32, h: i32, ask: Ask) -> Layer {
        let k = self.skin;
        let px = move |n| k.px(n);
        let (aw, ah) = (px(440).min(w - px(24)), px(150));
        let list = vec![Btn::new(Do::Undo, "Quay về cỡ cũ"), Btn::new(Do::Keep, "Giữ cỡ này").lit(true)];
        let list = self.chips(list, aw - px(20), ah - px(56), px(40)).0;
        let left = ask.end.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as i32;
        let buttons = list.clone();
        Layer::new(rect((w - aw) / 2, (h - ah) / 2, aw, ah), buttons, move |v, s| {
            v.card(s, aw, ah, px(16));
            let line = |y| rect(px(20), px(y), aw - px(40), px(26));
            s.text(&format!("Giữ độ phân giải {}?", ask.mode), line(16), k.bold, INK, LEFT);
            s.text(&format!("Không bấm thì tự quay về cỡ cũ sau {left} giây."), line(44), k.normal, SOFT, LEFT);
            v.draw_chips(s, &list);
        })
    }

    /// Điểm (x, y) trúng nút nào; None khi điểm đó nằm trên hình của máy đích.
    pub fn button(&self, x: i32, y: i32) -> Option<Do> {
        let all = self.layers_now();
        let l = all.iter().rfind(|l| l.at.has(x, y))?;
        Some(l.buttons.iter().find(|b| b.at.has(x - l.at.x, y - l.at.y)).map_or(Do::None, |b| b.id))
    }

    /// Trả về true khi con trỏ nằm trên một lớp chứ không phải trên hình.
    pub fn hover(&self, x: i32, y: i32) -> bool {
        let over = self.button(x, y);
        let id = over.unwrap_or_default();
        let on_card = self.layers_now().iter().any(|l| l.card && l.at.has(x, y));
        let open = self.full.get() && matches!(id, Do::Drag | Do::Settings | Do::Full | Do::Send | Do::Stop | Do::Unfold) && !on_card;
        if self.hot.replace(id) != id || self.pill_open.replace(open) != open {
            self.pill_open.set(open);
            self.redraw(None);
        }
        over.is_some()
    }

    pub fn toggle_panel(&self) {
        if self.page.get() == Page::None {
            self.show(Page::Main);
            self.load_modes();
        } else {
            self.show(Page::None);
        }
    }

    /// Trả về false khi bấm vào hình của máy đích.
    pub fn click(&self, x: i32, y: i32, left: bool) -> bool {
        let v = &self.v;
        let Some(id) = self.button(x, y) else {
            if self.page.get() == Page::None {
                return false;
            }
            self.show(Page::None); // bấm ra ngoài chỉ đóng bảng, không bấm vào máy đích
            return true;
        };
        if !left {
            return true;
        }
        let set = |f: fn(&mut crate::account::Options)| drop(v.s.settings.change(f));
        match id {
            Do::None => {}
            Do::Old(n) => {
                self.copy_old(n);
                return true;
            }
            Do::Mode(n) => {
                self.pick_mode(n);
                return true;
            }
            Do::Drag => {
                if let Some(l) = self.layers_now().iter().rfind(|l| l.at.has(x, y)) {
                    self.grab.set((x - l.at.x, y - l.at.y));
                }
                self.dragging.set(true);
                self.pointer.set((x, y));
                unsafe { SetCapture(hw(self.wnd)) };
            }
            Do::Settings => self.toggle_panel(),
            Do::Back => self.show(Page::Main),
            Do::Close => self.show(Page::None),
            Do::Full => {
                self.show(Page::None);
                self.set_full(!self.full.get());
            }
            Do::FullStart => set(|o| o.full_start = !o.full_start),
            Do::Fast => set(|o| o.fast = !o.fast),
            Do::System => set(|o| o.keep_system = !o.keep_system),
            Do::Clip => {
                set(|o| o.no_clip = !o.no_clip);
                if v.s.settings.get().no_clip {
                    v.stop_job();
                }
                self.push_clip();
            }
            Do::Monitor => {
                {
                    let mut m = v.m.lock();
                    m.mon = (m.mon + 1) % m.monitors.max(1);
                    m.again = true;
                }
                self.load_modes();
            }
            Do::Modes => {
                self.show(Page::Modes);
                if !v.m.lock().modes_err.is_empty() {
                    self.load_modes();
                }
            }
            Do::History => self.show(Page::History),
            Do::Forget => HISTORY.lock().clear(),
            Do::Desktop => {
                self.show(Page::None);
                v.send([Event { keys: vec!["win".into(), "d".into()], ..event("press") }]);
            }
            Do::Shot => {
                self.show(Page::None);
                self.copy_screen();
            }
            Do::Leave => post(self.wnd, WM_CLOSE, 0, 0),
            Do::Send => v.start_job(),
            Do::Stop => {
                if v.stop_job().is_some() {
                    v.say("Đã dừng chép tệp");
                }
            }
            Do::Fold | Do::Unfold => self.fold(id == Do::Fold),
            Do::Done => v.m.lock().result = None,
            Do::Unlock => self.unlock(),
            Do::Update => {
                self.show(Page::None);
                let v = v.clone();
                go("cập nhật máy kia", move || match v.c.update(&v.ctx) {
                    Ok((message, _)) => v.say(message),
                    Err(e) => v.say(e.text),
                });
            }
            Do::Later => v.m.lock().later = v.c.heard().0.version,
            Do::Keep | Do::Undo => self.answer_mode(id == Do::Keep),
        }
        self.redraw(None);
        true
    }

    pub fn show(&self, p: Page) {
        self.page.set(p);
        self.scroll.set(0);
        self.redraw(None);
    }

    fn copy_old(&self, n: usize) {
        let text = HISTORY.lock().get(n).cloned();
        self.show(Page::None);
        let Some(text) = text else { return };
        if let Err(e) = self.v.d.copy_text(&text) {
            return self.v.say(e.text);
        }
        self.v.say("Đã chép lại, bấm Ctrl + V để dán");
        self.push_clip();
    }

    /// Đưa hình đang thấy vào bộ nhớ tạm của máy này.
    fn copy_screen(&self) {
        let v = &self.v;
        let shot = v.img.lock().clone();
        if v.state() != State::Ok || shot.w == 0 {
            return v.say("Chưa có hình để chụp");
        }
        let done = {
            let mut m = v.clip.lock();
            let r = v.d.copy_image(&shot);
            m.known = v.d.clip_seq();
            r
        };
        match done {
            Err(e) => v.say(e.text),
            Ok(()) => v.say(format!("Đã chụp màn hình {}, dán được trên máy này", v.c.name)),
        }
    }

    fn load_modes(&self) {
        let mon = {
            let mut m = self.v.m.lock();
            (m.modes, m.modes_err) = (None, String::new());
            m.mon
        };
        let v = self.v.clone();
        go("hỏi độ phân giải", move || {
            let r = v.c.modes(&v.ctx, mon);
            {
                let mut m = v.m.lock();
                if m.mon != mon {
                    return; // đã chuyển sang màn hình khác trong lúc chờ
                }
                match r {
                    Err(e) => m.modes_err = explain(&e),
                    Ok(all) => m.modes = Some(all),
                }
            }
            v.repaint();
        });
    }

    fn pick_mode(&self, n: usize) {
        let (mode, mon) = {
            let m = self.v.m.lock();
            (m.modes.as_ref().and_then(|a| a.list.get(n).filter(|x| !x.same(&a.now)).cloned()), m.mon)
        };
        let Some(mode) = mode else { return };
        self.show(Page::None);
        self.v.say(format!("Đang đổi độ phân giải thành {mode}"));
        let v = self.v.clone();
        go("đổi độ phân giải", move || {
            let start = Instant::now();
            if let Err(e) = v.c.set_mode(&v.ctx, "try", mon, mode.clone()) {
                return v.say_for(explain(&e), 8);
            }
            {
                // Trừ thời gian chờ mạng để câu hỏi không hiện lâu hơn máy kia chờ.
                let end = (start + MODE_TRIAL - secs(1)).max(Instant::now() + secs(5));
                let mut m = v.m.lock();
                (m.ask, m.toast) = (Some(Ask { mode, end }), None);
            }
            v.repaint();
        });
    }

    fn answer_mode(&self, keep: bool) {
        let (ask, mon) = {
            let mut m = self.v.m.lock();
            (m.ask.take(), m.mon)
        };
        let Some(ask) = ask else { return };
        let v = self.v.clone();
        go("trả lời độ phân giải", move || {
            let done = match v.c.set_mode(&v.ctx, if keep { "keep" } else { "undo" }, mon, ask.mode.clone()) {
                Err(e) => explain(&e),
                Ok(()) if keep => format!("Đã giữ độ phân giải {}", ask.mode),
                Ok(()) => "Đã quay về độ phân giải cũ".into(),
            };
            v.say(done);
        });
    }

    /// Đếm lùi câu hỏi giữ độ phân giải.
    pub fn count_ask(&self) {
        let (gone, asking) = {
            let mut m = self.v.m.lock();
            (m.ask.take_if(|a| Instant::now() > a.end).is_some(), m.ask.is_some())
        };
        if gone {
            self.v.say("Không ai bấm giữ nên máy kia quay về độ phân giải cũ");
        } else if asking {
            self.redraw(None);
        }
    }
}
