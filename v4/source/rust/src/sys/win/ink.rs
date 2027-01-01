//! Tô các hình của bộ công cụ vẽ và vẽ thanh công cụ. Kiểu nét, tỉ lệ và màu lấy theo
//! HKeys. Biểu tượng tự vẽ, không dùng phông biểu tượng của Windows, để máy nào cũng hiện
//! giống nhau.

use super::gdip::*;
use super::skin::{blend, Surface};
use crate::desktop::{rect, Rect};
use crate::present::draw::*;
use chrono::{DateTime, Local};
use std::f64::consts::PI;

const ACCENT: u32 = 0x0068FF;
const GREEN: u32 = 0x16A34A;
const RED: u32 = 0xDC2626;
const WHITE: u32 = 0xFFFFFF;
const DARK: u32 = 0x1F2937;
const NIGHT: u32 = 0x111827;

// Tỉ lệ so với cỡ chữ, theo năm mức dày.
const OUTLINE_K: [f64; 5] = [0.07, 0.12, 0.17, 0.24, 0.32];
const GLOW_K: [f64; 5] = [0.16, 0.26, 0.38, 0.52, 0.7];
const FRAME_K: [f64; 5] = [0.03, 0.055, 0.08, 0.11, 0.15];

fn parts(c: u32) -> (u32, u32, u32) {
    (c >> 16 & 0xFF, c >> 8 & 0xFF, c & 0xFF)
}

/// Màu sáng, cần chữ hoặc viền tối đi kèm.
fn pale(c: u32) -> bool {
    let (r, g, b) = parts(c);
    lightness(c) > 0.8 || r > 200 && g > 170 && b < 80
}

fn lightness(c: u32) -> f64 {
    let (r, g, b) = parts(c);
    (r.max(g).max(b) + r.min(g).min(b)) as f64 / 510.0
}

fn center_of(m: &Mark) -> (f64, f64) {
    (m.pts[0].0 as f64, m.pts[0].1 as f64)
}

impl Paper {
    /// Tô một hình; shot là ảnh gốc, chỉ cần cho phần làm mờ.
    pub fn mark(&mut self, m: &Mark, shot: Option<&Surface>, s: f64) {
        let p = &*self;
        let n = round_nib(argb(255, m.color), m.width);
        let fill = argb(m.fill, m.color);
        match m.kind {
            Tool::Select => {}
            Tool::Line | Tool::Pen => p.lines(n, &dots_of(&m.pts)),
            Tool::Marker => {
                let alpha = if lightness(m.color) > 0.85 { 150 } else { 105 };
                // Cả vệt là một nét, nên chỗ chồng lên nhau không đậm thêm.
                p.lines(Nib { end: SQUARE, ..nib(argb(alpha, m.color), m.thick()) }, &dots_of(&m.pts));
            }
            Tool::Rect => {
                p.fill_rect(fill, area_of(m.area()));
                p.rectangle(n, area_of(m.area()));
            }
            Tool::Ellipse => {
                p.fill_ellipse(fill, area_of(m.area()));
                p.ellipse(n, area_of(m.area()));
            }
            Tool::Polygon => {
                let pts = dots_of(&m.pts);
                if m.fillable() {
                    p.fill_polygon(fill, &pts);
                    p.polygon(n, &pts);
                } else if pts.len() > 1 {
                    p.lines(n, &pts);
                }
            }
            Tool::Arrow => p.arrow(m, s),
            Tool::Step => p.step(m, s),
            Tool::Check | Tool::Cross => p.stamp(m, s),
            Tool::Mosaic => {
                if let Some(shot) = shot {
                    self.mosaic(m, shot, s);
                }
            }
            Tool::Text => self.letters(m, &m.text, 255),
        }
    }

    fn arrow(&self, m: &Mark, s: f64) {
        let ((ax, ay), (bx, by)) = (center_of(m), (m.pts[1].0 as f64, m.pts[1].1 as f64));
        let long = (bx - ax).hypot(by - ay);
        if long < 1.0 {
            return;
        }
        let (ux, uy) = ((bx - ax) / long, (by - ay) / long);
        let c = argb(255, m.color);
        let n = round_nib(c, m.width);
        let head = (long * 0.6).min((12.0 * s).max(m.width * 4.5));
        // Điểm cách (x, y) một đoạn dọc theo mũi tên và một đoạn sang bên.
        let off = |x: f64, y: f64, along: f64, aside: f64| dot(x + ux * along - uy * aside, y + uy * along + ux * aside);
        let tip = |x, y, along, half: f64| self.fill_polygon(c, &[dot(x, y), off(x, y, along, half), off(x, y, along, -half)]);
        match m.arrow {
            1 => {
                self.lines(n, &[dot(ax, ay), dot(bx, by)]);
                let h = head * 0.85;
                self.lines(n, &[off(bx, by, -h, h * 0.62), dot(bx, by), off(bx, by, -h, -h * 0.62)]);
            }
            2 => {
                let h = head.min(long * 0.4);
                self.lines(n, &[off(ax, ay, h * 0.8, 0.0), off(bx, by, -h * 0.8, 0.0)]);
                tip(bx, by, -h, h * 0.55);
                tip(ax, ay, h, h * 0.55);
            }
            4 => {
                let h = head * 1.1;
                let (tail, neck) = ((m.width * 0.25).max(0.8), (m.width * 1.1).max(2.0));
                let half = (head * 0.55 * 1.05).max(neck * 2.2);
                let body = [
                    off(ax, ay, 0.0, tail),
                    off(bx, by, -h, neck),
                    off(bx, by, -h, half),
                    dot(bx, by),
                    off(bx, by, -h, -half),
                    off(bx, by, -h, -neck),
                    off(ax, ay, 0.0, -tail),
                ];
                self.polygon(nib(argb(150, WHITE), s.max(1.0)), &body);
                self.fill_polygon(c, &body);
            }
            k => {
                let gaps: &[f32] = if k == 3 { &[2.2, 1.8] } else { &[] };
                self.lines(Nib { gaps, ..n }, &[dot(ax, ay), off(bx, by, -head * 0.8, 0.0)]);
                tip(bx, by, -head, head * 0.55);
            }
        }
    }

