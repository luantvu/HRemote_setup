//! Vẽ hình nền của máy chiếu; khung xem trước trong cửa sổ HRemote cũng dùng phần này.

use super::skin::*;
use crate::desktop::{rect, Frame};
use crate::present::art::{cover_of, load_art, resize};
use crate::present::Backdrop;
use chrono::{DateTime, Datelike, Local};
use std::path::Path;
use windows_sys::Win32::Graphics::Gdi::DeleteObject;

/// Giữ ảnh đã đổi đúng cỡ, để mỗi phút vẽ lại đồng hồ không phải đọc tệp ảnh lần nữa.
#[derive(Default)]
pub struct BackdropArt {
    image: ScaledArt,
    pub logo: ScaledArt,
}

#[derive(Default)]
pub struct ScaledArt {
    key: (String, i32, i32, bool),
    pub im: Option<Frame>,
}

impl ScaledArt {
    /// Ảnh đã đổi cỡ; cover là phủ kín khung, không thì thu vừa khung.
    fn at(&mut self, path: &str, w: i32, h: i32, cover: bool) -> Option<&Frame> {
        let key = (path.to_string(), w, h, cover);
        if self.key != key {
            self.im = None;
            self.key = key;
            if !path.is_empty() {
                match load_art(Path::new(path)) {
                    Err(e) => log!("trình chiếu: đọc ảnh: {e}"),
                    Ok(im) => {
                        let part = |a: i32, b: i32, c: i32| (a as i64 * b as i64 / c.max(1) as i64) as i32;
                        self.im = Some(if cover {
                            resize(&im, cover_of(im.w, im.h, w, h), w, h)
                        } else {
                            let (mut fw, mut fh) = (part(h, im.w, im.h), h);
                            if fw > w {
                                (fw, fh) = (w, part(w, im.h, im.w));
                            }
                            resize(&im, rect(0, 0, im.w, im.h), fw.max(1), fh.max(1))
                        });
                    }
                }
            }
        }
        self.im.as_ref()
    }
}

const WEEKDAYS: [&str; 7] = ["Chủ nhật", "Thứ Hai", "Thứ Ba", "Thứ Tư", "Thứ Năm", "Thứ Sáu", "Thứ Bảy"];

/// Vẽ ảnh, veil là phần tối phủ lên để chữ dễ đọc.
fn art(s: &mut Surface, im: &Frame, x: i32, y: i32, veil: u32) {
    let (w, h) = (s.w, s.h);
    let pix = s.pix();
    for j in (-y).max(0)..im.h.min(h - y) {
        for i in (-x).max(0)..im.w.min(w - x) {
            let q = &im.pix[((j * im.w + i) * 4) as usize..][..4];
            let p = &mut pix[((y + j) * w + x + i) as usize];
            let (under, keep) = (*p, 255 - q[3] as u32);
            let mix = |c: usize, shift: u32| ((q[c] as u32 + (under >> shift & 0xFF) * keep / 255) * (255 - veil) / 255).min(255) << shift;
            *p = mix(2, 16) | mix(1, 8) | mix(0, 0);
        }
    }
}

/// Viết một dòng, thu nhỏ chữ cho vừa bề ngang; quá dài thì có dấu ba chấm.
#[allow(clippy::too_many_arguments)]
fn line(s: &mut Surface, t: &str, x: i32, y: i32, w: i32, size: i32, weight: i32, c: u32, align: u32) {
    let font = |size: i32| make_font(size.max(5), weight);
    let drop_font = |f: Font| unsafe { DeleteObject(f as *mut _) };
    let mut f = font(size);
    let wide = s.width(t, f);
    if wide > w {
        drop_font(f);
        f = font((size * w / wide).max(size / 2));
    }
    s.text(t, rect(x, y, w, size * 3 / 2), f, c, align);
    drop_font(f);
}

impl BackdropArt {
    /// Vẽ hình nền theo cỡ của s, nên khung xem trước và máy chiếu giống hệt nhau.
    pub fn draw(&mut self, s: &mut Surface, look: &Backdrop, now: DateTime<Local>) {
        let (w, h) = (s.w, s.h);
        if look.plain() {
            if let Some(im) = self.image.at(&look.image, w, h, false) {
                return art(s, im, (w - im.w) / 2, (h - im.h) / 2, 0);
            }
        }
        let mut soft = SOFT;
        if let Some(im) = self.image.at(&look.image, w, h, true) {
            art(s, im, 0, 0, 115);
            soft = 0xE2E8E5;
        }
        let unit = h.min(w * 9 / 16); // màn hình dọc hoặc 4:3 thì chữ nhỏ lại theo bề ngang
        let edge = unit * 7 / 100;
        let (mut at, high) = (edge, unit * 11 / 100);
        if !look.logo.is_empty() {
            if let Some(im) = self.logo.at(&look.logo, w / 3, high, false) {
                art(s, im, at, edge + (high - im.h) / 2, 0);
                at += im.w + edge / 2;
            }
        }
        if !look.org.is_empty() {
            let size = unit * 42 / 1000;
            line(s, &look.org, at, edge + (high - size * 3 / 2) / 2, w - at - edge, size, 600, INK, LEFT);
        }
        let (big, small) = (unit * 105 / 1000, unit * 56 / 1000);
        let mut top = (h - big * 3 / 2) / 2;
        if !look.meeting.is_empty() {
            top -= small * 3 / 4;
            line(s, &look.meeting, edge, top + big * 3 / 2 + small / 4, w - 2 * edge, small, 400, soft, CENTER);
        }
        line(s, look.title(), edge, top, w - 2 * edge, big, 600, INK, CENTER);
        if !look.no_clock {
            let (clock, date) = (unit * 70 / 1000, unit * 30 / 1000);
            let y = h - edge - clock * 3 / 2;
            line(s, &now.format("%H:%M").to_string(), w / 2, y, w / 2 - edge, clock, 600, INK, RIGHT);
            let day = format!("{}, {}", WEEKDAYS[now.weekday().num_days_from_sunday() as usize], now.format("%d/%m/%Y"));
            line(s, &day, edge, y + (clock * 3 / 2 - date * 3 / 2) / 2, w / 2 - edge, date, 400, soft, LEFT);
        }
    }
}
