//! Vẽ bằng GDI+ có sẵn trong Windows, cùng thư viện với HKeys nên nét vẽ ra giống nhau.
//! Nạp gdiplus.dll khi cần, nên thiếu nó thì chỉ phần vẽ không dùng được.

use super::os::*;
use super::skin::Surface;
use crate::base::*;
use crate::desktop::{rect, Rect};
use crate::present::area::Pt;
use std::ops::{Deref, DerefMut};
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::*;

type H = usize; // đối tượng của GDI+

macro_rules! api {
    ($($name:ident($($t:ty),*);)*) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "system" fn($($t),*) -> i32),* }

        fn load() -> Option<Api> {
            unsafe {
                let name = wide("gdiplus.dll");
                let mut dll = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                if dll.is_null() {
                    dll = LoadLibraryW(name.as_ptr()); // Windows cũ để nó trong WinSxS
                }
                if dll.is_null() {
                    return None;
                }
                Some(Api { $($name: std::mem::transmute(GetProcAddress(dll, concat!("Gdip", stringify!($name), "\0").as_ptr())
                    .or_else(|| GetProcAddress(dll, concat!(stringify!($name), "\0").as_ptr()))?)),* })
            }
        }
    };
}

api! {
    GdiplusStartup(*mut usize, *const StartupInput, usize);
    CreateFontFamilyFromName(*const u16, H, *mut H);
    GetGenericFontFamilySansSerif(*mut H);
    StringFormatGetGenericTypographic(*mut H);
    CreateStringFormat(i32, u16, *mut H);
    SetStringFormatAlign(H, i32);
    SetStringFormatLineAlign(H, i32);
    GetEmHeight(H, i32, *mut u16);
    GetLineSpacing(H, i32, *mut u16);
    GetCellAscent(H, i32, *mut u16);
    CreateFont(H, f32, i32, i32, *mut H);
    DeleteFont(H);
    CreateBitmapFromScan0(i32, i32, i32, i32, *mut u32, *mut H);
    GetImageGraphicsContext(H, *mut H);
    DeleteGraphics(H);
    DisposeImage(H);
    SetSmoothingMode(H, i32);
    SetTextRenderingHint(H, i32);
    SetPixelOffsetMode(H, i32);
    Flush(H, i32);
    SaveGraphics(H, *mut u32);
    RestoreGraphics(H, u32);
    TranslateWorldTransform(H, f32, f32, i32);
    RotateWorldTransform(H, f32, i32);
    CreatePen1(u32, f32, i32, *mut H);
    SetPenLineCap197819(H, i32, i32, i32);
    SetPenLineJoin(H, i32);
    SetPenDashArray(H, *const f32, i32);
    SetPenDashStyle(H, i32);
    DeletePen(H);
    CreateSolidFill(u32, *mut H);
    DeleteBrush(H);
    DrawLines(H, H, *const Dot, i32);
    DrawPolygon(H, H, *const Dot, i32);
    DrawRectangle(H, H, f32, f32, f32, f32);
    DrawEllipse(H, H, f32, f32, f32, f32);
    DrawPath(H, H, H);
    FillPolygon(H, H, *const Dot, i32, i32);
    FillRectangle(H, H, f32, f32, f32, f32);
    FillEllipse(H, H, f32, f32, f32, f32);
    FillPath(H, H, H);
    CreatePath(i32, *mut H);
    DeletePath(H);
    AddPathString(H, *const u16, i32, H, i32, f32, *const Area, H);
    AddPathRectangle(H, f32, f32, f32, f32);
    AddPathArc(H, f32, f32, f32, f32, f32, f32);
    ClosePathFigure(H);
    GetPathWorldBounds(H, *mut Area, H, H);
    CreateMatrix2(f32, f32, f32, f32, f32, f32, *mut H);
    TransformPath(H, H);
    DeleteMatrix(H);
    DrawString(H, *const u16, i32, H, *const Area, H, H);
    MeasureString(H, *const u16, i32, H, *const Area, H, *mut Area, *mut i32, *mut i32);
}

#[repr(C)]
struct StartupInput {
    version: u32,
    debug: usize,
    no_thread: i32,
    no_codecs: i32,
}