    fn step(&self, m: &Mark, s: f64) {
        let ((x, y), r) = (center_of(m), m.radius());
        for i in [3.0, 2.0, 1.0] {
            self.disc(argb(22, 0), x, y + i * s * 0.8, r + i * s);
        }
        self.disc(argb(255, m.color), x, y, r);
        let (edge, ink) = if pale(m.color) { (argb(60, 0), argb(255, NIGHT)) } else { (argb(255, WHITE), argb(255, WHITE)) };
        self.ellipse(nib(edge, (r * 0.12).max(1.5)), ring(x, y, r));
        let t = m.number.to_string();
        let o = Outline::new();
        o.text(&t, x, y, r * if t.len() > 1 { 1.05 } else { 1.25 }, BOLD);
        o.center(x, y, 1.0);
        self.fill_outline(ink, &o);
    }

    fn stamp(&self, m: &Mark, s: f64) {
        let ((x, y), r) = (center_of(m), m.radius());
        let q = |dx: f64, dy: f64| dot(x + dx * r, y + dy * r);
        let lines = if m.kind == Tool::Cross {
            vec![vec![q(-0.72, -0.72), q(0.72, 0.72)], vec![q(0.72, -0.72), q(-0.72, 0.72)]]
        } else {
            vec![vec![q(-0.85, 0.05), q(-0.25, 0.7), q(0.9, -0.75)]]
        };
        let w = (r * 0.32).max(2.0);
        for n in [round_nib(argb(230, WHITE), w + (3.0 * s).max(3.0)), round_nib(argb(255, m.color), w)] {
            for l in &lines {
                self.lines(n, l);
            }
        }
    }

    /// Che một ô bằng các ô vuông lớn, màu trung bình lấy từ ảnh gốc.
    fn mosaic(&mut self, m: &Mark, shot: &Surface, s: f64) {
        let r = m.area().within(shot.w, shot.h);
        if r.w < 2 || r.h < 2 {
            return;
        }
        self.flush();
        let wide = shot.w as usize;
        let (from, to) = (shot.view(), self.pix());
        let block = ((9.0 * s) as i32).max(6);
        let (nx, ny) = ((r.w / block).max(1), (r.h / block).max(1));
        for j in 0..ny {
            let rows = r.y + r.h * j / ny..r.y + r.h * (j + 1) / ny;
            for i in 0..nx {
                let (x0, x1) = ((r.x + r.w * i / nx) as usize, (r.x + r.w * (i + 1) / nx) as usize);
                let mut sum = [0u64; 3];
                for y in rows.clone() {
                    for &c in &from[y as usize * wide..][x0..x1] {
                        let (r, g, b) = parts(c);
                        sum = [sum[0] + r as u64, sum[1] + g as u64, sum[2] + b as u64];
                    }
                }
                let n = ((x1 - x0) * rows.len()) as u64;
                let c = (sum[0] / n << 16 | sum[1] / n << 8 | sum[2] / n) as u32;
                for y in rows.clone() {
                    to[y as usize * wide..][x0..x1].fill(c);
                }
            }
        }
    }
}

/* ---- chữ ---- */

const PROMPT: &str = "Nhập chữ";

fn face(l: Lettering) -> i32 {
    (if l.bold { BOLD } else { 0 }) | if l.italic { ITALIC } else { 0 }
}

/// Bề rộng chữ kể cả dấu cách ở cuối: đo kèm một ký tự mốc rồi trừ đi.
pub fn advance(m: &Mark, t: &str) -> f64 {
    if t.is_empty() {
        return 0.0;
    }
    let end = |t: &str| {
        let o = Outline::new();
        o.text(t, 0.0, 0.0, m.px, face(m.letters));
        let b = o.bounds();
        (b.x + b.w) as f64
    };
    end(&format!("{t}|")) - end("|")
}

