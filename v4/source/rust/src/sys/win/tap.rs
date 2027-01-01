//! Lấy hình màn hình qua card đồ họa (DXGI Desktop Duplication). BitBlt phải chờ nhịp màn
//! hình, mất 17 đến 31 ms mỗi hình trên máy đích thật; cách này mất khoảng 1 ms, và Windows
//! tự báo khi có hình mới nên không phải dò.
//!
//! Một luồng riêng nhận hình khi còn người xem. Lúc nào chưa có hình thì read trả về false
//! và nơi gọi dùng BitBlt như cũ: màn hình đứng yên từ lúc bắt đầu, card không hỗ trợ, màn
//! hình xoay dọc, vừa đổi cỡ.

use super::os::*;
use crate::base::*;
use crate::desktop::{Frame, Rect, TAP_AFTER};
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::RECT;

#[derive(Default)]
pub struct ScreenTap(Arc<Mutex<Tap>>);

struct Tap {
    area: Rect, // màn hình đang nhận
    now: Frame,
    fresh: Arc<Signal>, // bật khi có hình mới
    wanted: Instant,
    beat: Instant, // lần gần nhất luồng nhận hình còn chạy
    running: bool,
    retry: Instant, // chưa thử lại trước lúc này
    misses: u32,    // số lần liền không mở được, để hỏi thưa dần
    said: String,   // lý do hỏng đã ghi nhật ký
}

impl Default for Tap {
    fn default() -> Tap {
        let old = long_ago();
        Tap { area: Rect::default(), now: Frame::default(), fresh: Signal::new(), wanted: old, beat: old, running: false, retry: old, misses: 0, said: String::new() }
    }
}

const LINGER: Duration = Duration::from_secs(3);
const STALL: Duration = Duration::from_secs(1); // card không trả lời lâu thế thì hình đang giữ đã cũ, dùng BitBlt

impl ScreenTap {
    /// Chép vùng r; mons là các màn hình lúc này, để không cắt nhầm hình cỡ cũ khi Windows
    /// vừa đổi độ phân giải.
    pub fn read(&self, r: Rect, mons: &[Rect], out: &mut Frame) -> bool {
        let inside = |m: &&Rect| r.x >= m.x && r.y >= m.y && r.x + r.w <= m.x + m.w && r.y + r.h <= m.y + m.h;
        let Some(&m) = mons.iter().find(inside) else { return false };
        if r.w <= 0 || r.h <= 0 {
            return false;
        }
        let mut t = self.0.lock();
        let now = Instant::now();
        if !t.running {
            if now < t.retry || TAP_AFTER.lock().is_some_and(|at| now < at) {
                return false;
            }
            t.running = true;
            t.area = m;
            t.wanted = now;
            t.now.w = 0;
            t.fresh = Signal::new();
            let me = self.0.clone();
            go("chụp qua card", move || run(&me, m));
            return false;
        }
        if t.area != m {
            return false; // luồng kia tự dừng khi không ai cần màn hình của nó nữa
        }
        t.wanted = now;
        if t.now.w != m.w || t.now.h != m.h || t.beat.elapsed() > STALL {
            return false;
        }
        out.size(r.w, r.h);
        let (row, from) = (r.w as usize * 4, ((r.x - m.x) * 4) as usize);
        let lines = t.now.pix.chunks_exact(m.w as usize * 4).skip((r.y - m.y) as usize);
        for (d, s) in out.pix.chunks_exact_mut(row).zip(lines) {
            d.copy_from_slice(&s[from..from + row]);
        }
        true
    }

    /// Tín hiệu sẽ bật khi có hình mới, None nếu đang dùng BitBlt.
    pub fn changed(&self) -> Option<Arc<Signal>> {
        let t = self.0.lock();
        (t.running && t.now.w != 0 && t.beat.elapsed() <= STALL).then(|| t.fresh.clone())
    }
}

enum Stop {
    Lost, // Windows đổi màn hình
    Bad(String),
}

type Step<T> = Result<T, Stop>;

fn bad<T>(what: &str, hr: u32) -> Step<T> {
    Err(Stop::Bad(format!("{what}, mã {hr:08x}")))
}

