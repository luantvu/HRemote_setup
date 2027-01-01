//! Bộ công cụ vẽ khi trình chiếu, chuyển từ trình chụp màn hình của HKeys: cùng công cụ,
//! màu, mức cỡ, phím tắt và cách bấm. Tệp này giữ các hình đã vẽ và cách chúng đổi theo
//! chuột, bàn phím; phần tô lên màn hình nằm trong sys/win.
//!
//! Tọa độ tính theo góc trên bên trái của vùng đang vẽ.

use super::area::{span, Pt};
use crate::desktop::{rect, Rect};
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(u8)]
pub enum Tool {
    #[default]
    Select,
    Line,
    Rect,
    Ellipse,
    Pen,
    Marker,
    Polygon,
    Text,
    Step,
    Arrow,
    Check,
    Cross,
    Mosaic,
}

pub const TOOLS: [Tool; 13] = [
    Tool::Select,
    Tool::Line,
    Tool::Rect,
    Tool::Ellipse,
    Tool::Pen,
    Tool::Marker,
    Tool::Polygon,
    Tool::Text,
    Tool::Step,
    Tool::Arrow,
    Tool::Check,
    Tool::Cross,
    Tool::Mosaic,
];

pub const TOOL_KEYS: &str = "1234567890VXM"; // phím chọn từng công cụ, theo thứ tự trên

pub const COLORS: [u32; 7] = [0xEF4444, 0xFACC15, 0x22C55E, 0x3B82F6, 0xA855F7, 0x111827, 0xFFFFFF];
pub const ALPHAS: [i32; 5] = [38, 77, 128, 191, 255];
pub const PEN_LEVELS: [f64; 10] = [1.5, 2., 3., 4., 5., 6., 8., 10., 13., 16.];
pub const TEXT_LEVELS: [f64; 10] = [14., 16., 18., 20., 24., 28., 32., 40., 48., 60.];

const KEEP_UNDO: usize = 60;

/// Kiểu chữ: 0 viền quanh nét, 1 nền mờ, 2 trong khung, 3 trơn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lettering {
    pub style: usize,
    pub edge: usize,
    pub align: usize,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

/// Một hình đã vẽ. Hình có hai đầu giữ chúng ở pts[0] và pts[1].
#[derive(Clone, Debug, Default)]
pub struct Mark {
    pub id: u32, // không đổi qua các bản sao, để biết hình nào đang chọn
    pub kind: Tool,
    pub color: u32,
    pub width: f64,
    pub fill: i32, // độ đậm màu tô, 0 là không tô
    pub pts: Vec<Pt>,
    pub closed: bool, // vùng khép kín; không thì là đường gấp khúc
    pub number: i32,  // số bước
    pub arrow: usize, // 0 đầu đặc, 1 đầu mở, 2 hai đầu, 3 nét đứt, 4 khối thon
    pub text: String,
    pub px: f64,
    pub letters: Lettering,
}

impl Mark {
    fn corners(&self) -> bool {
        matches!(self.kind, Tool::Rect | Tool::Ellipse | Tool::Mosaic)
    }

    pub fn fillable(&self) -> bool {
        match self.kind {
            Tool::Rect | Tool::Ellipse | Tool::Text => true,
            Tool::Polygon => self.closed && self.pts.len() >= 3,
            _ => false,
        }
    }

    fn empty(&self) -> bool {
        if matches!(self.kind, Tool::Pen | Tool::Marker) {
            return self.pts.len() < 2;
        }
        let r = self.area();
        r.w < 3 && r.h < 3
    }

    pub fn area(&self) -> Rect {
        span(self.pts[0], self.pts[1])
    }

    fn shift(&mut self, d: Pt) {
        for p in &mut self.pts {
            *p = add(*p, d);
        }
    }

    /// Các điểm kéo được để chỉnh hình.
    pub fn nodes(&self) -> Vec<Pt> {
        if self.corners() {
            let b = self.area();
            vec![(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())]
        } else if matches!(self.kind, Tool::Line | Tool::Arrow | Tool::Polygon) {
            self.pts.clone()
        } else {
            vec![]
        }
    }

    fn set_node(&mut self, i: usize, p: Pt) {
        if !self.corners() {
            self.pts[i] = p;
            return;
        }
        // Góc đối diện đứng yên, và không cho lật qua để góc đang kéo không đổi chỗ.
        let b = self.area();
        let (mut l, mut t, mut r, mut d) = (b.x, b.y, b.right(), b.bottom());
        if i == 0 || i == 3 {
            l = p.0.min(r - 3);
        } else {
            r = p.0.max(l + 3);
        }
        if i < 2 {
            t = p.1.min(d - 3);
        } else {
            d = p.1.max(t + 3);
        }
        self.pts = vec![(l, t), (r, d)];
    }

    fn node_at(&self, p: Pt, tol: f64) -> Option<usize> {
        self.nodes().iter().rposition(|q| ((q.0 - p.0).abs() as f64) <= tol + 2.0 && ((q.1 - p.1).abs() as f64) <= tol + 2.0)
    }

    /// Kéo hình đang vẽ tới p. Shift: hình vuông, hình tròn, đường 45 độ, vệt ngang.
    fn extend(&mut self, mut p: Pt, shift: bool) {
        let a = self.pts[0];
        let d = sub(p, a);
        match self.kind {
            Tool::Pen | Tool::Marker => {
                if shift && self.kind == Tool::Marker {
                    self.pts = vec![a, (p.0, a.1)];
                } else if self.pts.last() != Some(&p) {
                    self.pts.push(p);
                }
                return;
            }
            Tool::Rect | Tool::Ellipse if shift => {
                let most = d.0.abs().max(d.1.abs());
                p = add(a, (d.0.signum() * most, d.1.signum() * most));
            }
            Tool::Line if shift => {
                let turn = ((d.1 as f64).atan2(d.0 as f64) / (PI / 4.0)).round() * PI / 4.0;
                let long = (d.0 as f64).hypot(d.1 as f64);
                p = add(a, ((turn.cos() * long).round() as i32, (turn.sin() * long).round() as i32));
            }
            _ => {}
        }
        self.pts[1] = p;
    }