/// Dựng nét của các dòng chữ: (nét, khung bao các dòng, cuối dòng cuối).
fn shape(m: &Mark, t: &str) -> (Outline, Area, f64) {
    let lines: Vec<&str> = t.split('\n').collect();
    let (x0, y0) = center_of(m);
    let widths: Vec<f64> = lines.iter().map(|l| advance(m, l)).collect();
    let all = widths.iter().fold(m.px * 2.0, |a, &w| a.max(w));
    let style = face(m.letters);
    let (high, ascent) = line_of(style, m.px);
    let o = Outline::new();
    let mut end = x0;
    for (i, l) in lines.iter().enumerate() {
        let (mut x, y, mut w) = (x0, y0 + high * i as f64, widths[i]);
        let words: Vec<&str> = l.split_whitespace().collect();
        // Căn đều: giãn khoảng trống giữa các chữ. Dòng quá ngắn thì giữ sát trái.
        if m.letters.align == 3 && i + 1 < lines.len() && words.len() > 1 && w >= all * 0.7 {
            let gap = (all - words.iter().map(|t| advance(m, t)).sum::<f64>()) / (words.len() - 1) as f64;
            let mut at = x;
            for t in &words {
                o.text(t, at, y, m.px, style);
                at += advance(m, t) + gap;
            }
            w = all;
        } else {
            match m.letters.align {
                1 => x += (all - w) / 2.0,
                2 => x += all - w,
                _ => {}
            }
            o.text(l, x, y, m.px, style);
        }
        if m.letters.underline && !words.is_empty() {
            o.add(area(x, y + ascent + m.px * 0.07, w, (m.px * 0.065).max(1.0)));
        }
        end = x + w;
    }
    (o, area(x0, y0, all, high * lines.len() as f64), end)
}

fn pad(a: Area, x: f64, y: f64) -> Area {
    let (x, y) = (x as f32, y as f32);
    Area { x: a.x - x, y: a.y - y, w: a.w + 2.0 * x, h: a.h + 2.0 * y }
}

/// Khung nhãn quanh các dòng chữ.
fn plate(m: &Mark, a: Area) -> Area {
    pad(a, m.px * 0.45, m.px * 0.22)
}

pub fn text_bounds(m: &Mark) -> Rect {
    let (o, lines, _) = shape(m, if m.text.is_empty() { PROMPT } else { &m.text });
    let l = m.letters;
    if m.fill > 0 || l.style == 2 {
        return plate(m, lines).grow(m.px * 0.12).ceil();
    }
    let extra = match l.style {
        0 => m.px * 0.1 + m.px * OUTLINE_K[l.edge] / 2.0,
        1 => m.px * GLOW_K[l.edge],
        _ => m.px * 0.1,
    };
    pad(lines.join(o.bounds()), m.px * 0.2 + extra, m.px * 0.15 + extra).ceil()
}

impl Paper {
    fn letters(&mut self, m: &Mark, t: &str, alpha: i32) {
        let (o, lines, _) = shape(m, if t.is_empty() { " " } else { t });
        self.keep(|p| {
            p.sharp_offset();
            p.letters_in(m, &o, lines, alpha);
        });
    }

    fn letters_in(&self, m: &Mark, o: &Outline, lines: Area, alpha: i32) {
        let (px, light, l) = (m.px, pale(m.color), m.letters);
        if m.fill > 0 || l.style == 2 {
            let r = plate(m, lines);
            let (mut radius, mut ink) = (px * 0.14, m.color);
            if m.fill > 0 {
                (radius, ink) = (px * 0.32, if light || m.fill < 110 { NIGHT } else { WHITE });
                for i in [3.0, 2.0, 1.0] {
                    self.fill_round(argb(m.fill * 22 / 255, 0), r.down(i * px / 18.0).grow(i * px / 24.0), radius + i * px / 24.0);
                }
                self.fill_round(argb(m.fill, m.color), r, radius);
            }
            if l.style == 2 {
                // Làm sẫm màu nền, để thấy được khung nằm trên nó.
                let c = if m.fill > 180 { blend(m.color, 0, 0.35) } else { m.color };
                self.round_rect(nib(argb(255, c), (px * FRAME_K[l.edge]).max(1.5)), r, radius);
            }
            return self.fill_outline(argb(alpha, ink), o);
        }
        if l.style == 0 {
            // viền quanh nét, có bóng mềm
            let (w, down) = (px * OUTLINE_K[l.edge], (px / 22.0).max(1.0));
            self.shift(0.0, down);
            for i in [3.0, 2.0, 1.0] {
                self.stroke(nib(argb(28, 0), w + px * i * 0.07), o);
            }
            self.shift(0.0, -down);
            self.stroke(nib(argb(alpha, if light { 0x282828 } else { WHITE }), w), o);
        } else if l.style == 1 {
            // nền mờ ôm theo chữ: nhiều nét rộng dần
            let (c, a) = if light { (0, 26) } else { (WHITE, 34) };
            for k in (1..=9).rev() {
                self.stroke(nib(argb(a, c), 2.0 * px * GLOW_K[l.edge] * k as f64 / 9.0), o);
            }
            self.fill_outline(argb(90, c), o);
        }
        self.fill_outline(argb(alpha, m.color), o);
    }

    fn editing(&mut self, b: &Board, m: &Mark, caret: bool) {
        let s = b.s;
        let f = area_of(b.frame(m));
        self.round_rect(nib(argb(70, ACCENT), 5.0 * s), f, 6.0 * s);
        self.round_rect(nib(argb(255, ACCENT), (1.5 * s).max(1.5)), f, 6.0 * s);
        self.mover(b.move_grip(m), b.text_over || b.drag == Drag::Text, s);
        if m.text.is_empty() {
            if m.fill > 0 || m.letters.style == 2 {
                self.letters(m, " ", 255);
            }
            self.letters(m, PROMPT, 120);
        } else {
            self.letters(m, &m.text, 255);
        }
        if !caret {
            return;
        }
        let (_, _, mut x) = shape(m, &m.text);
        if !m.text.is_empty() {
            x += m.px * 0.08;
        }
        let (high, _) = line_of(face(m.letters), m.px);
        let y = m.pts[0].1 as f64 + high * m.text.matches('\n').count() as f64;
        self.lines(round_nib(argb(255, ACCENT), (2.0 * s).max(2.0)), &[dot(x, y + m.px * 0.08), dot(x, y + high * 0.92)]);
    }

