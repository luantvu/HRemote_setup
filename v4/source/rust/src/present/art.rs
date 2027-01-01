//! Ảnh nền và logo của máy chiếu. Khi chọn, HRemote giữ một bản đã xoay đúng chiều và thu
//! nhỏ, nên lúc chiếu không phải đọc ảnh gốc nhiều chục triệu điểm.
//!
//! Ảnh ở đây là Frame với độ trong suốt đã nhân sẵn vào màu.

use crate::base::*;
use crate::desktop::{rect, Frame, Rect};
use crate::picture;
use image::DynamicImage;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const WIDE_IMAGE: i32 = 3840;
pub const HIGH_IMAGE: i32 = 2160;
pub const LOGO_SIDE: i32 = 800;
const MAX_ART_FILE: u64 = 100 << 20;

/// Đọc ảnh ở from, thu vừa khung w x h rồi lưu trong dir với tên mới, vì cửa sổ đang
/// chiếu nhận ra ảnh mới nhờ tên khác. Ảnh nền lưu JPEG, logo lưu PNG để giữ phần trong
/// suốt.
pub fn keep_art(from: &Path, dir: &Path, name: &str, w: i32, h: i32, clear: bool) -> Res<PathBuf> {
    let st = std::fs::metadata(from).map_err(|_| err("Không mở được tệp ảnh đó."))?;
    if st.len() > MAX_ART_FILE {
        return Err(err("Tệp ảnh lớn hơn 100 MB."));
    }
    let b = std::fs::read(from).map_err(|_| err("Không đọc được tệp ảnh đó."))?;
    let (_, iw, ih) = picture::look(&b).ok_or_else(|| err("Chỉ dùng được ảnh JPEG hoặc PNG."))?;
    if !picture::fits(iw, ih, 2 * picture::MAX_PIXELS) {
        return Err(err("Ảnh có quá nhiều điểm ảnh."));
    }
    let im = picture::open(&b).map_err(|_| err("Tệp ảnh bị hỏng."))?;
    store_art(upright(premultiplied(im), orientation(&b)), dir, name, w, h, clear)
}

