//! Đọc và ghi ảnh JPEG, PNG.

use crate::base::*;
use crate::desktop::Frame;
use image::{DynamicImage, ImageFormat, ImageReader};
use std::io::Cursor;

pub const MAX_PIXELS: i64 = 40_000_000;

/// Loại và cỡ của ảnh, chưa giải nén. Chỉ nhận JPEG và PNG.
pub fn look(b: &[u8]) -> Option<(ImageFormat, u32, u32)> {
    let kind = image::guess_format(b).ok().filter(|k| matches!(k, ImageFormat::Jpeg | ImageFormat::Png))?;
    let (w, h) = ImageReader::with_format(Cursor::new(b), kind).into_dimensions().ok()?;
    Some((kind, w, h))
}

pub fn fits(w: u32, h: u32, max: i64) -> bool {
    w > 0 && h > 0 && w as i64 * h as i64 <= max
}

pub fn open(b: &[u8]) -> Res<DynamicImage> {
    let (kind, ..) = look(b).ok_or_else(|| err("không phải JPEG hoặc PNG"))?;
    let mut r = ImageReader::with_format(Cursor::new(b), kind);
    r.no_limits(); // cỡ đã được kiểm trước
    r.decode().map_err(|e| err(e.to_string()))
}

/// Đổi ảnh ra dạng của màn hình, đặt trên nền trắng nếu trong suốt.
pub fn to_frame(im: DynamicImage) -> Frame {
    let im = im.into_rgba8();
    let (w, h) = im.dimensions();
    let mut pix = im.into_raw();
    for p in pix.chunks_exact_mut(4) {
        let a = p[3] as u32;
        let on = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        let (r, g, b) = (on(p[0]), on(p[1]), on(p[2]));
        p.copy_from_slice(&[b, g, r, 255]);
    }
    Frame { w: w as i32, h: h as i32, pix }
}

pub fn png_of(f: &Frame) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(f.pix.len() / 4 * 3);
    for p in f.pix.chunks_exact(4) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    write_png(&rgb, f.w as u32, f.h as u32, png::ColorType::Rgb)
}

pub fn write_png(b: &[u8], w: u32, h: u32, color: png::ColorType) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(color);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let done = e.write_header().and_then(|mut w| w.write_image_data(b));
    if let Err(e) = done {
        crate::log!("nén PNG: {e}");
        return vec![];
    }
    out
}

/// Số thành phần màu trong JPEG: 1 xám, 3 màu, 4 CMYK.
pub fn jpeg_parts(b: &[u8]) -> u8 {
    let mut at = 2;
    while at + 9 < b.len() && b[at] == 0xFF {
        let m = b[at + 1];
        if m == 0xFF {
            at += 1;
            continue;
        }
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            return b[at + 9];
        }
        if matches!(m, 0x01 | 0xD0..=0xD8) {
            at += 2;
            continue;
        }
        at += 2 + u16::from_be_bytes([b[at + 2], b[at + 3]]) as usize;
    }
    3
}