    /* ---- cả vùng vẽ ---- */

    /// Tô mọi hình đã xong.
    pub fn marks_of(&mut self, b: &Board, shot: &Surface) {
        let typing = b.editing.as_ref().map(|m| m.id);
        for m in b.marks.iter().filter(|m| Some(m.id) != typing) {
            self.mark(m, Some(shot), b.s);
        }
    }

    /// Tô những thứ chỉ có lúc đang vẽ: khung chọn, điểm kéo, con trỏ gõ.
    pub fn helpers(&mut self, b: &Board, caret: bool) {
        let s = b.s;
        if let Some(m) = &b.poly {
            self.sketch(b, m);
        }
        // Đang cầm công cụ vẽ thì hình vừa vẽ vẫn được chọn, để đổi ngay màu, cỡ của nó,
        // nhưng không đóng khung: người xem cũng thấy những gì hiện ở đây.
        let framed: &[u32] = if b.mem.tool == Tool::Select { &b.picked } else { &[] };
        if let Some(m) = b.hover.filter(|id| b.drag == Drag::None && !framed.contains(id)).and_then(|id| b.mark(id)) {
            self.nodes(m, false, b.hover_at, s);
        }
        for m in framed.iter().filter_map(|&id| b.mark(id)) {
            let r = area_of(b.bounds_of(m).grow(b.px(4.0)));
            self.rectangle(nib(argb(140, 0), (2.0 * s).max(1.0)), r);
            self.rectangle(dashed(argb(255, WHITE), s.max(1.0)), r);
            self.nodes(m, true, b.hover_at.filter(|_| b.hover == Some(m.id)), s);
        }
        if let Some(m) = b.live_grip().filter(|_| matches!(b.drag, Drag::None | Drag::Marks)) {
            self.mover(b.grip_of(m), b.grip_over || b.drag == Drag::Marks, s);
        }
        if b.drag == Drag::Marquee && b.marquee.w > 0 {
            let left = b.mouse.0 < b.down.0;
            let c = if left { GREEN } else { ACCENT };
            self.fill_rect(argb(40, c), area_of(b.marquee));
            self.rectangle(Nib { dash: left, ..nib(argb(255, c), (1.5 * s).max(1.0)) }, area_of(b.marquee));
        }
        if let Some(m) = &b.editing {
            self.editing(b, m, caret);
        }
    }

    fn sketch(&mut self, b: &Board, m: &Mark) {
        let s = b.s;
        self.mark(m, None, s);
        let (to, r, w, c) = if b.closing(m, b.mouse) {
            (m.pts[0], 10.0 * s, 3.0 * s, GREEN)
        } else {
            (b.clamp(b.mouse), 7.0 * s, 2.0 * s, ACCENT)
        };
        self.lines(dashed(argb(200, m.color), (m.width * 0.7).max(1.5)), &dots_of(&[m.pts[m.pts.len() - 1], to]));
        for q in &m.pts {
            let (x, y) = (q.0 as f64, q.1 as f64);
            self.disc(argb(255, WHITE), x, y, 4.5 * s);
            self.ellipse(nib(argb(255, m.color), (1.5 * s).max(1.5)), ring(x, y, 4.5 * s));
        }
        // Vòng lớn ở điểm đầu: bấm vào đó là khép kín.
        let (x, y) = center_of(m);
        self.ellipse(nib(argb(255, c), w), ring(x, y, r));
    }

    fn nodes(&self, m: &Mark, strong: bool, hot: Option<usize>, s: f64) {
        for (i, q) in m.nodes().into_iter().enumerate() {
            let (r, back, edge, w) = if hot == Some(i) {
                (8.0, argb(255, ACCENT), argb(255, WHITE), 2.0)
            } else if strong {
                (5.5, argb(255, WHITE), argb(255, ACCENT), 2.0)
            } else {
                (4.5, argb(210, WHITE), argb(200, 0x464646), 1.5)
            };
            let (x, y) = (q.0 as f64, q.1 as f64);
            self.disc(back, x, y, r * s);
            self.ellipse(nib(edge, (w * s).max(1.5)), ring(x, y, r * s));
        }
    }

    /// Nút dời hình: vòng tròn có bốn mũi tên.
    fn mover(&self, r: Rect, hot: bool, s: f64) {
        let a = area_of(r);
        let ((x, y), w) = (a.middle(), a.w as f64);
        self.disc(argb(50, 0), x, y + s, w / 2.0);
        let (back, ink) = if hot { (ACCENT, WHITE) } else { (WHITE, ACCENT) };
        self.fill_ellipse(argb(255, back), a);
        self.ellipse(nib(argb(255, ACCENT), (1.5 * s).max(1.5)), a);
        let (n, k, h) = (round_nib(argb(255, ink), (1.6 * s).max(1.4)), w * 0.3, w * 0.1);
        self.lines(n, &[dot(x - k, y), dot(x + k, y)]);
        self.lines(n, &[dot(x, y - k), dot(x, y + k)]);
        for d in [-1.0, 1.0] {
            self.lines(n, &[dot(x + d * (k - h), y - h), dot(x + d * k, y), dot(x + d * (k - h), y + h)]);
            self.lines(n, &[dot(x - h, y + d * (k - h)), dot(x, y + d * k), dot(x + h, y + d * (k - h))]);
        }
    }