    /// Bán kính của số bước và của dấu đúng, sai.
    pub fn radius(&self) -> f64 {
        if self.kind == Tool::Step { 8.0 + self.width * 2.2 } else { 5.0 + self.width * 1.5 }
    }

    /// Bề rộng nét thật; bút đánh dấu to hơn nét thường.
    pub fn thick(&self) -> f64 {
        if self.kind == Tool::Marker { self.width * 4.0 + 4.0 } else { self.width }
    }

    fn near(&self, p: Pt, d: f64) -> bool {
        self.pts.windows(2).any(|s| to_segment(p, s[0], s[1]) <= d)
            || self.closed && to_segment(p, self.pts[self.pts.len() - 1], self.pts[0]) <= d
    }

    /// p nằm trong vùng khép kín.
    pub fn covers(&self, p: Pt) -> bool {
        let mut inside = false;
        let mut c = self.pts[self.pts.len() - 1];
        for &a in &self.pts {
            if (a.1 > p.1) != (c.1 > p.1) && (p.0 as f64) < (c.0 - a.0) as f64 * (p.1 - a.1) as f64 / (c.1 - a.1) as f64 + a.0 as f64 {
                inside = !inside;
            }
            c = a;
        }
        inside
    }
}

fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

fn distance(a: Pt, b: Pt) -> f64 {
    ((a.0 - b.0) as f64).hypot((a.1 - b.1) as f64)
}

/// Khoảng cách từ p tới đoạn a-b.
fn to_segment(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let n = dx * dx + dy * dy;
    let t = if n > 0.0 { (((p.0 - a.0) as f64 * dx + (p.1 - a.1) as f64 * dy) / n).clamp(0.0, 1.0) } else { 0.0 };
    ((a.0 - p.0) as f64 + t * dx).hypot((a.1 - p.1) as f64 + t * dy)
}

impl Rect {
    pub fn grow(&self, d: i32) -> Rect {
        rect(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }
    pub fn holds(&self, o: Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }
}

/// Đoạn a-b có chạm khung r không.
fn crosses(a: Pt, b: Pt, r: Rect) -> bool {
    let (mut from, mut to) = (0f64, 1f64);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    for (p, q) in [(-dx, a.0 - r.x), (dx, r.right() - a.0), (-dy, a.1 - r.y), (dy, r.bottom() - a.1)] {
        let at = q as f64 / p as f64;
        match p.signum() {
            0 if q < 0 => return false,
            0 => {}
            -1 => from = from.max(at),
            _ => to = to.min(at),
        }
    }
    from <= to
}

fn line_meets(pts: &[Pt], closed: bool, r: Rect) -> bool {
    pts.windows(2).any(|s| crosses(s[0], s[1], r)) || closed && crosses(pts[pts.len() - 1], pts[0], r)
}

/// Lựa chọn được nhớ sang lần vẽ sau, tới khi tắt HRemote.
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub tool: Tool,
    pub size: usize,
    pub text_size: usize,
    pub color: usize,
    shared: usize,
    pub fill: Option<usize>, // None là không tô
    pub text_fill: Option<usize>,
    pub arrow: usize,
    own: [usize; 13], // màu riêng của bút đánh dấu, dấu đúng, dấu sai
    pub letters: Lettering,
    pub clock: bool,
}

impl Memory {
    pub const fn new() -> Memory {
        let mut own = [0; 13];
        own[Tool::Marker as usize] = 1;
        own[Tool::Check as usize] = 2;
        Memory {
            tool: Tool::Pen,
            size: 3,
            text_size: 5,
            color: 0,
            shared: 0,
            fill: None,
            text_fill: None,
            arrow: 0,
            own,
            letters: Lettering { style: 0, edge: 2, align: 0, bold: true, italic: false, underline: false },
            clock: false,
        }
    }
}

fn owns_color(t: Tool) -> bool {
    matches!(t, Tool::Marker | Tool::Check | Tool::Cross)
}