fn run(tap: &Mutex<Tap>, m: Rect) {
    let r = follow(tap, m);
    let mut t = tap.lock();
    t.misses = if t.now.w != 0 || r.is_ok() { 0 } else { t.misses + 1 };
    t.running = false;
    t.now.w = 0;
    t.fresh.set();
    match r {
        Ok(()) => {}
        Err(Stop::Lost) => t.retry = Instant::now() + ms(300 << t.misses.min(4)).min(secs(3)),
        Err(Stop::Bad(s)) => {
            t.retry = Instant::now() + secs(30);
            if s != t.said {
                log!("chưa chụp được qua card đồ họa, dùng cách cũ: {s}");
                t.said = s;
            }
        }
    }
}

const IID_FACTORY: GUID = guid(0x770aae78, 0xf26f, 0x4dba, [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87]);
const IID_OUTPUT1: GUID = guid(0x00cddea8, 0x939b, 0x4b83, [0xa3, 0x40, 0xa6, 0x85, 0x22, 0x66, 0x66, 0xcc]);
const IID_TEXTURE: GUID = guid(0x6f15aaf2, 0xd208, 0x4e89, [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c]);

#[repr(C)]
struct OutputDesc {
    name: [u16; 32],
    area: RECT,
    attached: i32,
    rotation: u32,
    monitor: usize,
}

#[repr(C)]
#[derive(Default)]
struct TextureDesc {
    w: u32,
    h: u32,
    mips: u32,
    array: u32,
    format: u32,
    samples: u32,
    quality: u32,
    usage: u32,
    bind: u32,
    cpu: u32,
    misc: u32,
}

#[repr(C)]
#[derive(Default)]
struct FrameInfo {
    presented: i64,
    mouse_at: i64,
    frames: u32,
    coalesced: i32,
    masked: i32,
    pointer: [i32; 3],
    metadata: u32,
    shape: u32,
}

#[repr(C)]
#[derive(Default)]
struct Mapped {
    data: usize,
    row: u32,
    depth: u32,
}

/// Card và đầu ra đang hiện màn hình m, và tên card.
fn find_output(m: Rect) -> Step<(Com, Com, String)> {
    let f = proc("dxgi.dll", c"CreateDXGIFactory1").map_err(|e| Stop::Bad(e.text))?;
    let make: unsafe extern "system" fn(*const GUID, *mut usize) -> u32 = unsafe { std::mem::transmute(f) };
    let mut p = 0;
    let hr = unsafe { make(&IID_FACTORY, &mut p) };
    if hr != 0 {
        return bad("không mở được DXGI", hr); // hỏng thì p không chắc là đối tượng thật
    }
    let Some(factory) = Com::from(p) else { return bad("không mở được DXGI", hr) };
    for i in 0.. {
        let Ok(adapter) = factory.get(7, &[i]) else { break };
        for j in 0.. {
            let Ok(o) = adapter.get(7, &[j]) else { break };
            let mut d: OutputDesc = unsafe { std::mem::zeroed() };
            o.call(7, &[at(&mut d)]);
            if area_of(&d.area) != m {
                continue;
            }
            if d.rotation > 1 {
                return Err(Stop::Bad("màn hình đang xoay".into()));
            }
            let out = match o.get(0, &[&IID_OUTPUT1 as *const _ as usize]) {
                Ok(out) => out,
                Err(hr) => return bad("card không có IDXGIOutput1", hr),
            };
            let mut info = [0u16; 160]; // DXGI_ADAPTER_DESC, 304 byte, tên đứng đầu
            adapter.call(8, &[info.as_mut_ptr() as usize]);
            return Ok((adapter, out, narrow(&info[..128])));
        }
    }
    Err(Stop::Lost) // Windows đang đổi cỡ, hai bên chưa khớp
}

/// Hình đang mượn của card, tự trả lại.
struct Held<'a>(&'a Com);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.call(14, &[]);
    }
}