/// Thu ảnh vừa khung w x h rồi lưu trong dir với tên mới.
pub fn store_art(mut art: Frame, dir: &Path, name: &str, w: i32, h: i32, clear: bool) -> Res<PathBuf> {
    let (fw, fh) = fit_in(art.w, art.h, w, h);
    if fw < art.w {
        art = resize(&art, rect(0, 0, art.w, art.h), fw, fh);
    }
    let mut out = vec![];
    if clear {
        for p in art.pix.chunks_exact_mut(4) {
            p.swap(0, 2);
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        out = picture::write_png(&art.pix, art.w as u32, art.h as u32, png::ColorType::Rgba);
    } else {
        jpeg_encoder::Encoder::new(&mut out, 92)
            .encode(&art.pix, art.w as u16, art.h as u16, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| err(e.to_string()))?;
    }
    let path = dir.join(format!("{name}-{}.{}", random_hex(4), if clear { "png" } else { "jpg" }));
    std::fs::write(&path, out)?;
    Ok(path)
}

pub fn load_art(path: &Path) -> Res<Frame> {
    if std::fs::metadata(path)?.len() > MAX_ART_FILE {
        return Err(err("Tệp ảnh lớn hơn 100 MB."));
    }
    Ok(premultiplied(picture::open(&std::fs::read(path)?)?))
}

pub fn premultiplied(im: DynamicImage) -> Frame {
    let im = im.into_rgba8();
    let (w, h) = im.dimensions();
    let mut pix = im.into_raw();
    for p in pix.chunks_exact_mut(4) {
        p.swap(0, 2);
        let a = p[3] as u32;
        if a < 255 {
            for c in &mut p[..3] {
                *c = (*c as u32 * a / 255) as u8;
            }
        }
    }
    Frame { w: w as i32, h: h as i32, pix }
}

/// Thu w x h cho lọt khung, giữ tỉ lệ, không phóng to.
pub fn fit_in(w: i32, h: i32, max_w: i32, max_h: i32) -> (i32, i32) {
    let (a, b, c, d) = (w as i64, h as i64, max_w as i64, max_h as i64);
    if w <= max_w && h <= max_h {
        (w, h)
    } else if a * d > b * c {
        (max_w, (b * c / a).max(1) as i32)
    } else {
        ((a * d / b).max(1) as i32, max_h)
    }
}

/// Phần giữa của ảnh iw x ih có đúng tỉ lệ w : h, để phủ kín không méo hình.
pub fn cover_of(iw: i32, ih: i32, w: i32, h: i32) -> Rect {
    let (a, b, c, d) = (iw as i64, ih as i64, w as i64, h as i64);
    let (cw, ch) = if a * d > b * c { ((b * c / d).max(1) as i32, ih) } else { (iw, (a * d / c).max(1) as i32) };
    rect((iw - cw) / 2, (ih - ch) / 2, cw, ch)
}

struct Span {
    from: i32,
    part: Vec<f32>,
}

fn spans(start: i32, size: i32, n: i32) -> Vec<Span> {
    let k = size as f64 / n as f64;
    let reach = k.max(1.0); // nửa bề rộng của bộ lọc tam giác
    (0..n)
        .map(|i| {
            let mid = (i as f64 + 0.5) * k - 0.5;
            let a = ((mid - reach) as i32).max(0);
            let b = ((mid + reach) as i32 + 1).min(size - 1);
            let mut part: Vec<f32> = (a..=b).map(|x| (1.0 - (x as f64 - mid).abs() / reach).max(0.0) as f32).collect();
            let sum: f32 = part.iter().sum();
            part.iter_mut().for_each(|p| *p /= sum);
            Span { from: start + a, part }
        })
        .collect()
}

/// Đổi cỡ phần src của ảnh: thu nhỏ thì lấy trung bình, phóng to thì nội suy.
pub fn resize(im: &Frame, src: Rect, w: i32, h: i32) -> Frame {
    let (across, down) = (spans(src.x, src.w, w), spans(src.y, src.h, h));
    let mut rows: BTreeMap<i32, Vec<f32>> = BTreeMap::new(); // các dòng nguồn đã đổi bề ngang, chỉ giữ dòng còn dùng
    let mut out = Frame::new(w, h);
    let wide = w as usize * 4;
    let mut line = vec![0f32; wide];
    for (y, s) in down.iter().enumerate() {
        rows = rows.split_off(&s.from);
        line.fill(0.0);
        for (j, v) in s.part.iter().enumerate() {
            let sy = s.from + j as i32;
            let row = rows.entry(sy).or_insert_with(|| {
                let p = &im.pix[sy as usize * im.w as usize * 4..][..im.w as usize * 4];
                let mut r = Vec::with_capacity(wide);
                for s in &across {
                    let mut c = [0f32; 4];
                    for (q, v) in p[s.from as usize * 4..].chunks_exact(4).zip(&s.part) {
                        for n in 0..4 {
                            c[n] += q[n] as f32 * v;
                        }
                    }
                    r.extend_from_slice(&c);
                }
                r
            });
            for (l, c) in line.iter_mut().zip(row.iter()) {
                *l += c * v;
            }
        }
        for (o, c) in out.pix[y * wide..].iter_mut().zip(&line) {
            *o = (c + 0.5) as u8;
        }
    }
    out
}

/// Đọc chiều ảnh mà điện thoại ghi trong JPEG (EXIF 0x0112), 1 là không xoay.
pub fn orientation(b: &[u8]) -> u16 {
    find_orientation(b).filter(|v| (1..=8).contains(v)).unwrap_or(1)
}

fn find_orientation(b: &[u8]) -> Option<u16> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    while *b.get(at)? == 0xFF && *b.get(at + 1)? != 0xDA {
        let size = u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]) as usize;
        let part = b.get(at + 4..at + 2 + size)?;
        if b[at + 1] == 0xE1 && part.starts_with(b"Exif\0\0") {
            return tiff_orientation(&part[6..]);
        }
        at += 2 + size;
    }
    None
}

fn tiff_orientation(t: &[u8]) -> Option<u16> {
    let big = *t.first()? == b'M';
    let u16_at = |at: usize| -> Option<u16> {
        let v = [*t.get(at)?, *t.get(at.checked_add(1)?)?];
        Some(if big { u16::from_be_bytes(v) } else { u16::from_le_bytes(v) })
    };
    let v: [u8; 4] = t.get(4..8)?.try_into().ok()?;
    let at = if big { u32::from_be_bytes(v) } else { u32::from_le_bytes(v) } as usize;
    for i in 0..u16_at(at)? as usize {
        let e = at + 2 + i * 12;
        t.get(e..e + 12)?;
        if u16_at(e)? == 0x0112 {
            return u16_at(e + 8);
        }
    }
    None
}

pub fn upright(im: Frame, way: u16) -> Frame {
    if way <= 1 {
        return im;
    }
    let (w, h) = (im.w, im.h);
    let mut out = if way >= 5 { Frame::new(h, w) } else { Frame::new(w, h) };
    let ow = out.w;
    for (i, o) in out.pix.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as i32 % ow, i as i32 / ow);
        let (sx, sy) = match way {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (y, h - 1 - x),
            7 => (w - 1 - y, h - 1 - x),
            _ => (w - 1 - y, x),
        };
        let at = (sy as usize * w as usize + sx as usize) * 4;
        o.copy_from_slice(&im.pix[at..at + 4]);
    }
    out
}