pub fn alpha_of(level: Option<usize>) -> i32 {
    level.map_or(0, |l| ALPHAS[l])
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Drag {
    #[default]
    None,
    Draw,
    Marks,
    Node,
    Marquee,
    Text,
    Size,
    Edge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Close,
    Copy,   // chép ảnh rồi đóng
    Save,   // lưu vào Ảnh\Screenshots
    SaveAs, // hỏi nơi lưu
}

/// Một lần vẽ trên một vùng màn hình.
pub struct Board {
    pub w: i32,
    pub h: i32,
    pub s: f64,                   // tỉ lệ phóng của màn hình
    pub bounds: fn(&Mark) -> Rect, // đo khung của chữ, cần phông của Windows
    pub mem: Memory,
    pub marks: Vec<Mark>,
    pub undo: Vec<Vec<Mark>>,
    pub picked: Vec<u32>,
    pub current: Option<Mark>, // đang kéo
    pub poly: Option<Mark>,    // vùng khép kín đang bấm từng điểm
    /// Chữ đang gõ. Chữ đã có từ trước thì bản cũ vẫn nằm trong marks, cùng id, tới khi
    /// gõ xong.
    pub editing: Option<Mark>,
    was_text: String,
    is_old: bool,
    next: u32,

    pub drag: Drag,
    pub down: Pt, // chỗ bắt đầu kéo
    pub mouse: Pt,
    last: Pt,
    node: usize,
    pushed: bool, // lần kéo này đã ghi bước hoàn tác
    pub marquee: Rect,
    pub hover: Option<u32>,      // hình dưới chuột
    pub hover_at: Option<usize>, // điểm của nó dưới chuột
    pub grip: Option<u32>,       // hình đang hiện nút dời ở góc
    pub grip_over: bool,
    pub text_over: bool, // chuột ở nút dời hoặc viền của chữ đang gõ
}

impl Board {
    pub fn new(w: i32, h: i32, s: f64, bounds: fn(&Mark) -> Rect, mem: Memory) -> Board {
        Board {
            w,
            h,
            s,
            bounds,
            mem,
            marks: vec![],
            undo: vec![],
            picked: vec![],
            current: None,
            poly: None,
            editing: None,
            was_text: String::new(),
            is_old: false,
            next: 0,
            drag: Drag::None,
            down: (0, 0),
            mouse: (0, 0),
            last: (0, 0),
            node: 0,
            pushed: false,
            marquee: Rect::default(),
            hover: None,
            hover_at: None,
            grip: None,
            grip_over: false,
            text_over: false,
        }
    }

    pub fn px(&self, v: f64) -> i32 {
        (v * self.s) as i32
    }
    fn tol(&self) -> f64 {
        7.0 * self.s
    }
    pub fn pen_px(&self) -> f64 {
        PEN_LEVELS[self.mem.size] * self.s
    }
    pub fn text_px(&self) -> f64 {
        TEXT_LEVELS[self.mem.text_size] * self.s
    }
    pub fn ink(&self) -> u32 {
        COLORS[self.mem.color]
    }
    pub fn clamp(&self, p: Pt) -> Pt {
        (p.0.min(self.w - 1).max(0), p.1.min(self.h - 1).max(0))
    }

    pub fn mark(&self, id: u32) -> Option<&Mark> {
        self.marks.iter().find(|m| m.id == id)
    }
    fn mark_mut(&mut self, id: u32) -> Option<&mut Mark> {
        self.marks.iter_mut().find(|m| m.id == id)
    }
    pub fn picked_marks(&self) -> impl Iterator<Item = &Mark> {
        self.picked.iter().filter_map(|&id| self.mark(id))
    }

    /// Khung quanh hình, tính cả bề dày nét.
    pub fn bounds_of(&self, m: &Mark) -> Rect {
        let pad = match m.kind {
            Tool::Text => return (self.bounds)(m),
            Tool::Mosaic => return m.area(),
            Tool::Step => m.radius(),
            Tool::Check | Tool::Cross => m.radius() * 1.3,
            Tool::Marker => m.thick() * 0.75,
            Tool::Arrow => m.width / 2.0 + (12.0 * self.s).max(m.width * 4.5) * 0.6,
            _ => m.width / 2.0,
        };
        let (mut l, mut t) = m.pts[0];
        let (mut r, mut b) = m.pts[0];
        for p in &m.pts {
            (l, t, r, b) = (l.min(p.0), t.min(p.1), r.max(p.0), b.max(p.1));
        }
        rect(l, t, r - l, b - t).grow(pad.ceil() as i32)
    }

    fn hit(&self, m: &Mark, p: Pt, tol: f64) -> bool {
        match m.kind {
            Tool::Text => (self.bounds)(m).has(p.0, p.1),
            Tool::Step | Tool::Check | Tool::Cross => distance(p, m.pts[0]) <= m.radius() + tol / 2.0,
            Tool::Mosaic => m.area().grow(tol as i32).has(p.0, p.1),
            Tool::Rect => m.area().grow((tol + m.width / 2.0) as i32).has(p.0, p.1),
            Tool::Ellipse => {
                let (r, pad) = (m.area(), tol + m.width / 2.0);
                let (hw, hh) = (r.w as f64 / 2.0, r.h as f64 / 2.0);
                let (x, y) = (((p.0 - r.x) as f64 - hw) / (hw + pad), ((p.1 - r.y) as f64 - hh) / (hh + pad));
                x * x + y * y <= 1.0
            }
            Tool::Arrow => m.near(p, tol + m.width * 1.5),
            Tool::Polygon => m.near(p, tol + m.width / 2.0) || m.fillable() && m.covers(p),
            _ => m.near(p, tol + m.thick() / 2.0),
        }
    }

    /// Khung quét r có chạm vào nét của hình không.
    fn touches(&self, m: &Mark, r: Rect) -> bool {
        let middle = (r.x + r.w / 2, r.y + r.h / 2);
        match m.kind {
            Tool::Line | Tool::Arrow | Tool::Pen => line_meets(&m.pts, false, r),
            Tool::Marker => line_meets(&m.pts, false, r.grow((m.thick() / 2.0) as i32)),
            Tool::Polygon => line_meets(&m.pts, m.closed, r) || m.fill > 0 && m.fillable() && m.covers(middle),
            Tool::Rect => line_meets(&m.nodes(), true, r) || m.fill > 0 && m.area().holds(r),
            Tool::Ellipse => {
                let o = m.area();
                let pts: Vec<Pt> = (0..48)
                    .map(|i| {
                        let (sin, cos) = (i as f64 * 2.0 * PI / 48.0).sin_cos();
                        (o.x + (o.w as f64 / 2.0 * (1.0 + cos)) as i32, o.y + (o.h as f64 / 2.0 * (1.0 + sin)) as i32)
                    })
                    .collect();
                line_meets(&pts, true, r) || m.fill > 0 && self.hit(m, middle, 0.0)
            }
            _ => r.meets(self.bounds_of(m)),
        }
    }

    fn mark_at(&self, p: Pt) -> Option<&Mark> {
        let typing = self.editing.as_ref().map(|m| m.id);
        self.marks.iter().rev().find(|m| Some(m.id) != typing && self.hit(m, p, self.tol()))
    }

    /// Điểm kéo được dưới chuột: hình đang chọn trước, rồi từ trên xuống.
    fn node_at(&self, p: Pt) -> Option<(u32, usize)> {
        self.only().into_iter().chain(self.marks.iter().rev()).find_map(|m| m.node_at(p, self.tol()).map(|i| (m.id, i)))
    }

    /// Hình đang chọn khi chỉ chọn một hình.
    pub fn only(&self) -> Option<&Mark> {
        match self.picked[..] {
            [id] => self.mark(id),
            _ => None,
        }
    }

    fn remember(&mut self) {
        self.undo.push(self.marks.clone());
        if self.undo.len() > KEEP_UNDO {
            self.undo.remove(0);
        }
    }

    fn remember_once(&mut self) {
        if !self.pushed {
            self.remember();
            self.pushed = true;
        }
    }

    pub fn back(&mut self) {
        if self.editing.is_some() {
            self.cancel_text();
        } else if self.poly.is_some() {
            self.drop_point();
        } else if let Some(old) = self.undo.pop() {
            self.marks = old;
            self.picked.clear();
            self.renumber();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.poly.is_some() || self.editing.is_some()
    }

    /// Đánh lại số bước theo thứ tự vẽ: xóa một số thì các số sau lùi lại.
    fn renumber(&mut self) {
        for (n, m) in (1..).zip(self.marks.iter_mut().filter(|m| m.kind == Tool::Step)) {
            m.number = n;
        }
    }

    fn erase(&mut self) {
        if self.picked.is_empty() {
            return;
        }
        self.remember();
        let gone = std::mem::take(&mut self.picked);
        self.marks.retain(|m| !gone.contains(&m.id));
        self.renumber();
    }

    fn add(&mut self, m: Mark) {
        self.remember();
        self.picked = vec![m.id];
        self.marks.push(m);
        self.renumber();
    }

    /* ---- chữ ---- */

    pub fn commit_text(&mut self) {
        let Some(m) = self.editing.take() else { return };
        let blank = m.text.trim().is_empty();
        if self.is_old {
            let id = m.id;
            if blank {
                self.marks.retain(|o| o.id != id);
            } else if let Some(o) = self.mark_mut(id) {
                *o = m;
            }
        } else if !blank {
            self.add(m);
            self.picked.clear();
        }
    }

    fn cancel_text(&mut self) {
        let Some(mut m) = self.editing.take() else { return };
        if self.is_old {
            m.text = std::mem::take(&mut self.was_text);
            if let Some(o) = self.mark_mut(m.id) {
                *o = m;
            }
        }
    }

    fn edit_text(&mut self, id: u32) {
        self.remember();
        self.editing = self.mark(id).cloned();
        self.is_old = true;
        self.was_text = self.editing.as_ref().map_or(String::new(), |m| m.text.clone());
        self.picked.clear();
    }

    /// Nhận chữ từ bàn phím, kể cả phím xóa lùi do bộ gõ tiếng Việt gửi vào.
    pub fn typed(&mut self, c: char) {
        let Some(m) = &mut self.editing else { return };
        if c == '\u{8}' {
            m.text.pop();
        } else if c == '\n' || c >= ' ' && c != '\u{7F}' {
            m.text.push(c);
        }
    }

    /// Khung bao chữ đang gõ.
    pub fn frame(&self, m: &Mark) -> Rect {
        (self.bounds)(m).grow(self.px(3.0))
    }

    /// Nút dời ở góc của khung chữ.
    pub fn move_grip(&self, m: &Mark) -> Rect {
        let (f, d) = (self.frame(m), self.px(22.0));
        rect(f.x - d * 6 / 10, f.y - d * 6 / 10, d, d)
    }

    fn over_text(&self, p: Pt) -> bool {
        self.editing.as_ref().is_some_and(|m| {
            let f = self.frame(m);
            self.move_grip(m).has(p.0, p.1) || f.grow(self.px(5.0)).has(p.0, p.1) && !f.grow(-self.px(4.0)).has(p.0, p.1)
        })
    }

    /* ---- vùng khép kín ---- */

    /// Bấm ở p là khép kín vùng m.
    pub fn closing(&self, m: &Mark, p: Pt) -> bool {
        m.pts.len() >= 3 && distance(p, m.pts[0]) <= 10.0 * self.s
    }

    fn new_mark(&mut self, kind: Tool, p: Pt) -> Mark {
        self.next += 1;
        Mark { id: self.next, kind, color: self.ink(), width: self.pen_px(), pts: vec![p], ..Mark::default() }
    }

    fn add_point(&mut self, p: Pt) {
        let p = self.clamp(p);
        let Some(mut m) = self.poly.take() else {
            self.commit_text();
            self.picked.clear();
            let m = self.new_mark(Tool::Polygon, p);
            self.poly = Some(Mark { fill: alpha_of(self.mem.fill), ..m });
            return;
        };
        let close = self.closing(&m, p);
        if close {
            m.closed = true;
        } else if distance(p, m.pts[m.pts.len() - 1]) >= 3.0 {
            m.pts.push(p);
        }
        self.poly = Some(m);
        if close {
            self.commit_poly();
        }
    }

    fn drop_point(&mut self) {
        if let Some(m) = &mut self.poly {
            m.pts.pop();
            if m.pts.is_empty() {
                self.poly = None;
            }
        }
    }

    pub fn commit_poly(&mut self) {
        if let Some(m) = self.poly.take().filter(|m| m.pts.len() >= 2) {
            self.add(m);
        }
    }

    /* ---- chuột ---- */

    /// Nút dời của một hình: đè lên góc trên bên trái, luôn trong vùng vẽ.
    pub fn grip_of(&self, m: &Mark) -> Rect {
        let (r, d) = (self.bounds_of(m), self.px(22.0));
        let put = |at: i32, most: i32| (at - d * 6 / 10).max(2).min((most - d - 2).max(2));
        rect(put(r.x, self.w), put(r.y, self.h), d, d)
    }

    /// Hình đang hiện nút dời.
    pub fn live_grip(&self) -> Option<&Mark> {
        if self.mem.tool == Tool::Select || self.editing.is_some() || self.poly.is_some() {
            return None;
        }
        self.mark(self.grip?)
    }

    fn on_grip(&self, p: Pt) -> bool {
        self.live_grip().is_some_and(|m| self.grip_of(m).has(p.0, p.1))
    }

    fn grab_mark(&mut self, id: u32, p: Pt) {
        if !self.picked.contains(&id) {
            self.picked = vec![id];
        }
        (self.drag, self.last, self.pushed) = (Drag::Marks, p, false);
    }

    pub fn press(&mut self, p: Pt, ctrl: bool) {
        (self.mouse, self.down) = (p, p);
        if self.over_text(p) {
            (self.drag, self.last) = (Drag::Text, p);
            return;
        }
        if let (true, Some(id)) = (self.on_grip(p), self.grip) {
            self.picked.clear();
            return self.grab_mark(id, p);
        }
        if !ctrl && self.poly.is_none() && self.editing.is_none() {
            if let Some((id, i)) = self.node_at(p) {
                self.picked = vec![id];
                (self.drag, self.node, self.pushed) = (Drag::Node, i, false);
                return;
            }
        }
        let tool = self.mem.tool;
        if self.poly.is_some() && !ctrl && tool != Tool::Polygon {
            self.commit_poly();
        }
        if (ctrl || tool == Tool::Polygon) && self.editing.is_none() {
            return self.add_point(p);
        }
        self.commit_text();
        match tool {
            Tool::Text => {
                self.picked.clear();
                let old = self.marks.iter().rev().find(|m| m.kind == Tool::Text && self.hit(m, p, 0.0)).map(|m| m.id);
                if let Some(id) = old {
                    return self.edit_text(id);
                }
                let m = self.new_mark(tool, p);
                self.editing = Some(Mark { px: self.text_px(), fill: alpha_of(self.mem.text_fill), letters: self.mem.letters, ..m });
                self.is_old = false;
            }
            Tool::Select => {
                if let Some(id) = self.mark_at(p).map(|m| m.id) {
                    return self.grab_mark(id, p);
                }
                self.picked.clear();
                if !self.marks.is_empty() {
                    (self.drag, self.marquee) = (Drag::Marquee, Rect::default());
                }
            }
            Tool::Step | Tool::Check | Tool::Cross => {
                // Bấm vào số, dấu đã có thì kéo nó đi; bấm chỗ trống thì thêm mới, kéo luôn được.
                let stamp = |m: &&Mark| matches!(m.kind, Tool::Step | Tool::Check | Tool::Cross) && self.hit(m, p, self.tol());
                if let Some(id) = self.marks.iter().rev().find(stamp).map(|m| m.id) {
                    self.picked.clear();
                    return self.grab_mark(id, p);
                }
                let m = self.new_mark(tool, p);
                let id = m.id;
                self.add(m);
                self.grab_mark(id, p);
                self.pushed = true;
            }
            _ => {
                let mut m = self.new_mark(tool, p);
                if !matches!(tool, Tool::Pen | Tool::Marker) {
                    m.pts.push(p);
                }
                if m.fillable() {
                    m.fill = alpha_of(self.mem.fill);
                }
                if tool == Tool::Arrow {
                    m.arrow = self.mem.arrow;
                }
                self.current = Some(m);
                self.picked.clear();
                self.drag = Drag::Draw;
            }
        }
    }

    pub fn moved(&mut self, p: Pt, shift: bool) {
        self.mouse = p;
        let d = sub(p, self.last);
        let at = self.clamp(p);
        match self.drag {
            Drag::Draw => {
                if let Some(m) = &mut self.current {
                    m.extend(at, shift);
                }
            }
            Drag::Marquee => self.marquee = span(self.down, p).within(self.w, self.h),
            Drag::Node => {
                self.remember_once();
                let i = self.node;
                if let Some(m) = self.picked.first().copied().and_then(|id| self.mark_mut(id)) {
                    m.set_node(i, at);
                }
            }
            Drag::Text => {
                if let Some(m) = &mut self.editing {
                    m.shift(d);
                }
                self.last = p;
            }
            Drag::Marks if d != (0, 0) => {
                self.remember_once();
                self.shift_picked(d);
                self.last = p;
            }
            Drag::None => self.look(p),
            _ => {}
        }
    }

    fn shift_picked(&mut self, d: Pt) {
        let picked = &self.picked;
        self.marks.iter_mut().filter(|m| picked.contains(&m.id)).for_each(|m| m.shift(d));
    }

    /// Xem dưới chuột có gì, để hiện điểm kéo và nút dời.
    pub fn look(&mut self, p: Pt) {
        (self.hover, self.hover_at) = (None, None);
        self.text_over = self.over_text(p);
        if self.poly.is_none() && self.editing.is_none() {
            if let Some((id, i)) = self.node_at(p) {
                (self.hover, self.hover_at) = (Some(id), Some(i));
            } else if rect(0, 0, self.w, self.h).has(p.0, p.1) {
                self.hover = self.mark_at(p).map(|m| m.id);
            }
        }
        if !self.on_grip(p) {
            let busy = self.mem.tool == Tool::Select || self.editing.is_some() || self.poly.is_some();
            // Giữ nút khi chuột còn ở gần hình, để kịp rê tới.
            let near = self.live_grip().is_some_and(|m| self.bounds_of(m).grow(self.px(12.0)).has(p.0, p.1));
            if busy {
                self.grip = None;
            } else if self.hover.is_some() {
                self.grip = self.hover;
            } else if !near {
                self.grip = None;
            }
        }
        self.grip_over = self.on_grip(p);
    }

    pub fn release(&mut self, p: Pt) {
        match std::mem::take(&mut self.drag) {
            Drag::Draw => {
                if let Some(m) = self.current.take().filter(|m| !m.empty()) {
                    self.add(m);
                }
            }
            Drag::Marquee => {
                let r = std::mem::take(&mut self.marquee);
                self.picked.clear();
                if r.w < 3 && r.h < 3 {
                    return;
                }
                // Quét sang phải chọn hình nằm lọt hẳn, quét sang trái chọn mọi hình bị chạm.
                let whole = p.0 >= self.down.0;
                let hit = |m: &&Mark| if whole { r.holds(self.bounds_of(m)) } else { self.touches(m, r) };
                self.picked = self.marks.iter().filter(hit).map(|m| m.id).collect();
            }
            _ => {}
        }
    }

    pub fn double(&mut self, p: Pt) {
        if self.poly.is_some() {
            self.commit_poly();
        } else if self.mem.tool == Tool::Select {
            if let Some(id) = self.mark_at(p).filter(|m| m.kind == Tool::Text).map(|m| m.id) {
                self.edit_text(id);
                self.drag = Drag::None;
            }
        }
    }

    pub fn right(&mut self, p: Pt) {
        if self.drag != Drag::None {
            return;
        }
        if self.editing.is_some() {
            return self.cancel_text();
        }
        if self.poly.is_some() {
            return self.drop_point();
        }
        let tol = self.tol();
        let node = self.only().filter(|m| m.kind == Tool::Polygon).and_then(|m| m.node_at(p, tol).map(|i| (m.id, i)));
        let Some((id, i)) = node else { return self.picked.clear() };
        if self.mark(id).is_some_and(|m| m.pts.len() > if m.closed { 3 } else { 2 }) {
            self.remember();
            if let Some(m) = self.mark_mut(id) {
                m.pts.remove(i);
            }
        }
    }

    /* ---- bàn phím ---- */

    pub fn key(&mut self, k: u32, ctrl: bool, shift: bool) -> Act {
        const S: u32 = b'S' as u32;
        if self.drag != Drag::None {
            return Act::Nothing; // đang kéo dở
        }
        if self.editing.is_some() {
            match k {
                KEY_ESC => self.cancel_text(),
                KEY_ENTER if shift => self.typed('\n'),
                KEY_ENTER => self.commit_text(),
                _ => {}
            }
            return Act::Nothing;
        }
        if self.poly.is_some() {
            match k {
                KEY_ESC => self.poly = None,
                KEY_ENTER => self.commit_poly(),
                KEY_BACK => self.drop_point(),
                _ => return self.plain_key(k, ctrl, shift),
            }
            return Act::Nothing;
        }
        match k {
            KEY_ESC if self.mem.tool == Tool::Select && !self.picked.is_empty() => self.picked.clear(),
            KEY_ESC => return Act::Close,
            KEY_ENTER => return Act::Copy,
            S if ctrl && shift => return Act::SaveAs,
            _ => return self.plain_key(k, ctrl, shift),
        }
        Act::Nothing
    }

    fn plain_key(&mut self, k: u32, ctrl: bool, shift: bool) -> Act {
        let c = char::from_u32(k).unwrap_or_default();
        match k {
            KEY_DELETE => self.erase(),
            _ if ctrl && c == 'C' => return Act::Copy,
            _ if ctrl && c == 'S' => return if shift { Act::SaveAs } else { Act::Save },
            _ if ctrl && c == 'Z' => self.back(),
            ARROW_LEFT..=ARROW_DOWN => self.nudge(k, shift),
            _ if !ctrl && !shift => {
                let c = if (KEY_PAD0..=KEY_PAD9).contains(&k) { (b'0' + (k - KEY_PAD0) as u8) as char } else { c };
                if let Some(i) = TOOL_KEYS.find(c) {
                    self.pick(TOOLS[i]);
                }
            }
            _ => {}
        }
        Act::Nothing
    }

    fn nudge(&mut self, k: u32, far: bool) {
        if self.picked.is_empty() {
            return;
        }
        let n = if far { 10 } else { 1 };
        self.remember();
        self.shift_picked(match k {
            ARROW_LEFT => (-n, 0),
            ARROW_RIGHT => (n, 0),
            ARROW_UP => (0, -n),
            _ => (0, n),
        });
    }

    /// Đổi công cụ. Bút đánh dấu và hai con dấu nhớ màu riêng, không lây sang công cụ khác.
    pub fn pick(&mut self, t: Tool) {
        self.commit_text();
        self.commit_poly();
        let m = &mut self.mem;
        if t != m.tool {
            if owns_color(m.tool) {
                (m.own[m.tool as usize], m.color) = (m.color, m.shared);
            }
            if owns_color(t) {
                (m.shared, m.color) = (m.color, m.own[t as usize]);
            }
            m.tool = t;
        }
        if t != Tool::Select {
            self.picked.clear();
        }
        self.grip = None;
    }
}

pub const KEY_BACK: u32 = 0x08;
pub const KEY_ENTER: u32 = 0x0D;
pub const KEY_ESC: u32 = 0x1B;
pub const ARROW_LEFT: u32 = 0x25;
pub const ARROW_UP: u32 = 0x26;
pub const ARROW_RIGHT: u32 = 0x27;
pub const ARROW_DOWN: u32 = 0x28;
pub const KEY_DELETE: u32 = 0x2E;
pub const KEY_PAD0: u32 = 0x60;
pub const KEY_PAD9: u32 = 0x69;

/* ---- thanh công cụ ---- */

// Các nút, chỗ đứng của chúng và việc chúng làm. Thanh là một cửa sổ riêng nằm ngoài vùng
// chiếu, tọa độ tính theo góc của thanh.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Tool(Tool),
    Delete,
    Undo,
    Save,
    Cancel,
    Done,
    Size,
    Color(usize),
    Fill(Option<usize>),
    Clock,
    Style(usize),
    Edge,
    Align(usize),
    Font(usize),
    Arrow(usize),
}

const TOOL_TIPS: [&str; 13] = [
    "Chọn, sửa hình (1)",
    "Đường thẳng (2)",
    "Khung (3)",
    "Hình tròn (4)",
    "Bút vẽ (5)",
    "Bút đánh dấu (6)  ·  Shift: kẻ thẳng",
    "Vùng khép kín (7)  ·  Ctrl + bấm",
    "Chữ (8)",
    "Đánh số bước ①②③ (9)",
    "Mũi tên (0)",
    "Dấu đúng ✓ (V)",
    "Dấu sai ✗ (X)",
    "Làm mờ (M)",
];
const FILL_TIPS: [&str; 5] = ["Tô 15%", "Tô 30%", "Tô 50%", "Tô 75%", "Tô kín"];
const ARROW_TIPS: [&str; 5] = ["Mũi tên đầu đặc", "Mũi tên đầu mở", "Mũi tên hai đầu", "Mũi tên nét đứt", "Mũi tên khối thon"];
const LETTER_TIPS: [&str; 4] = ["Chữ có viền quanh nét", "Nền mờ ôm theo chữ", "Khung chữ nhật quanh chữ", "Chữ trơn, không viền"];
const ALIGN_TIPS: [&str; 4] = ["Căn trái", "Căn giữa", "Căn phải", "Căn đều hai bên"];
const FONT_TIPS: [&str; 3] = ["Chữ đậm", "Chữ nghiêng", "Gạch chân"];

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub at: Rect,
    pub id: Button,
}