/// Các phông đã mở, dùng tới khi tắt HRemote.
struct Fonts {
    family: H,
    semibold: H,
    tight: H,  // không chừa lề hai bên chữ
    middle: H, // giữa ô
    left: H,   // sát trái, giữa theo chiều dọc
}

static OPEN: OnceLock<Option<(Api, Fonts)>> = OnceLock::new();

fn start() -> Option<(Api, Fonts)> {
    let a = load()?;
    let make = |f: &dyn Fn(*mut H)| {
        let mut h = 0;
        f(&mut h);
        h
    };
    unsafe {
        let input = StartupInput { version: 1, debug: 0, no_thread: 0, no_codecs: 0 };
        let mut token = 0;
        if (a.GdiplusStartup)(&mut token, &input, 0) != 0 {
            return None;
        }
        let family = |name| make(&|h| {
                (a.CreateFontFamilyFromName)(wide(name).as_ptr(), 0, h);
            });
        let format = || {
            let f = make(&|h| {
                (a.CreateStringFormat)(0, 0, h);
            });
            (a.SetStringFormatLineAlign)(f, 1);
            f
        };
        let mut f = Fonts {
            family: family("Segoe UI"),
            semibold: family("Segoe UI Semibold"),
            tight: make(&|h| {
                (a.StringFormatGetGenericTypographic)(h);
            }),
            middle: format(),
            left: format(),
        };
        (a.SetStringFormatAlign)(f.middle, 1);
        if f.family == 0 {
            f.family = make(&|h| {
                (a.GetGenericFontFamilySansSerif)(h);
            });
        }
        Some((a, f))
    }
}

/// Bật GDI+ một lần cho cả tiến trình; phải thành công trước khi dùng phần còn lại.
pub fn open_gdiplus() -> Res<()> {
    OPEN.get_or_init(start).as_ref().map(|_| ()).ok_or_else(|| err("Windows không mở được bộ vẽ GDI+."))
}

fn api() -> &'static Api {
    &OPEN.get().and_then(Option::as_ref).expect("GDI+ chưa mở").0
}
fn fonts() -> &'static Fonts {
    &OPEN.get().and_then(Option::as_ref).expect("GDI+ chưa mở").1
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Dot(pub f32, pub f32);

pub fn dot(x: f64, y: f64) -> Dot {
    Dot(x as f32, y as f32)
}

