//! Nén video H.264 bằng card đồ họa qua Media Foundation, nên chạy với NVIDIA, Intel và
//! AMD mà không cần bộ công cụ riêng của từng hãng.
//!
//! Bộ nén của card chạy kiểu không đồng bộ: nó báo "cần hình" và "có video" qua hàng sự
//! kiện, ta phải đợi đúng sự kiện mới được đưa hình vào hay lấy video ra.

use super::os::*;
use crate::base::*;
use crate::stream::{Packet, Video};
use std::time::Instant;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

const MF_VERSION: usize = 0x0002_0070;
const CATEGORY_ENCODER: GUID = guid(0xf79eac7d, 0xe545, 0x4387, [0xbd, 0xee, 0xd6, 0x47, 0xd7, 0xbd, 0xe4, 0x2a]);
const VIDEO: GUID = guid(0x73646976, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
const NV12: GUID = guid(0x3231564e, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
const H264: GUID = guid(0x34363248, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
const IID_TRANSFORM: GUID = guid(0xbf94c121, 0x5b05, 0x4e6f, [0x80, 0, 0xba, 0x59, 0x89, 0x61, 0x41, 0x4d]);
const IID_EVENTS: GUID = guid(0x2cd0bd52, 0xbcd5, 0x4b89, [0xb6, 0x2c, 0xea, 0xdc, 0x0c, 0x03, 0x1e, 0x7d]);
const IID_CODEC: GUID = guid(0x901db4c7, 0x31ce, 0x41a2, [0x85, 0xdc, 0x8f, 0xa0, 0xbf, 0x41, 0xb8, 0xda]);
const MAJOR: GUID = guid(0x48eba18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
const SUBTYPE: GUID = guid(0xf7e34c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
const BITRATE: GUID = guid(0x20332624, 0xfb0d, 0x4d9e, [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e]);
const INTERLACE: GUID = guid(0xe2724bb8, 0xe676, 0x4806, [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd]);
const FRAME_SIZE: GUID = guid(0x1652c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
const FRAME_RATE: GUID = guid(0xc459a2e8, 0x3d2c, 0x4e44, [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0]);
const ASPECT: GUID = guid(0xc6376a1e, 0x8d0a, 0x4027, [0xbe, 0x45, 0x6d, 0x9a, 0x0a, 0xd3, 0x9b, 0xb6]);
const PROFILE: GUID = guid(0xad76a80b, 0x2d5c, 0x4e0b, [0xb3, 0x75, 0x64, 0xe5, 0x20, 0x13, 0x70, 0x36]);
const MATRIX: GUID = guid(0x3e23d450, 0x2c75, 0x4d25, [0xa0, 0x0e, 0xb9, 0x16, 0x70, 0xd1, 0x23, 0x27]);
const RANGE: GUID = guid(0xc21b8ee5, 0xb956, 0x4071, [0x8d, 0xaf, 0x32, 0x5e, 0xdf, 0x5c, 0xab, 0x11]);
const ASYNC: GUID = guid(0xf81a699a, 0x649a, 0x497d, [0x8c, 0x73, 0x29, 0xf8, 0xfe, 0xd6, 0xad, 0x7a]);
const UNLOCK: GUID = guid(0xe5666d6b, 0x3422, 0x4eb6, [0xa4, 0x21, 0xda, 0x7d, 0xb1, 0xf8, 0xe2, 0x07]);
const LOW_LATENCY: GUID = guid(0x9c27891a, 0xed7a, 0x40e1, [0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee]);
const CLEAN_POINT: GUID = guid(0x9cdf01d8, 0xa0f0, 0x43ba, [0xb0, 0x77, 0xea, 0xa0, 0x6c, 0xbd, 0x72, 0x8a]);
const FRIENDLY: GUID = guid(0x314ffbae, 0x5b41, 0x4c95, [0x9c, 0x19, 0x4e, 0x7d, 0x58, 0x6f, 0xac, 0xe3]);
// Các mục của ICodecAPI.
const RATE_MODE: GUID = guid(0x1c0608e9, 0x370c, 0x4710, [0x8a, 0x58, 0xcb, 0x61, 0x81, 0xc4, 0x24, 0x23]);
const MEAN_RATE: GUID = guid(0xf7222374, 0x2144, 0x4815, [0xb5, 0x50, 0xa3, 0x7f, 0x8e, 0x12, 0xee, 0x52]);
const KEY_EVERY: GUID = guid(0x95f31b26, 0x95a4, 0x41aa, [0x93, 0x03, 0x24, 0x6a, 0x7f, 0xc6, 0xee, 0xf1]);
const B_FRAMES: GUID = guid(0x8d390aac, 0xdc5c, 0x4200, [0xb5, 0x7f, 0x81, 0x4d, 0x04, 0xba, 0xba, 0xb2]);
const FORCE_KEY: GUID = guid(0x398c1b98, 0x8353, 0x475a, [0x9e, 0xf2, 0x8f, 0x26, 0x5d, 0x26, 0x03, 0x45]);

// Vị trí hàm trong bảng của từng giao diện.
const GET_U32: usize = 7;
const SET_U32: usize = 21;
const SET_U64: usize = 22;
const SET_GUID: usize = 24;
const ACTIVATE: usize = 33;
const SET_TIME: usize = 36;
const SET_DURATION: usize = 38;
const CONTIGUOUS: usize = 41;
const ADD_BUFFER: usize = 42;
const LOCK: usize = 3;
const UNLOCK_BUFFER: usize = 4;
const SET_LENGTH: usize = 6;
const STREAM_IDS: usize = 5;
const OUTPUT_INFO: usize = 7;
const ATTRIBUTES: usize = 8;
const INPUT_TYPE: usize = 15;
const OUTPUT_TYPE: usize = 16;
const MESSAGE: usize = 23;
const INPUT: usize = 24;
const OUTPUT: usize = 25;
const NEXT_EVENT: usize = 3;
const EVENT_TYPE: usize = 33;
const SET_VALUE: usize = 9;

const NEED_INPUT: u32 = 601;
const HAVE_OUTPUT: u32 = 602;
const NO_EVENTS: u32 = 0xC00D3E80;
const NEED_MORE: u32 = 0xC00D6D72;
const STREAM_CHANGE: u32 = 0xC00D6D61;
const PROVIDES: u32 = 0x100 | 0x200; // bộ nén tự cấp mẫu ra, hoặc có thể tự cấp
const PATIENCE: u64 = 500; // ms chờ card trước khi coi là hỏng

#[repr(C)]
struct TypeInfo {
    major: GUID,
    sub: GUID,
}

#[repr(C)]
#[derive(Default)]
struct OutInfo {
    flags: u32,
    size: u32,
    align: u32,
}

#[repr(C)]
#[derive(Default)]
struct OutBuffer {
    stream: u32,
    sample: usize,
    status: u32,
    events: usize,
}

/// VARIANT chứa số nguyên 32 bit hoặc đúng sai.
#[repr(C)]
struct Number {
    kind: u16,
    pad: [u16; 3],
    value: u64,
    more: u64,
}

fn check(what: &str, hr: u32) -> Res<()> {
    if hr & 0x8000_0000 == 0 {
        return Ok(());
    }
    Err(err(format!("nén video: {what}, mã {hr:08x}")))
}

fn need<T>(what: &str, r: Result<T, u32>) -> Res<T> {
    r.map_err(|hr| err(format!("nén video: {what}, mã {hr:08x}")))
}

fn at_ref(g: &GUID) -> usize {
    g as *const GUID as usize
}

/// Gọi hàm của mfplat.dll trả về một đối tượng qua tham số cuối.
fn make(name: &'static std::ffi::CStr, a: &[usize]) -> Res<Com> {
    let f = proc("mfplat.dll", name)?;
    let mut p = 0usize;
    let hr = unsafe {
        match *a {
            [] => std::mem::transmute::<usize, unsafe extern "system" fn(*mut usize) -> u32>(f)(&mut p),
            [x] => std::mem::transmute::<usize, unsafe extern "system" fn(usize, *mut usize) -> u32>(f)(x, &mut p),
            _ => unreachable!("mfplat: quá nhiều tham số"),
        }
    };
    check("không tạo được đối tượng", hr)?;
    Com::from(p).ok_or_else(|| err("nén video: đối tượng rỗng"))
}

struct Encoder {
    mft: Com,
    events: Option<Com>, // None là bộ nén đồng bộ
    codec: Option<Com>,
    ids: (u32, u32),
    own: u32, // cỡ vùng nhớ ta phải cấp cho video ra, 0 là bộ nén tự cấp
    hungry: u32,
    count: i64,
    span: i64, // độ dài một hình, đơn vị 100 ns
    name: String,
}

// Media Foundation chạy ở chế độ nhiều luồng, và mỗi bộ nén chỉ một luồng dùng.
unsafe impl Send for Encoder {}

pub fn open(w: i32, h: i32, fps: u32) -> Res<Box<dyn Video>> {
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
    let start: unsafe extern "system" fn(usize, usize) -> u32 = unsafe { std::mem::transmute(proc("mfplat.dll", c"MFStartup")?) };
    check("không mở được Media Foundation", unsafe { start(MF_VERSION, 1) })?;
    let mut why = err("máy này không có bộ nén video H.264");
    // Card trước; không có thì bộ nén bằng CPU của Windows.
    for flags in [0x04 | 0x40, 0x01 | 0x40] {
        for a in list(flags)? {
            match Encoder::new(&a, w, h, fps) {
                Ok(e) => return Ok(Box::new(e)),
                Err(e) => {
                    log!("bỏ qua một bộ nén video: {e}");
                    why = e;
                }
            }
        }
    }
    Err(why)
}

fn list(flags: usize) -> Res<Vec<Com>> {
    type Enum = unsafe extern "system" fn(GUID, u32, *const TypeInfo, *const TypeInfo, *mut *mut usize, *mut u32) -> u32;
    let f: Enum = unsafe { std::mem::transmute(proc("mfplat.dll", c"MFTEnumEx")?) };
    let (input, output) = (TypeInfo { major: VIDEO, sub: NV12 }, TypeInfo { major: VIDEO, sub: H264 });
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    check("không liệt kê được bộ nén", unsafe { f(CATEGORY_ENCODER, flags as u32, &input, &output, &mut p, &mut n) })?;
    if p.is_null() {
        return Ok(vec![]);
    }
    let out = unsafe { std::slice::from_raw_parts(p, n as usize) }.iter().filter_map(|&x| Com::from(x)).collect();
    unsafe { CoTaskMemFree(p as _) };
    Ok(out)
}

impl Encoder {
    fn new(act: &Com, w: i32, h: i32, fps: u32) -> Res<Encoder> {
        let mut text = [0u16; 128];
        act.call(12, &[at_ref(&FRIENDLY), text.as_mut_ptr() as usize, text.len(), 0]);
        let name = narrow(&text);
        let mft = need("không mở được bộ nén", act.get(ACTIVATE, &[at_ref(&IID_TRANSFORM)]))?;
        let mut events = None;
        if let Ok(a) = mft.get(ATTRIBUTES, &[]) {
            let mut on = 0u32;
            a.call(GET_U32, &[at_ref(&ASYNC), at(&mut on)]);
            if on != 0 {
                check("bộ nén không cho dùng", a.call(SET_U32, &[at_ref(&UNLOCK), 1]))?;
                events = Some(need("bộ nén không có hàng sự kiện", mft.get(0, &[at_ref(&IID_EVENTS)]))?);
            }
            a.call(SET_U32, &[at_ref(&LOW_LATENCY), 1]);
        }
        let mut ids = (0u32, 0u32);
        mft.call(STREAM_IDS, &[1, at(&mut ids.0), 1, at(&mut ids.1)]); // không hỗ trợ thì cả hai là 0
        let codec = mft.get(0, &[at_ref(&IID_CODEC)]).ok();
        // Đủ nét cho chữ khi cuộn: khoảng 20 Mbit mỗi giây ở Full HD 60 hình.
        let rate = (w as u64 * h as u64 * fps as u64 * 16 / 100).clamp(4_000_000, 40_000_000) as usize;
        let mut e = Encoder { mft, events, codec, ids, own: 0, hungry: 0, count: 0, span: 10_000_000 / fps as i64, name };
        e.tune(&RATE_MODE, 19, 0); // CBR: không để một hình phình to làm nghẽn mạng
        e.tune(&MEAN_RATE, 19, rate as u64);
        e.tune(&B_FRAMES, 19, 0);
        e.tune(&KEY_EVERY, 19, 60 * fps as u64);
        e.tune(&LOW_LATENCY, 11, 0xFFFF);
        let pair = |a: u32, b: u32| ((a as u64) << 32 | b as u64) as usize;
        let kind = |sub: &GUID| -> Res<Com> {
            let t = make(c"MFCreateMediaType", &[])?;
            t.call(SET_GUID, &[at_ref(&MAJOR), at_ref(&VIDEO)]);
            t.call(SET_GUID, &[at_ref(&SUBTYPE), at_ref(sub)]);
            t.call(SET_U64, &[at_ref(&FRAME_SIZE), pair(w as u32, h as u32)]);
            t.call(SET_U64, &[at_ref(&FRAME_RATE), pair(fps, 1)]);
            t.call(SET_U64, &[at_ref(&ASPECT), pair(1, 1)]);
            t.call(SET_U32, &[at_ref(&INTERLACE), 2]); // từng hình trọn vẹn
            t.call(SET_U32, &[at_ref(&MATRIX), 1]); // BT.709
            t.call(SET_U32, &[at_ref(&RANGE), 2]); // dải hẹp 16 đến 235
            Ok(t)
        };
        let out = kind(&H264)?;
        out.call(SET_U32, &[at_ref(&BITRATE), rate]);
        out.call(SET_U32, &[at_ref(&PROFILE), 100]); // High
        check("không nhận kiểu video ra", e.mft.call(OUTPUT_TYPE, &[ids.1 as usize, out.0, 0]))?;
        check("không nhận kiểu hình vào", e.mft.call(INPUT_TYPE, &[ids.0 as usize, kind(&NV12)?.0, 0]))?;
        e.measure()?;
        for m in [0x10000000usize, 0x10000003] {
            check("bộ nén không bắt đầu", e.mft.call(MESSAGE, &[m, 0]))?; // bắt đầu phát, bắt đầu luồng
        }
        Ok(e)
    }

    /// Vài mục card không có; thiếu thì vẫn nén được nên không coi là lỗi.
    fn tune(&self, what: &GUID, kind: u16, value: u64) {
        if let Some(c) = &self.codec {
            let mut v = Number { kind, pad: [0; 3], value, more: 0 };
            c.call(SET_VALUE, &[at_ref(what), at(&mut v)]);
        }
    }

    fn measure(&mut self) -> Res<()> {
        let mut i = OutInfo::default();
        check("không rõ cỡ video ra", self.mft.call(OUTPUT_INFO, &[self.ids.1 as usize, at(&mut i)]))?;
        self.own = if i.flags & PROVIDES != 0 { 0 } else { i.size.max(1 << 20) };
        Ok(())
    }

    /// Lấy một sự kiện đang chờ, 0 là chưa có.
    fn event(&self) -> Res<u32> {
        let Some(q) = &self.events else { return Ok(0) };
        const NO_WAIT: usize = 1;
        let e = match q.get(NEXT_EVENT, &[NO_WAIT]) {
            Ok(e) => e,
            Err(NO_EVENTS) => return Ok(0),
            Err(hr) => return Err(err(format!("nén video: mất hàng sự kiện, mã {hr:08x}"))),
        };
        let mut t = 0u32;
        e.call(EVENT_TYPE, &[at(&mut t)]);
        Ok(t)
    }

    fn feed(&mut self, nv12: &[u8]) -> Res<()> {
        let buf = make(c"MFCreateMemoryBuffer", &[nv12.len()])?;
        let mut p = 0usize;
        check("không ghi được hình", buf.call(LOCK, &[at(&mut p), 0, 0]))?;
        unsafe { std::ptr::copy_nonoverlapping(nv12.as_ptr(), p as *mut u8, nv12.len()) };
        buf.call(UNLOCK_BUFFER, &[]);
        buf.call(SET_LENGTH, &[nv12.len()]);
        let s = make(c"MFCreateSample", &[])?;
        s.call(ADD_BUFFER, &[buf.0]);
        s.call(SET_TIME, &[(self.count * self.span) as usize]);
        s.call(SET_DURATION, &[self.span as usize]);
        self.count += 1;
        check("bộ nén không nhận hình", self.mft.call(INPUT, &[self.ids.0 as usize, s.0, 0]))
    }

    /// Lấy một đoạn video; None là bộ nén còn chờ thêm hình.
    fn take(&mut self) -> Res<Option<Packet>> {
        for _ in 0..3 {
            let mut o = OutBuffer { stream: self.ids.1, ..OutBuffer::default() };
            let mine = if self.own > 0 {
                let s = make(c"MFCreateSample", &[])?;
                s.call(ADD_BUFFER, &[make(c"MFCreateMemoryBuffer", &[self.own as usize])?.0]);
                o.sample = s.0;
                Some(s)
            } else {
                None
            };
            let mut status = 0u32;
            let hr = self.mft.call(OUTPUT, &[0, 1, at(&mut o), at(&mut status)]);
            drop(Com::from(o.events));
            let s = match mine {
                Some(s) => Some(s),
                None => Com::from(o.sample),
            };
            match hr {
                NEED_MORE => return Ok(None),
                STREAM_CHANGE => {
                    // Bộ nén vừa chốt lại kiểu ra; nhận kiểu nó đưa rồi lấy lại.
                    let t = need("không rõ kiểu video mới", self.mft.get(14, &[self.ids.1 as usize, 0]))?;
                    check("không nhận kiểu video mới", self.mft.call(OUTPUT_TYPE, &[self.ids.1 as usize, t.0, 0]))?;
                    self.measure()?;
                    if self.events.is_some() {
                        return Ok(None); // nó sẽ báo lại khi có video
                    }
                    continue;
                }
                hr => check("không lấy được video", hr)?,
            }
            let Some(s) = s else { return Ok(None) };
            let mut key = 0u32;
            s.call(GET_U32, &[at_ref(&CLEAN_POINT), at(&mut key)]);
            let b = need("video ra rỗng", s.get(CONTIGUOUS, &[]))?;
            let (mut p, mut most, mut n) = (0usize, 0u32, 0u32);
            check("không đọc được video", b.call(LOCK, &[at(&mut p), at(&mut most), at(&mut n)]))?;
            let data = unsafe { std::slice::from_raw_parts(p as *const u8, n as usize) }.to_vec();
            b.call(UNLOCK_BUFFER, &[]);
            return Ok(Some(Packet { key: key != 0, data }));
        }
        Ok(None)
    }
}

impl Video for Encoder {
    fn encode(&mut self, nv12: &[u8], key: bool) -> Res<Vec<Packet>> {
        if key {
            self.tune(&FORCE_KEY, 19, 1);
        }
        let mut out = vec![];
        if self.events.is_none() {
            self.feed(nv12)?;
            while let Some(p) = self.take()? {
                out.push(p);
            }
            return Ok(out);
        }
        let from = Instant::now();
        let mut fed = false;
        loop {
            match self.event()? {
                NEED_INPUT => self.hungry += 1,
                HAVE_OUTPUT => out.extend(self.take()?),
                0 if fed && !out.is_empty() => return Ok(out),
                0 if from.elapsed() > ms(PATIENCE) => {
                    // Vài card giữ lại hình đầu tiên; đã nhận hình thì lần sau sẽ trả.
                    return if fed && self.count < 4 { Ok(out) } else { Err(err("nén video: card không trả lời")) };
                }
                0 => std::thread::sleep(std::time::Duration::from_micros(300)),
                _ => {}
            }
            if !fed && self.hungry > 0 {
                self.hungry -= 1;
                self.feed(nv12)?;
                fed = true;
            }
        }
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        for m in [0x10000002usize, 0x10000001, 0] {
            self.mft.call(MESSAGE, &[m, 0]); // hết luồng, thôi phát, bỏ hình còn giữ
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Frame;

    /// Nén hình cuộn giả và ghi lại, để đo trên máy thật và mở thử bằng trình xem video.
    #[test]
    fn encodes() {
        let (w, h) = (1920, 1080);
        let mut e = match open(w, h, 60) {
            Ok(e) => e,
            Err(e) if std::env::var("HREMOTE_VIDEO").is_err() => return println!("bỏ qua: {e}"),
            Err(e) => panic!("{e}"),
        };
        println!("bộ nén: {}", e.name());
        let (mut f, mut yuv, mut film) = (Frame::new(w, h), vec![], vec![]);
        let (mut paint, mut pack, mut size) = (vec![], vec![], vec![]);
        for i in 0..180 {
            for (y, row) in f.pix.chunks_exact_mut(w as usize * 4).enumerate() {
                let line = (y + i * 12) / 20;
                for (x, p) in row.chunks_exact_mut(4).enumerate() {
                    let ink = (y + i * 12) % 20 < 12 && (x / 3 * 7 + line * 13) % 5 < 2 && x % 9 < 6;
                    p[..3].fill(if ink { 30 } else { 245 });
                }
            }
            let t = Instant::now();
            crate::stream::nv12(&f, &mut yuv);
            paint.push(t.elapsed().as_secs_f64() * 1e3);
            let t = Instant::now();
            let got = e.encode(&yuv, i == 0).unwrap();
            pack.push(t.elapsed().as_secs_f64() * 1e3);
            size.push(got.iter().map(|p| p.data.len()).sum::<usize>() as f64 / 1024.0);
            assert!(i > 0 || got.first().is_none_or(|p| p.key && p.data.starts_with(&[0, 0, 0, 1])), "hình đầu không phải hình đủ");
            film.extend(got.into_iter().flat_map(|p| p.data));
        }
        for (name, v) in [("đổi màu ms", &mut paint), ("nén ms", &mut pack), ("KB/hình", &mut size)] {
            v.sort_by(f64::total_cmp);
            println!("{name}: giữa {:.1}, p90 {:.1}, cao nhất {:.1}", v[90], v[162], v[179]);
        }
        assert!(film.len() > 10_000);
        if let Ok(p) = std::env::var("HREMOTE_VIDEO") {
            std::fs::write(p, film).unwrap();
        }
    }
}