#[derive(Clone, Debug, Default)]
pub struct Bar {
    pub w: i32,
    pub h: i32,
    pub spots: Vec<Spot>,
    pub split: i32, // vạch ngăn trước nút Xóa
}

impl Bar {
    pub fn at(&self, p: Pt) -> Option<usize> {
        self.spots.iter().position(|c| c.at.has(p.0, p.1))
    }
    pub fn find(&self, id: Button) -> Rect {
        self.spots.iter().find(|c| c.id == id).map_or(Rect::default(), |c| c.at)
    }
}

fn nearest(levels: &[f64], v: f64) -> usize {
    let far = |i: usize| (levels[i] - v).abs();
    (0..levels.len()).fold(0, |best, i| if far(i) < far(best) { i } else { best })
}

impl Board {

    fn all_kind(&self, t: Tool) -> bool {
        !self.picked.is_empty() && self.picked_marks().all(|m| m.kind == t)
    }

    /// Chữ đang gõ hoặc đang chọn, để thanh công cụ hiện đúng kiểu của nó.
    fn cur_text(&self) -> Option<&Mark> {
        self.editing.as_ref().or_else(|| self.picked_marks().find(|m| m.kind == Tool::Text))
    }

    pub fn cur_letters(&self) -> Lettering {
        self.cur_text().map_or(self.mem.letters, |m| m.letters)
    }