pub fn dots_of(pts: &[Pt]) -> Vec<Dot> {
    pts.iter().map(|p| Dot(p.0 as f32, p.1 as f32)).collect()
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn area(x: f64, y: f64, w: f64, h: f64) -> Area {
    Area { x: x as f32, y: y as f32, w: w as f32, h: h as f32 }
}

pub fn area_of(r: Rect) -> Area {
    Area { x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32 }
}

pub fn ring(x: f64, y: f64, r: f64) -> Area {
    area(x - r, y - r, 2.0 * r, 2.0 * r)
}

impl Area {
    pub fn grow(self, d: f64) -> Area {
        let f = d as f32;
        Area { x: self.x - f, y: self.y - f, w: self.w + 2.0 * f, h: self.h + 2.0 * f }
    }
    pub fn join(self, b: Area) -> Area {
        let (x, y) = (self.x.min(b.x), self.y.min(b.y));
        Area { x, y, w: (self.x + self.w).max(b.x + b.w) - x, h: (self.y + self.h).max(b.y + b.h) - y }
    }
    pub fn ceil(self) -> Rect {
        rect(self.x.ceil() as i32, self.y.ceil() as i32, self.w.ceil() as i32, self.h.ceil() as i32)
    }
    pub fn down(self, d: f64) -> Area {
        Area { y: self.y + d as f32, ..self }
    }
    pub fn middle(self) -> (f64, f64) {
        ((self.x + self.w / 2.0) as f64, (self.y + self.h / 2.0) as f64)
    }
}

pub const PLAIN: i32 = 0;
pub const BOLD: i32 = 1;
pub const ITALIC: i32 = 2;
const UNIT_PIXEL: i32 = 2;

pub fn argb(alpha: i32, c: u32) -> u32 {
    (alpha as u32) << 24 | c
}

/// Một loại nét: màu có độ trong, bề rộng, đầu nét, kiểu đứt.
#[derive(Clone, Copy)]
pub struct Nib {
    pub color: u32,
    pub width: f64,
    pub end: i32,
    pub dash: bool,
    pub gaps: &'static [f32],
}

pub const SQUARE: i32 = 1;
const ROUND: i32 = 2;

pub fn nib(color: u32, width: f64) -> Nib {
    Nib { color, width, end: 0, dash: false, gaps: &[] }
}

pub fn round_nib(color: u32, width: f64) -> Nib {
    Nib { end: ROUND, ..nib(color, width) }
}

pub fn dashed(color: u32, width: f64) -> Nib {
    Nib { dash: true, ..nib(color, width) }
}

struct Pen(H);

impl Pen {
    fn new(n: Nib) -> Pen {
        let a = api();
        let mut pen = 0;
        unsafe {
            (a.CreatePen1)(n.color, n.width as f32, 0, &mut pen);
            (a.SetPenLineCap197819)(pen, n.end, n.end, if n.end == ROUND { 2 } else { 0 });
            (a.SetPenLineJoin)(pen, 2);
            if !n.gaps.is_empty() {
                (a.SetPenDashArray)(pen, n.gaps.as_ptr(), n.gaps.len() as i32);
            } else if n.dash {
                (a.SetPenDashStyle)(pen, 1);
            }
        }
        Pen(pen)
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        unsafe { (api().DeletePen)(self.0) };
    }
}

struct Brush(H);

impl Brush {
    fn new(c: u32) -> Brush {
        let mut b = 0;
        unsafe { (api().CreateSolidFill)(c, &mut b) };
        Brush(b)
    }
}

impl Drop for Brush {
    fn drop(&mut self) {
        unsafe { (api().DeleteBrush)(self.0) };
    }
}

/// Phông của giao diện.
pub struct Face(H);

impl Face {
    /// Phông cỡ px điểm ảnh; đậm vừa nếu máy có Segoe UI Semibold.
    pub fn new(px: f64, strong: bool) -> Face {
        let f = fonts();
        match strong {
            true if f.semibold != 0 => Face::open(f.semibold, px, PLAIN),
            _ => Face::open(f.family, px, if strong { BOLD } else { PLAIN }),
        }
    }
    pub fn bold(px: f64) -> Face {
        Face::open(fonts().family, px, BOLD)
    }
    fn open(family: H, px: f64, style: i32) -> Face {
        let mut f = 0;
        unsafe { (api().CreateFont)(family, px as f32, style, UNIT_PIXEL, &mut f) };
        Face(f)
    }
}

impl Drop for Face {
    fn drop(&mut self) {
        unsafe { (api().DeleteFont)(self.0) };
    }
}

/// Cách đặt chữ trong ô.
#[derive(Clone, Copy)]
pub enum Fit {
    Tight,
    Left,
}

/// Chiều cao dòng và phần trên chân chữ, ở cỡ chữ px.
pub fn line_of(style: i32, px: f64) -> (f64, f64) {
    let (a, f) = (api(), fonts().family);
    let (mut em, mut line, mut up) = (0u16, 0u16, 0u16);
    unsafe {
        (a.GetEmHeight)(f, style, &mut em);
        (a.GetLineSpacing)(f, style, &mut line);
        (a.GetCellAscent)(f, style, &mut up);
    }
    if em == 0 {
        return (px * 1.33, px);
    }
    (px * line as f64 / em as f64, px * up as f64 / em as f64)
}

/// Mặt vẽ GDI+ trên một ảnh tạm.
pub struct Paper {
    s: Surface,
    g: H,
    img: H,
}

impl Deref for Paper {
    type Target = Surface;
    fn deref(&self) -> &Surface {
        &self.s
    }
}

impl DerefMut for Paper {
    fn deref_mut(&mut self) -> &mut Surface {
        &mut self.s
    }
}

impl Drop for Paper {
    fn drop(&mut self) {
        unsafe {
            (api().DeleteGraphics)(self.g);
            (api().DisposeImage)(self.img);
        }
    }
}

impl Paper {
    pub fn new(w: i32, h: i32) -> Option<Paper> {
        const RGB32: i32 = 0x22009;
        let a = api();
        let mut p = Paper { s: Surface::new(w, h, 0)?, g: 0, img: 0 };
        unsafe {
            (a.CreateBitmapFromScan0)(w, h, w * 4, RGB32, p.s.pix().as_mut_ptr(), &mut p.img);
            (a.GetImageGraphicsContext)(p.img, &mut p.g);
            if p.g == 0 {
                return None;
            }
            (a.SetSmoothingMode)(p.g, 4); // khử răng cưa
            (a.SetTextRenderingHint)(p.g, 3);
        }
        Some(p)
    }

    /// Chờ GDI+ vẽ xong vào ảnh.
    pub fn flush(&self) {
        unsafe { (api().Flush)(self.g, 1) };
    }

    /// Chạy f rồi đặt lại trạng thái của mặt vẽ như trước.
    pub fn keep(&mut self, f: impl FnOnce(&mut Paper)) {
        let mut state = 0;
        unsafe { (api().SaveGraphics)(self.g, &mut state) };
        f(self);
        unsafe { (api().RestoreGraphics)(self.g, state) };
    }
    pub fn shift(&self, x: f64, y: f64) {
        unsafe { (api().TranslateWorldTransform)(self.g, x as f32, y as f32, 0) };
    }
    pub fn turn(&self, degrees: f64) {
        unsafe { (api().RotateWorldTransform)(self.g, degrees as f32, 0) };
    }
    pub fn sharp_offset(&self) {
        unsafe { (api().SetPixelOffsetMode)(self.g, 2) };
    }

    pub fn lines(&self, n: Nib, pts: &[Dot]) {
        unsafe { (api().DrawLines)(self.g, Pen::new(n).0, pts.as_ptr(), pts.len() as i32) };
    }
    pub fn polygon(&self, n: Nib, pts: &[Dot]) {
        unsafe { (api().DrawPolygon)(self.g, Pen::new(n).0, pts.as_ptr(), pts.len() as i32) };
    }
    pub fn fill_polygon(&self, c: u32, pts: &[Dot]) {
        unsafe { (api().FillPolygon)(self.g, Brush::new(c).0, pts.as_ptr(), pts.len() as i32, 0) };
    }
    pub fn rectangle(&self, n: Nib, a: Area) {
        unsafe { (api().DrawRectangle)(self.g, Pen::new(n).0, a.x, a.y, a.w, a.h) };
    }
    pub fn ellipse(&self, n: Nib, a: Area) {
        unsafe { (api().DrawEllipse)(self.g, Pen::new(n).0, a.x, a.y, a.w, a.h) };
    }
    pub fn fill_rect(&self, c: u32, a: Area) {
        unsafe { (api().FillRectangle)(self.g, Brush::new(c).0, a.x, a.y, a.w, a.h) };
    }
    pub fn fill_ellipse(&self, c: u32, a: Area) {
        unsafe { (api().FillEllipse)(self.g, Brush::new(c).0, a.x, a.y, a.w, a.h) };
    }
    pub fn disc(&self, c: u32, x: f64, y: f64, r: f64) {
        self.fill_ellipse(c, ring(x, y, r));
    }
    pub fn stroke(&self, n: Nib, o: &Outline) {
        unsafe { (api().DrawPath)(self.g, Pen::new(n).0, o.0) };
    }
    pub fn fill_outline(&self, c: u32, o: &Outline) {
        unsafe { (api().FillPath)(self.g, Brush::new(c).0, o.0) };
    }
    pub fn round_rect(&self, n: Nib, a: Area, radius: f64) {
        self.stroke(n, &Outline::round(a, radius));
    }
    pub fn fill_round(&self, c: u32, a: Area, radius: f64) {
        self.fill_outline(c, &Outline::round(a, radius));
    }

    pub fn write(&self, t: &str, a: Area, c: u32, font: &Face, fit: Fit) {
        let f = match fit {
            Fit::Tight => fonts().tight,
            Fit::Left => fonts().left,
        };
        self.put(t, a, c, font, f);
    }

    fn put(&self, t: &str, a: Area, c: u32, font: &Face, format: H) {
        let u = wide(t);
        unsafe { (api().DrawString)(self.g, u.as_ptr(), u.len() as i32 - 1, font.0, &a, format, Brush::new(c).0) };
    }

    /// Viết chữ giữa ô a.
    pub fn label(&self, t: &str, a: Area, c: u32, px: f64, strong: bool) {
        self.put(t, a, c, &Face::new(px, strong), fonts().middle);
    }

    pub fn measure(&self, t: &str, font: &Face) -> (f64, f64) {
        let u = wide(t);
        let mut got = Area::default();
        let none = Area::default();
        unsafe {
            (api().MeasureString)(self.g, u.as_ptr(), u.len() as i32 - 1, font.0, &none, fonts().tight, &mut got, null_mut(), null_mut())
        };
        (got.w as f64, got.h as f64)
    }

    /// Viên bo tròn nền sẫm có bóng, chữ trắng ở giữa.
    #[allow(clippy::too_many_arguments)]
    pub fn pill(&self, t: &str, font: &Face, x: f64, y: f64, pad: (f64, f64), radius: f64, s: f64) {
        let (w, h) = self.measure(t, font);
        let r = area(x, y, w + 2.0 * pad.0, h + 2.0 * pad.1);
        for i in [3.0, 2.0, 1.0] {
            self.fill_round(argb(18, 0), r.down(i * s).grow(i * s), radius + i * s);
        }
        self.fill_round(argb(236, 0x18181B), r, radius);
        self.write(t, area(x + pad.0, y + pad.1, 0.0, 0.0), argb(255, 0xFFFFFF), font, Fit::Tight);
    }
}

/// Đường viền tự do.
pub struct Outline(H);

impl Drop for Outline {
    fn drop(&mut self) {
        unsafe { (api().DeletePath)(self.0) };
    }
}

impl Outline {
    pub fn new() -> Outline {
        let mut o = 0;
        unsafe { (api().CreatePath)(0, &mut o) };
        Outline(o)
    }

    fn round(a: Area, radius: f64) -> Outline {
        let o = Outline::new();
        let r = (radius as f32).min(a.w.min(a.h) / 2.0).max(0.5);
        let d = 2.0 * r;
        let (right, bottom) = (a.x + a.w - d, a.y + a.h - d);
        unsafe {
            for (x, y, from) in [(a.x, a.y, 180.0), (right, a.y, 270.0), (right, bottom, 0.0), (a.x, bottom, 90.0)] {
                (api().AddPathArc)(o.0, x, y, d, d, from, 90.0);
            }
            (api().ClosePathFigure)(o.0);
        }
        o
    }

    pub fn text(&self, t: &str, x: f64, y: f64, em: f64, style: i32) {
        if t.is_empty() {
            return;
        }
        let u = wide(t);
        let at = area(x, y, 0.0, 0.0);
        unsafe { (api().AddPathString)(self.0, u.as_ptr(), u.len() as i32 - 1, fonts().family, style, em as f32, &at, fonts().tight) };
    }

    pub fn add(&self, a: Area) {
        unsafe { (api().AddPathRectangle)(self.0, a.x, a.y, a.w, a.h) };
    }

    pub fn bounds(&self) -> Area {
        let mut a = Area::default();
        unsafe { (api().GetPathWorldBounds)(self.0, &mut a, 0, 0) };
        a
    }

    /// Dời và thu phóng nét về giữa điểm (x, y).
    pub fn center(&self, x: f64, y: f64, zoom: f64) {
        let (cx, cy) = self.bounds().middle();
        let (a, z) = (api(), zoom as f32);
        let mut m = 0;
        unsafe {
            (a.CreateMatrix2)(z, 0.0, 0.0, z, (x - cx * zoom) as f32, (y - cy * zoom) as f32, &mut m);
            (a.TransformPath)(self.0, m);
            (a.DeleteMatrix)(m);
        }
    }
}