    /// Ghi ngày giờ ở góc dưới bên phải.
    pub fn stamp_time(&self, s: f64, now: DateTime<Local>) {
        let (pw, ph) = (self.w as f64, self.h as f64);
        let px = (pw.min(ph) / 22.0).max(11.0 * s).min(16.0 * s);
        let f = Face::bold(px);
        let t = now.format("%H:%M  %d/%m/%Y").to_string();
        let (w, h) = self.measure(&t, &f);
        let (pad_x, pad_y) = (px * 0.6, px * 0.3);
        let (x, y) = (pw - w - 2.0 * pad_x - px * 0.5, ph - h - 2.0 * pad_y - px * 0.5);
        if x < 0.0 || y < 0.0 {
            return;
        }
        let r = area(x, y, w + 2.0 * pad_x, h + 2.0 * pad_y);
        self.fill_round(argb(150, NIGHT), r, r.h as f64 / 2.0);
        self.write(&t, area(x + pad_x, y + pad_y, 0.0, 0.0), argb(255, WHITE), &f, Fit::Tight);
    }

    /* ---- thanh công cụ ---- */

    /// Vẽ thanh, góc trên bên trái của nó đã được dời về (0, 0). hot là nút dưới chuột.
    pub fn toolbar(&mut self, b: &Board, t: &Bar, hot: Option<usize>) {
        let s = b.s;
        let all = area_of(rect(0, 0, t.w, t.h));
        self.fill_rect(argb(255, WHITE), all);
        self.round_rect(nib(argb(255, 0x64748B), (1.5 * s).max(1.5)), all.grow(-0.75 * s), 7.0 * s);
        let x = t.split as f64;
        self.lines(nib(argb(255, 0xDCDCDC), s.max(1.0)), &[dot(x, 9.0 * s), dot(x, 34.0 * s)]);
        for (i, c) in t.spots.iter().enumerate() {
            self.tool_button(b, c, hot == Some(i));
        }
    }

    fn tool_button(&mut self, b: &Board, c: &Spot, over: bool) {
        let (s, r, on) = (b.s, area_of(c.at), b.lit(c.id));
        match c.id {
            Button::Size => return self.size_slider(b, c.at, over || b.drag == Drag::Size),
            Button::Edge => return self.edge_slider(b, c.at, over || b.drag == Drag::Edge),
            Button::Color(i) => {
                let o = r.grow(-5.0 * s);
                self.fill_ellipse(argb(255, COLORS[i]), o);
                self.ellipse(nib(argb(255, 0xA0A0A0), s.max(1.0)), o);
                if on {
                    self.ellipse(nib(argb(255, ACCENT), 2.0 * s), o.grow(3.0 * s));
                }
                return;
            }
            Button::Fill(level) => return self.swatch(b, c.at, level, on),
            Button::Done => {
                let d = r.grow(-2.0 * s);
                let (x, y, w, h) = (d.x as f64, d.y as f64, d.w as f64, d.h as f64);
                self.fill_round(argb(255, if over { 0x15803D } else { GREEN }), d, 8.0 * s);
                self.icon(c.id, area(x + w / 2.0 - 11.0 * s, y + 10.0 * s, 22.0 * s, 22.0 * s), argb(255, WHITE), s);
                self.label("Chép ảnh", area(x, y + 36.0 * s, w, h - 38.0 * s), argb(255, WHITE), 14.0 * s, true);
                return;
            }
            _ => {}
        }
        let off = c.id == Button::Delete && b.picked.is_empty() || c.id == Button::Undo && !b.can_undo();
        let ink = match c.id {
            _ if off => 0xC8C8C8,
            Button::Cancel | Button::Delete => RED,
            _ if on => ACCENT,
            _ => DARK,
        };
        if on {
            self.fill_round(argb(255, 0xDBEAFE), r, 5.0 * s);
        } else if over && !off {
            self.fill_round(argb(255, 0xF3F4F6), r, 5.0 * s);
        }
        match c.id {
            Button::Arrow(arrow) => {
                let (y, d) = (c.at.y + c.at.h / 2, (7.0 * s) as i32);
                let pts = vec![(c.at.x + d, y), (c.at.right() - d, y)];
                self.arrow(&Mark { kind: Tool::Arrow, color: ink, width: 2.0 * s, arrow, pts, ..Mark::default() }, 0.75 * s);
            }
            Button::Style(i) => self.style_icon(r.grow(-7.0 * s), i, argb(255, ink), s),
            Button::Align(i) => self.align_icon(r.grow(-7.5 * s), i, round_nib(argb(255, ink), 1.8 * s)),
            Button::Font(i) => self.font_icon(r, i, argb(255, ink), s),
            Button::Clock => self.icon(c.id, r.grow(-6.0 * s), argb(255, ink), s),
            _ => self.icon(c.id, r.grow(-9.0 * s), argb(255, ink), s),
        }
        if let Button::Tool(t) = c.id {
            // phím tắt: chấm đỏ ở góc nút
            let d = ring((r.x + r.w) as f64 - 2.5 * s, r.y as f64 + 2.5 * s, 6.0 * s);
            self.fill_ellipse(argb(255, COLORS[0]), d);
            self.ellipse(nib(argb(255, WHITE), s.max(1.0)), d);
            let i = t as usize;
            self.label(&TOOL_KEYS[i..i + 1], d.down(0.5 * s).grow(2.0 * s), argb(255, WHITE), 9.0 * s, true);
        }
    }