    /// Thanh cỡ và mức tô đang là của chữ; mức tô của chữ nhớ riêng để không lây sang khung.
    pub fn size_is_text(&self) -> bool {
        self.editing.is_some() || self.all_kind(Tool::Text) || self.picked.is_empty() && self.mem.tool == Tool::Text
    }

    pub fn cur_size(&self) -> usize {
        if self.size_is_text() {
            self.cur_text().map_or(self.mem.text_size, |m| nearest(&TEXT_LEVELS, m.px / self.s))
        } else {
            self.only().map_or(self.mem.size, |m| nearest(&PEN_LEVELS, m.width / self.s))
        }
    }

    pub fn cur_color(&self) -> usize {
        let c = self.editing.as_ref().or(self.only()).map_or(self.ink(), |m| m.color);
        COLORS.iter().position(|&k| k == c).unwrap_or(0)
    }

    fn cur_fill(&self) -> Option<usize> {
        if let Some(m) = self.editing.as_ref().or(self.only().filter(|m| m.fillable())) {
            return ALPHAS.iter().position(|&a| a == m.fill);
        }
        if self.size_is_text() { self.mem.text_fill } else { self.mem.fill }
    }

    fn show_fill(&self) -> bool {
        matches!(self.mem.tool, Tool::Rect | Tool::Ellipse | Tool::Polygon | Tool::Text)
            || self.editing.is_some()
            || self.poly.is_some()
            || self.picked_marks().any(Mark::fillable)
    }