/// Nhận hình cho tới khi không còn ai xem.
fn follow(tap: &Mutex<Tap>, m: Rect) -> Step<()> {
    let (adapter, out, name) = find_output(m)?;
    let f = proc("d3d11.dll", c"D3D11CreateDevice").map_err(|e| Stop::Bad(e.text))?;
    type Create = unsafe extern "system" fn(usize, u32, usize, u32, usize, u32, u32, *mut usize, usize, *mut usize) -> u32;
    let make: Create = unsafe { std::mem::transmute(f) };
    const BGRA: u32 = 0x20;
    const SDK: u32 = 7;
    let (mut dev, mut ctx) = (0, 0);
    let hr = unsafe { make(adapter.0, 0, 0, BGRA, 0, 0, SDK, &mut dev, 0, &mut ctx) };
    if hr != 0 {
        return bad("không mở được Direct3D", hr);
    }
    let (Some(dev), Some(ctx)) = (Com::from(dev), Com::from(ctx)) else {
        return bad("không mở được Direct3D", hr);
    };
    const DUPLICATE: usize = 22;
    const ACQUIRE: usize = 8;
    const WAIT_TIMEOUT: u32 = 0x887A0027;
    const LOST: u32 = 0x887A0026;
    const DENIED: u32 = 0x80070005;
    const FORMAT_BGRA: u32 = 87;
    let dup = match out.get(DUPLICATE, &[dev.0]) {
        Ok(d) => d,
        Err(LOST | DENIED) => return Err(Stop::Lost), // màn hình khóa, UAC, hoặc đang đổi cỡ
        Err(hr) => return bad("card không cho chép màn hình", hr),
    };
    let mut staging: Option<Com> = None;
    let mut back = Frame::default();
    let mut first = true;
    loop {
        let mut info = FrameInfo::default();
        let mut res = 0;
        match dup.call(ACQUIRE, &[100, at(&mut info), at(&mut res)]) {
            0 => {}
            WAIT_TIMEOUT => {
                if idle(tap) {
                    return Ok(());
                }
                continue;
            }
            LOST | DENIED => return Err(Stop::Lost),
            hr => return bad("mất đường chép màn hình", hr),
        }
        let held = Held(&dup);
        let Some(res) = Com::from(res) else { return bad("mất đường chép màn hình", 0) };
        if info.presented == 0 {
            // Chỉ con trỏ chuột di chuyển.
            drop((res, held));
            if idle(tap) {
                return Ok(());
            }
            continue;
        }
        let tex = match res.get(0, &[&IID_TEXTURE as *const _ as usize]) {
            Ok(t) => t,
            Err(hr) => return bad("không đọc được hình trên card", hr),
        };
        drop(res);
        let mut d = TextureDesc::default();
        tex.call(10, &[at(&mut d)]);
        if d.w as i32 != m.w || d.h as i32 != m.h || d.format != FORMAT_BGRA {
            return Err(Stop::Bad(format!("hình trên card là {}x{} kiểu {}, khác màn hình {}x{}", d.w, d.h, d.format, m.w, m.h)));
        }
        let stage = match &staging {
            Some(s) => s,
            None => {
                // D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ
                let mut want = TextureDesc { w: d.w, h: d.h, mips: 1, array: 1, format: d.format, samples: 1, usage: 3, cpu: 0x20000, ..TextureDesc::default() };
                match dev.get(5, &[at(&mut want), 0]) {
                    Ok(s) => staging.insert(s),
                    Err(hr) => return bad("không đọc được hình từ card", hr),
                }
            }
        };
        ctx.call(47, &[stage.0, tex.0]); // CopyResource
        drop((tex, held));
        let mut p = Mapped::default();
        let hr = ctx.call(14, &[stage.0, 0, 1, 0, at(&mut p)]); // Map để đọc
        if hr != 0 {
            return bad("không đọc được hình từ card", hr);
        }
        back.size(m.w, m.h);
        for (y, dst) in back.pix.chunks_exact_mut(m.w as usize * 4).enumerate() {
            let src = (p.data + y * p.row as usize) as *const u8;
            dst.copy_from_slice(unsafe { std::slice::from_raw_parts(src, dst.len()) });
        }
        ctx.call(15, &[stage.0, 0]);
        if std::mem::take(&mut first) {
            log!("chụp màn hình {}x{} qua card {name}", m.w, m.h);
        }
        if publish(tap, &mut back) {
            return Ok(());
        }
    }
}

/// Đổi hình vừa đọc với hình đang giữ; true là không còn ai xem.
fn publish(tap: &Mutex<Tap>, back: &mut Frame) -> bool {
    let mut t = tap.lock();
    std::mem::swap(&mut t.now, back);
    std::mem::replace(&mut t.fresh, Signal::new()).set();
    t.beat = Instant::now();
    t.wanted.elapsed() > LINGER
}

fn idle(tap: &Mutex<Tap>) -> bool {
    let mut t = tap.lock();
    t.beat = Instant::now();
    t.wanted.elapsed() > LINGER
}