    /// Vẽ biểu tượng của nút trong ô a.
    fn icon(&mut self, id: Button, a: Area, ink: u32, s: f64) {
        let (x, y, w, h) = (a.x as f64, a.y as f64, a.w as f64, a.h as f64);
        let n = round_nib(ink, 1.8 * s);
        let q = |fx: f64, fy: f64| dot(x + fx * w, y + fy * h);
        let part = |fx: f64, fy: f64, fw: f64, fh: f64| area(x + fx * w, y + fy * h, fw * w, fh * h);
        let p = &*self;
        let line = |pts: &[(f64, f64)]| p.lines(n, &pts.iter().map(|t| q(t.0, t.1)).collect::<Vec<_>>());
        let shape = |pts: &[(f64, f64)]| p.polygon(n, &pts.iter().map(|t| q(t.0, t.1)).collect::<Vec<_>>());
        let knob = |fx: f64, fy: f64, d: f64| p.disc(ink, x + fx * w, y + fy * h, d * s / 2.0);
        match id {
            Button::Tool(Tool::Select) => shape(&[(0.15, 0.), (0.15, 0.82), (0.375, 0.6), (0.54, 1.), (0.66, 0.92), (0.5, 0.53), (0.79, 0.53)]),
            Button::Tool(Tool::Line) => {
                line(&[(0.06, 0.94), (0.94, 0.06)]);
                knob(0.06, 0.94, 4.0);
                knob(0.94, 0.06, 4.0);
            }
            Button::Tool(Tool::Rect) => p.rectangle(n, part(0., 0.12, 1., 0.76)),
            Button::Tool(Tool::Ellipse) => p.ellipse(n, a),
            Button::Tool(Tool::Pen) => {
                shape(&[(0., 1.), (0.07, 0.72), (0.74, 0.05), (0.95, 0.26), (0.28, 0.93)]);
                line(&[(0.6, 0.19), (0.81, 0.4)]);
            }
            Button::Tool(Tool::Marker) => {
                p.fill_rect(argb(170, COLORS[1]), part(-0.06, 0.74, 1.12, 0.3));
                self.keep(|p| {
                    p.shift(x + w * 0.58, y + h * 0.36);
                    p.turn(40.0);
                    let (bw, bh) = (w * 0.36, h * 0.62);
                    p.rectangle(n, area(-bw / 2.0, -bh / 2.0, bw, bh * 0.78));
                    p.polygon(n, &[dot(-bw / 2.0, bh * 0.28), dot(bw / 2.0, bh * 0.28), dot(bw * 0.2, bh * 0.56), dot(-bw * 0.2, bh * 0.56)]);
                });
            }
            Button::Tool(Tool::Polygon) => {
                let pts = [(0.05, 0.4), (0.5, 0.02), (0.95, 0.35), (0.78, 0.98), (0.18, 0.88)];
                shape(&pts);
                pts.iter().for_each(|k| knob(k.0, k.1, 3.2));
            }
            Button::Tool(Tool::Text) => {
                let n = Nib { width: 2.2 * s, ..n };
                p.lines(n, &[q(0.08, 0.28), q(0.08, 0.08), q(0.92, 0.08), q(0.92, 0.28)]);
                p.lines(n, &[q(0.5, 0.08), q(0.5, 0.96)]);
                p.lines(n, &[q(0.33, 0.96), q(0.67, 0.96)]);
            }
            Button::Tool(Tool::Step) => {
                let o = a.grow(s);
                p.fill_ellipse(ink, o);
                p.label("1", o, argb(255, WHITE), 12.0 * s, true);
            }
            Button::Tool(Tool::Arrow) => {
                line(&[(0., 1.), (1., 0.)]);
                line(&[(0.45, 0.), (1., 0.), (1., 0.55)]);
            }
            Button::Tool(Tool::Check) => {
                p.ellipse(n, a.grow(1.5 * s));
                p.lines(round_nib(argb(255, GREEN), 2.4 * s), &[q(0.24, 0.5), q(0.43, 0.7), q(0.79, 0.29)]);
            }
            Button::Tool(Tool::Cross) => {
                p.ellipse(n, a.grow(1.5 * s));
                let n = round_nib(argb(255, RED), 2.4 * s);
                p.lines(n, &[q(0.29, 0.29), q(0.71, 0.71)]);
                p.lines(n, &[q(0.71, 0.29), q(0.29, 0.71)]);
            }
            Button::Tool(Tool::Mosaic) => {
                for i in 0..9 {
                    let c = argb(if i % 2 == 0 { 255 } else { 90 }, ink & 0xFFFFFF);
                    p.fill_rect(c, part((i % 3) as f64 / 3.0, (i / 3) as f64 / 3.0, 1.0 / 3.0, 1.0 / 3.0));
                }
            }
            Button::Delete => {
                line(&[(0.05, 0.2), (0.95, 0.2)]);
                line(&[(0.35, 0.2), (0.35, 0.02), (0.65, 0.02), (0.65, 0.2)]);
                line(&[(0.17, 0.2), (0.24, 1.), (0.76, 1.), (0.83, 0.2)]);
                line(&[(0.41, 0.42), (0.41, 0.78)]);
                line(&[(0.59, 0.42), (0.59, 0.78)]);
            }
            Button::Undo => {
                line(&[(0.32, 0.06), (0.03, 0.33), (0.32, 0.6)]);
                let mut arc = vec![(0.03, 0.33), (0.62, 0.33)];
                arc.extend((0..9).map(|i| {
                    let (sin, cos) = (-PI / 2.0 + i as f64 * PI / 8.0).sin_cos();
                    (0.64 + 0.33 * cos, 0.64 + 0.31 * sin)
                }));
                arc.push((0.4, 0.95));
                line(&arc);
            }
            Button::Save => {
                shape(&[(0.03, 0.03), (0.76, 0.03), (0.97, 0.24), (0.97, 0.97), (0.03, 0.97)]);
                line(&[(0.26, 0.03), (0.26, 0.32), (0.68, 0.32), (0.68, 0.03)]);
                line(&[(0.22, 0.97), (0.22, 0.58), (0.78, 0.58), (0.78, 0.97)]);
            }
            Button::Cancel => {
                line(&[(0.08, 0.08), (0.92, 0.92)]);
                line(&[(0.92, 0.08), (0.08, 0.92)]);
            }
            Button::Done => {
                p.round_rect(n, part(0.3, 0., 0.62, 0.72), 2.0 * s);
                line(&[(0.2, 0.26), (0.08, 0.3), (0.08, 0.92), (0.12, 1.), (0.62, 1.), (0.68, 0.84)]);
            }
            Button::Clock => {
                p.ellipse(n, a);
                line(&[(0.5, 0.22), (0.5, 0.52), (0.7, 0.64)]);
            }
            _ => {}
        }
    }