    fn show_arrows(&self) -> bool {
        !self.size_is_text() && (self.all_kind(Tool::Arrow) || self.picked.is_empty() && self.mem.tool == Tool::Arrow)
    }

    fn cur_arrow(&self) -> usize {
        self.picked_marks().find(|m| m.kind == Tool::Arrow).map_or(self.mem.arrow, |m| m.arrow)
    }

    /// Xếp các nút theo công cụ và hình đang chọn.
    pub fn bar(&self) -> Bar {
        let n = |v| self.px(v);
        let (big, gap, pad, sep, small) = (n(34.), n(2.), n(5.), n(9.), n(28.));
        let (slide, done, edge) = (n(200.), n(82.), n(130.));
        let right = gap + done + gap + big + pad; // khối Chép ảnh và Thoát
        let (fill, text, arrows) = (self.show_fill(), self.size_is_text(), self.show_arrows());

        let main: Vec<Button> = TOOLS.map(Button::Tool).into_iter().chain([Button::Delete, Button::Undo, Button::Save]).collect();
        let mut t = Bar { w: pad + main.len() as i32 * (big + gap) + sep + right, ..Bar::default() };
        let (mut options, mut groups) = (1 + COLORS.len() as i32, 2);
        if fill {
            (options, groups) = (options + ALPHAS.len() as i32 + 1, 3);
        }
        t.w = t.w.max(pad + slide + options * (small + gap) + sep * groups - small + right);
        if text {
            t.w = t.w.max(pad * 2 + 11 * (small + gap) + edge + sep * 3);
        }
        let row = big + pad; // chiều cao mỗi hàng
        t.h = (if text || arrows { 3 } else { 2 }) * row + pad;

        // Đặt một nút rồi trả về hoành độ của nút kế tiếp.
        let mut put = |id, x: i32, y, w, h| {
            t.spots.push(Spot { at: rect(x, y, w, h), id });
            x + w + gap
        };
        let mut x = pad;
        for id in main {
            if id == Button::Delete {
                x += sep;
                t.split = x - n(5.);
            }
            x = put(id, x, pad, big, big);
        }
        x = put(Button::Done, t.w - pad - big - gap - done, pad, done, big + row);
        put(Button::Cancel, x, pad, big, big);

        let y = pad + row + (big - small) / 2;
        x = put(Button::Size, pad, y, slide, small) + sep;
        for i in 0..COLORS.len() {
            x = put(Button::Color(i), x, y, small, small);
        }
        if fill {
            x += sep;
            for i in std::iter::once(None).chain((0..ALPHAS.len()).map(Some)) {
                x = put(Button::Fill(i), x, y, small, small);
            }
        }
        put(Button::Clock, t.w - pad - small, y, small, small);

        let (mut x, y) = (pad, y + row);
        if arrows {
            for i in 0..5 {
                x = put(Button::Arrow(i), x, y, n(46.), small);
            }
        }
        if text {
            for i in 0..4 {
                x = put(Button::Style(i), x, y, small, small);
            }
            x = put(Button::Edge, x + sep, y, edge, small) + sep;
            for i in 0..4 {
                x = put(Button::Align(i), x, y, small, small);
            }
            x += sep;
            for i in 0..3 {
                x = put(Button::Font(i), x, y, small, small);
            }
        }
        t
    }

