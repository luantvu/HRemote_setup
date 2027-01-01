//! Bộ nhớ tạm dùng chung giữa hai máy: chữ, ảnh, tệp.

use crate::base::*;
use crate::desktop::{Desktop, Frame};
use crate::files::{gather, Bundle, FILES_KIND};
use crate::http::{Req, Resp};
use crate::picture;
use crate::server::{device_key, Server, MAX_PHOTO};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const MAX_CLIP_TEXT: usize = 5 << 20;
const CLIP_WAIT: Duration = Duration::from_secs(25);
const CLIP_STEP: Duration = Duration::from_millis(200);

/// Nội dung đã chép: chữ, ảnh hoặc tệp.
#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub text: String,
    pub image: Option<Frame>,
    pub files: Vec<PathBuf>,    // đường dẫn trên máy này
    pub offer: Option<Bundle>,  // tệp đang chờ ở máy đích
    pub private: bool,          // ứng dụng dặn đừng ghi lại
    pub unknown: bool,          // có nội dung nhưng HRemote chưa chép được loại này
}

impl Clip {
    pub fn text(s: impl Into<String>) -> Clip {
        Clip { text: s.into(), ..Clip::default() }
    }
    pub fn image(f: Frame) -> Clip {
        Clip { image: Some(f), ..Clip::default() }
    }
    pub fn empty(&self) -> bool {
        self.text.is_empty() && self.image.is_none() && self.files.is_empty()
    }
}

pub fn parse_clip(kind: &str, b: Vec<u8>) -> Res<Clip> {
    if !kind.starts_with("image/") {
        let bad = || err("Đoạn chữ quá dài hoặc không đọc được");
        if b.len() > MAX_CLIP_TEXT || b.contains(&0) {
            return Err(bad());
        }
        return Ok(Clip::text(String::from_utf8(b).map_err(|_| bad())?));
    }
    match picture::look(&b) {
        Some((_, w, h)) if b.len() <= MAX_PHOTO && picture::fits(w, h, picture::MAX_PIXELS) => {}
        _ => return Err(err("Ảnh quá lớn hoặc không đọc được")),
    }
    let im = picture::open(&b).map_err(|_| err("Ảnh bị hỏng"))?;
    Ok(Clip::image(picture::to_frame(im)))
}

pub fn copy_clip(d: &dyn Desktop, v: &Clip) -> Res<()> {
    match &v.image {
        Some(f) => d.copy_image(f),
        None => d.copy_text(&v.text),
    }
}

impl Server {
    /// Trả lời khi có nội dung mới được chép trên máy này. Lần hỏi đầu (since=0) chỉ
    /// nhận số thứ tự, để thứ đã chép từ trước không tự bị gửi đi.
    pub fn wait_clipboard(&self, r: &mut Req, w: &mut Resp) {
        let mut since: u32 = r.q("since").parse().unwrap_or(0);
        let start = Instant::now();
        loop {
            let seq = {
                let _turn = self.clip_turn.lock();
                self.desk.clip_seq()
            };
            if since != 0 && since != seq {
                let own = {
                    let m = self.m.lock();
                    m.clip_by == device_key(r) && m.clip_at == seq
                };
                if own {
                    since = seq; // chính thiết bị này vừa chép sang, đừng gửi ngược lại
                    continue;
                }
                let got = self.desk.read_clip();
                if let Err(e) = &got {
                    log!("đọc bộ nhớ tạm: {e}");
                }
                w.set("X-HRemote-Clip", seq.to_string());
                let files = !r.q("files").is_empty();
                let bad = got.is_err();
                let v = got.unwrap_or_default();
                if files && v.unknown {
                    w.json(&Bundle { error: "Loại nội dung vừa chép ở máy kia chưa chép qua lại được".into(), ..Bundle::default() });
                    w.set("Content-Type", FILES_KIND);
                } else if bad || v.empty() || !v.files.is_empty() && !files {
                    w.no_content();
                } else if !v.files.is_empty() {
                    let b = match gather(&r.ctx, &v.files) {
                        Ok(b) => b,
                        Err((mut b, e)) => {
                            b.error = e.text;
                            b
                        }
                    };
                    w.json(&b);
                    w.set("Content-Type", FILES_KIND);
                } else if let Some(f) = &v.image {
                    w.bytes("image/png", &picture::png_of(f));
                } else {
                    w.text(&v.text);
                }
                return;
            }
            if since == 0 || start.elapsed() > CLIP_WAIT {
                w.set("X-HRemote-Clip", seq.to_string());
                return w.no_content();
            }
            if r.ctx.sleep(CLIP_STEP) {
                return;
            }
        }
    }

    pub fn set_clipboard(&self, r: &mut Req, w: &mut Resp) {
        let kind = r.header("Content-Type").to_string();
        let v = match r.read_all(MAX_PHOTO).map_err(|_| err("Không nhận được đủ nội dung đã chép")).and_then(|b| parse_clip(&kind, b)) {
            Ok(v) => v,
            Err(e) => return w.error(400, &e.text),
        };
        if v.empty() {
            return w.error(400, "Không có gì để chép");
        }
        let _turn = self.clip_turn.lock();
        if let Err(e) = copy_clip(&*self.desk, &v) {
            return w.conflict(&e);
        }
        w.set("X-HRemote-Clip", self.claim_clip(r).to_string());
        w.no_content();
    }
}

/// Đọc ảnh dạng DIB 24 hoặc 32 bit của Windows. Dạng khác trả về None.
pub fn dib_frame(b: &[u8]) -> Option<Frame> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let head = u32_at(0)? as usize;
    let w = u32_at(4)? as i32;
    let h = u32_at(8)? as i32;
    let bits = u16::from_le_bytes(b.get(14..16)?.try_into().ok()?) as usize;
    let packing = u32_at(16)?;
    let used = u32_at(32)? as usize;
    u32_at(36)?;
    let top_down = h < 0;
    let h = h.checked_abs()?;
    if !(40..=200).contains(&head) || w < 1 || h < 1 || w as i64 * h as i64 > picture::MAX_PIXELS || (bits != 24 && bits != 32) || used > 256 {
        return None;
    }
    let mut at = head + used * 4;
    match packing {
        0 => {}
        3 => {
            // chỉ nhận thứ tự màu thông thường B, G, R
            if bits != 32 || u32_at(40)? != 0xFF0000 || u32_at(44)? != 0xFF00 || u32_at(48)? != 0xFF {
                return None;
            }
            if head == 40 {
                at += 12;
            }
        }
        _ => return None,
    }
    let n = bits / 8;
    let (wu, hu) = (w as usize, h as usize);
    let stride = (wu * n + 3) & !3;
    let body = b.get(at..at + stride * hu)?;
    let mut f = Frame::new(w, h);
    for (y, dst) in f.pix.chunks_exact_mut(wu * 4).enumerate() {
        let row = if top_down { y } else { hu - 1 - y };
        let src = &body[row * stride..];
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(n)) {
            d.copy_from_slice(&[s[0], s[1], s[2], 255]);
        }
    }
    Some(f)
}