    fn swatch(&self, b: &Board, at: Rect, level: Option<usize>, on: bool) {
        let s = b.s;
        let r = area_of(at.grow(-b.px(4.0)));
        let cell = r.w / 4.0;
        for i in 0..16 {
            let tone = if (i + i / 4) % 2 == 1 { 0xD3D3D3 } else { WHITE };
            self.fill_rect(argb(255, tone), Area { x: r.x + (i % 4) as f32 * cell, y: r.y + (i / 4) as f32 * cell, w: cell, h: cell });
        }
        match level {
            None => self.lines(nib(argb(255, RED), 2.0 * s), &[Dot(r.x, r.y + r.w), Dot(r.x + r.w, r.y)]),
            Some(l) => self.fill_rect(argb(ALPHAS[l], COLORS[b.cur_color()]), r),
        }
        self.rectangle(nib(argb(255, 0xA0A0A0), s.max(1.0)), r);
        if on {
            self.rectangle(nib(argb(255, ACCENT), 2.0 * s), r.grow(3.0 * s));
        }
    }

    fn size_slider(&self, b: &Board, r: Rect, hot: bool) {
        let s = b.s;
        let (x, y, end) = (r.x as f64, r.y as f64 + r.h as f64 / 2.0, r.right() as f64);
        if b.size_is_text() {
            self.label("A", area(x, r.y as f64 + s, 20.0 * s, r.h as f64), argb(255, MARK), 11.0 * s, true);
            self.label("A", area(end - 24.0 * s, r.y as f64, 24.0 * s, r.h as f64), argb(255, MARK), 18.0 * s, true);
        } else {
            self.disc(argb(255, MARK), x + 10.0 * s, y, 2.0 * s);
            self.disc(argb(255, MARK), end - 12.0 * s, y, 6.0 * s);
        }
        let (left, wide) = b.track(r, Button::Size);
        let n = PEN_LEVELS.len() - 1;
        let at = |i: usize| left + wide * i as f64 / n as f64;
        let knob = at(b.cur_size());
        self.lines(round_nib(argb(255, RAIL), 4.0 * s), &[dot(left, y), dot(left + wide, y)]);
        self.lines(round_nib(argb(255, ACCENT), 4.0 * s), &[dot(left, y), dot(knob, y)]);
        (1..n).for_each(|i| self.disc(argb(255, WHITE), at(i), y, 1.2 * s));
        let k = if hot { 8.0 } else { 7.0 } * s;
        self.disc(argb(40, 0), knob, y + s, k);
        self.disc(argb(255, WHITE), knob, y, k);
        self.ellipse(nib(argb(255, ACCENT), 2.0 * s), ring(knob, y, k));
    }

    fn edge_slider(&self, b: &Board, r: Rect, hot: bool) {
        let (s, l) = (b.s, b.cur_letters());
        let y = r.y as f64 + r.h as f64 / 2.0;
        let plain = l.style == 3;
        let (ink, done) = if plain { (DIM, DIM) } else { (MARK, ACCENT) };
        let name = ["Viền", "Mờ", "Khung", "Viền"][l.style];
        self.write(name, area(r.x as f64, r.y as f64, 44.0 * s, r.h as f64), argb(255, ink), &Face::new(12.0 * s, false), Fit::Left);
        let (left, wide) = b.track(r, Button::Edge);
        let knob = left + wide * l.edge as f64 / 4.0;
        self.lines(round_nib(argb(255, RAIL), 3.0 * s), &[dot(left, y), dot(left + wide, y)]);
        if !plain {
            self.lines(round_nib(argb(255, done), 3.0 * s), &[dot(left, y), dot(knob, y)]);
        }
        for i in 0..5 {
            let c = if i <= l.edge && !plain { WHITE } else { 0x9CA3AF };
            self.disc(argb(255, c), left + wide * i as f64 / 4.0, y, 1.6 * s);
        }
        let k = if hot { 7.5 } else { 6.5 } * s;
        self.disc(argb(255, WHITE), knob, y, k);
        self.ellipse(nib(argb(255, done), 2.0 * s), ring(knob, y, k));
    }