    pub fn tip(&self, id: Button) -> String {
        match id {
            Button::Tool(t) => TOOL_TIPS[t as usize].into(),
            Button::Delete => "Xoá (Delete)".into(),
            Button::Undo => "Hoàn tác (Ctrl+Z)".into(),
            Button::Save => "Lưu vào Ảnh\\Screenshots (Ctrl+S)  ·  Shift: chọn nơi lưu".into(),
            Button::Cancel => "Thôi vẽ (Esc)".into(),
            Button::Done => "Chép ảnh rồi thôi vẽ (Enter)".into(),
            Button::Size => {
                let what = if self.size_is_text() { "Cỡ chữ" } else { "Cỡ nét" };
                format!("{what} {}/10  ·  kéo để chỉnh", self.cur_size() + 1)
            }
            Button::Color(_) => String::new(),
            Button::Fill(l) => l.map_or("Không tô", |l| FILL_TIPS[l]).into(),
            Button::Clock if self.mem.clock => "Đang ghi ngày giờ lên góc hình (bấm để tắt)".into(),
            Button::Clock => "Ghi ngày giờ lên góc hình".into(),
            Button::Style(i) => LETTER_TIPS[i].into(),
            Button::Align(i) => ALIGN_TIPS[i].into(),
            Button::Font(i) => FONT_TIPS[i].into(),
            Button::Arrow(i) => ARROW_TIPS[i].into(),
            Button::Edge => {
                let l = self.cur_letters();
                match ["viền", "nền mờ", "khung"].get(l.style) {
                    Some(what) => format!("Độ dày {what} {}/5  ·  kéo để chỉnh", l.edge + 1),
                    None => "Chữ trơn không có viền".into(),
                }
            }
        }
    }

    pub fn lit(&self, id: Button) -> bool {
        let l = self.cur_letters();
        match id {
            Button::Tool(t) => t == self.mem.tool,
            Button::Clock => self.mem.clock,
            Button::Color(i) => self.cur_color() == i,
            Button::Fill(i) => self.cur_fill() == i,
            Button::Arrow(i) => self.cur_arrow() == i,
            Button::Style(i) => l.style == i,
            Button::Align(i) => l.align == i,
            Button::Font(i) => [l.bold, l.italic, l.underline][i],
            _ => false,
        }
    }

    /// Rãnh của thanh cỡ (từ trái, từ phải bỏ bớt chỗ cho hai ký hiệu): (trái, bề rộng).
    pub fn track(&self, r: Rect, id: Button) -> (f64, f64) {
        let (head, tail) = if id == Button::Edge { (40.0, 10.0) } else { (24.0, 26.0) };
        (r.x as f64 + head * self.s, r.w as f64 - (head + tail) * self.s)
    }

    fn level_at(&self, x: i32, id: Button, steps: usize) -> usize {
        let (left, wide) = self.track(self.bar().find(id), id);
        (((x as f64 - left) / wide).clamp(0.0, 1.0) * (steps - 1) as f64).round() as usize
    }

    /// Bấm chuột lên một nút, tại hoành độ x của thanh.
    pub fn tap(&mut self, id: Button, x: i32, shift: bool) -> Act {
        match id {
            Button::Delete => self.erase(),
            Button::Undo => self.back(),
            Button::Save => return if shift { Act::SaveAs } else { Act::Save },
            Button::Cancel => return Act::Close,
            Button::Done => return Act::Copy,
            Button::Clock => self.mem.clock = !self.mem.clock,
            Button::Size | Button::Edge => {
                self.drag = if id == Button::Size { Drag::Size } else { Drag::Edge };
                self.pushed = false;
                self.slide(x);
            }
            Button::Color(i) => {
                self.mem.color = i;
                self.apply(true, |_| true, |m| m.color = COLORS[i]);
            }
            Button::Fill(l) => {
                if self.size_is_text() {
                    self.mem.text_fill = l;
                } else {
                    self.mem.fill = l;
                }
                if let Some(m) = &mut self.poly {
                    m.fill = alpha_of(l);
                }
                self.apply(false, Mark::fillable, |m| m.fill = alpha_of(l));
            }
            Button::Arrow(i) => {
                self.mem.arrow = i;
                self.apply(false, |m| m.kind == Tool::Arrow, |m| m.arrow = i);
            }
            Button::Style(i) => self.restyle(|l| l.style = i),
            Button::Align(i) => self.restyle(|l| l.align = i),
            Button::Font(i) => {
                let now = self.cur_letters();
                self.restyle(|l| match i {
                    0 => l.bold = !now.bold,
                    1 => l.italic = !now.italic,
                    _ => l.underline = !now.underline,
                });
            }
            Button::Tool(t) => self.pick(if t == self.mem.tool { Tool::Select } else { t }),
        }
        Act::Nothing
    }

    /// Đổi hình đang gõ, đang vẽ dở (nếu poly) hoặc đang chọn; chỉ hình đang chọn mới cần
    /// một bước hoàn tác.
    fn apply(&mut self, poly: bool, which: impl Fn(&Mark) -> bool, change: impl Fn(&mut Mark)) {
        if let Some(m) = &mut self.editing {
            return change(m);
        }
        if let Some(m) = &mut self.poly {
            if poly {
                change(m);
            }
            return;
        }
        let kept: Vec<u32> = self.picked_marks().filter(|m| which(m)).map(|m| m.id).collect();
        if kept.is_empty() {
            return;
        }
        if self.drag == Drag::None {
            self.remember();
        } else {
            self.remember_once();
        }
        self.marks.iter_mut().filter(|m| kept.contains(&m.id)).for_each(change);
    }

    fn restyle(&mut self, change: impl Fn(&mut Lettering)) {
        change(&mut self.mem.letters);
        self.apply(false, |m| m.kind == Tool::Text, |m| change(&mut m.letters));
    }

    /// Kéo thanh cỡ hoặc thanh độ dày viền chữ tới hoành độ x.
    pub fn slide(&mut self, x: i32) {
        if self.drag == Drag::Edge {
            let n = self.level_at(x, Button::Edge, 5);
            if n != self.cur_letters().edge {
                self.restyle(|l| l.edge = n);
            }
            return;
        }
        let n = self.level_at(x, Button::Size, PEN_LEVELS.len());
        if n == self.cur_size() {
            return;
        }
        if self.size_is_text() {
            self.mem.text_size = n;
            let px = self.text_px();
            self.apply(false, |m| m.kind == Tool::Text, |m| m.px = px);
        } else {
            self.mem.size = n;
            let px = self.pen_px();
            self.apply(true, |m| m.kind != Tool::Text, |m| m.width = px);
        }
    }
}