    /// Chữ A có viền, có nền mờ, trong khung, hoặc trơn.
    fn style_icon(&self, a: Area, style: usize, ink: u32, s: f64) {
        let (x, y) = a.middle();
        let o = Outline::new();
        o.text("A", 0.0, 0.0, a.h as f64 * 1.25, BOLD);
        if style == 2 {
            self.rectangle(nib(ink, 1.6 * s), a.grow(1.5 * s));
        }
        o.center(x, y, if style == 2 { 0.72 } else { 1.0 });
        let mut c = ink;
        if style == 0 {
            self.stroke(nib(c, 2.2 * s), &o);
            c = argb(255, WHITE);
        } else if style == 1 {
            for k in (1..=5).rev() {
                self.stroke(nib(argb(40, 0x787878), 2.2 * s * k as f64), &o);
            }
        }
        self.fill_outline(c, &o);
    }

    fn align_icon(&self, a: Area, align: usize, n: Nib) {
        for i in 0..4 {
            let (mut x, mut w) = (a.x as f64, a.w as f64);
            if align == 3 && i == 3 || align != 3 && i % 2 == 1 {
                let gap = w * 0.4;
                w -= gap;
                match align {
                    1 => x += gap / 2.0,
                    2 => x += gap,
                    _ => {}
                }
            }
            let y = a.y as f64 + a.h as f64 * (0.1 + i as f64 * 0.27);
            self.lines(n, &[dot(x, y), dot(x + w, y)]);
        }
    }

    fn font_icon(&self, a: Area, which: usize, ink: u32, s: f64) {
        let (x, y) = a.middle();
        let o = Outline::new();
        o.text(["B", "I", "U"][which], 0.0, 0.0, 15.0 * s, [BOLD, ITALIC, PLAIN][which]);
        o.center(x, y, 1.0);
        self.fill_outline(ink, &o);
        if which == 0 {
            self.stroke(nib(ink, 0.8 * s), &o);
        } else if which == 2 {
            self.lines(nib(ink, 1.4 * s), &[dot(x - 6.0 * s, y + 8.0 * s), dot(x + 6.0 * s, y + 8.0 * s)]);
        }
    }
}

const RAIL: u32 = 0xD1D5DB;
const MARK: u32 = 0x374151;
const DIM: u32 = 0xBEBEBE;

#[cfg(test)]
mod tests {
    use super::*;

    /// Vẽ thật bằng GDI+ lên một hình trong bộ nhớ, rồi xem điểm ảnh.
    #[test]
    fn ink_paint() {
        open_gdiplus().unwrap();
        const W: usize = 1920;
        let mut shot = Surface::new(W as i32, 1080, 0xFFFFFF).unwrap();
        // sọc đen trắng, để thấy phần làm mờ
        shot.pix().iter_mut().enumerate().filter(|(i, _)| i % W / 2 % 2 == 0).for_each(|(_, p)| *p = 0);
        let mut p = Paper::new(W as i32, 1080).unwrap();
        let mut b = Board::new(W as i32, 1080, 1.0, text_bounds, Memory::new());
        let letters = b.mem.letters;
        let words = Mark { id: 1, kind: Tool::Text, color: COLORS[0], px: 60.0, text: "Tiếng Việt\nhai dòng".into(), pts: vec![(900, 200)], letters, ..Mark::default() };
        b.marks = vec![
            words.clone(),
            Mark { id: 2, kind: Tool::Rect, color: COLORS[3], width: 6.0, fill: 255, pts: vec![(100, 100), (300, 200)], ..Mark::default() },
            Mark { id: 3, kind: Tool::Mosaic, pts: vec![(400, 400), (600, 500)], ..Mark::default() },
        ];
        for style in 0..4 {
            let letters = Lettering { style, align: style, ..letters };
            b.marks.push(Mark { id: 4 + style as u32, letters, pts: vec![(900, 400 + 150 * style as i32)], ..words.clone() });
        }
        p.pix().copy_from_slice(shot.view());
        p.marks_of(&b, &shot);
        p.helpers(&b, false);
        p.flush();
        let at = |x: usize, y: usize| p.view()[y * W + x] & 0xFFFFFF;
        assert_eq!(at(200, 150), COLORS[3], "trong khung tô kín");
        assert!((0x60..=0xA0).contains(&(at(500, 450) & 0xFF)), "ô làm mờ phải ra màu xám: {:x}", at(500, 450));
        let r = text_bounds(&words);
        assert!(r.w >= 200 && r.h >= 120 && r.x <= 900 && r.y <= 200, "{r:?}");
        let red = (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| (x, y))).filter(|&(x, y)| at(x as usize, y as usize) == COLORS[0]).count();
        assert!(red >= 1000, "chữ chỉ có {red} điểm màu đỏ");
        assert!(advance(&words, "a ") > advance(&words, "a"), "dấu cách ở cuối phải có bề rộng");
    }
}
