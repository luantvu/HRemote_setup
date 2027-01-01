//! Nhập bằng giọng nói: điện thoại ghi âm, máy này gửi đoạn ghi tới Gemini Transcribe của
//! Google rồi trả chữ về cho bàn phím trên điện thoại gõ. Khóa của Google nằm trên máy này,
//! mã hóa bằng tài khoản Windows, và không lệnh nào đọc nó ra. Đoạn ghi và chữ không được
//! lưu, cũng không vào nhật ký.

use crate::base::*;
use crate::http::{Limited, Multipart, Req, Resp};
use crate::net::{Body, Client};
use crate::server::Server;
use base64::prelude::*;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const MODEL: &str = "gemini-transcribe-1";
pub const MAX_VOICE: usize = 14 << 20; // Google nhận tối đa 20 MB sau khi đổi sang base64
const MAX_SOURCE: usize = 60 << 10; // chữ đang sửa; Google nhận tối đa 64 KiB
const MAX_WORDS: usize = 200;

fn bad_key() -> Error {
    err("Google không nhận khóa này. Hãy chép lại khóa trong Google AI Studio.")
}

fn no_net() -> Error {
    err("Máy đích chưa kết nối được tới Google. Hãy thử lại.")
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceFile {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String, // đã mã hóa bằng protect, dạng base64
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
}

pub struct Voice {
    path: PathBuf,
    pub base: String, // địa chỉ của Google; kiểm thử thay bằng máy giả
    http: Client,
    v: Mutex<VoiceFile>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Heard {
    status: String,
    steps: Vec<Step>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Step {
    #[serde(rename = "type")]
    kind: String,
    content: Vec<Said>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Said {
    #[serde(rename = "type")]
    kind: String,
    text: String,
}

impl Voice {
    pub fn load(dir: &Path) -> Voice {
        let path = dir.join("voice.json");
        let v = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
                log!("tệp voice.json bị hỏng, cần nhập lại khóa Google");
                VoiceFile::default()
            }),
            Err(_) => VoiceFile::default(),
        };
        // Khóa đi trong tiêu đề, nên không theo địa chỉ chuyển hướng nào.
        let mut http = Client::limit(secs(120));
        http.follow = false;
        Voice { path, base: "https://generativelanguage.googleapis.com/v1beta/".into(), http, v: Mutex::new(v) }
    }

    pub fn get(&self) -> VoiceFile {
        self.v.lock().clone()
    }

    fn change(&self, f: impl FnOnce(&mut VoiceFile)) -> Res<()> {
        let mut v = self.v.lock();
        let mut next = v.clone();
        f(&mut next);
        write_whole(&self.path, &serde_json::to_vec_pretty(&next)?)?;
        *v = next;
        Ok(())
    }

    pub fn key(&self) -> Res<String> {
        let enc = self.get().key;
        if enc.is_empty() {
            return Err(err("Chưa có khóa Google. Mở Thêm, Tùy chỉnh, Nhập bằng giọng nói để cài."));
        }
        let b = BASE64_STANDARD.decode(enc).map_err(|e| err(e.to_string())).and_then(|b| crate::sys::unprotect(&b));
        b.map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| {
            log!("mở khóa Google đã lưu: {e}");
            err("Không mở được khóa Google đã lưu trên máy đích. Hãy nhập lại khóa.")
        })
    }

    /// Gửi một yêu cầu tới Google và đổi lỗi thành câu người dùng hiểu được.
    fn ask<T: serde::de::DeserializeOwned>(&self, ctx: &Ctx, key: &str, method: &str, path: &str, body: Body) -> Res<T> {
        let head = [("x-goog-api-key", key), ("Content-Type", "application/json")];
        let mut r = self.http.send(ctx, method, &format!("{}{path}", self.base), &head, body).map_err(|e| {
            if !ctx.done() {
                log!("gọi Google: {e}");
            }
            no_net()
        })?;
        let b = r.read_max(4 << 20).map_err(|_| no_net())?;
        if r.status == 200 {
            return crate::http::read_json(&b).map_err(|e| {
                log!("đọc trả lời của Google: {e}");
                err("Google trả lời không đúng dạng. Hãy thử lại.")
            });
        }
        let why = google_error(&b);
        log!("Google từ chối: {} {why}", r.status);
        Err(if memchr::memmem::find(&b, b"API_KEY_INVALID").is_some() || r.status == 401 {
            bad_key()
        } else if r.status == 429 {
            err("Đã hết lượt dùng Google lúc này. Chờ một phút rồi thử lại; nếu vẫn báo vậy thì gói miễn phí của hôm nay đã hết.")
        } else if r.status >= 500 {
            err("Dịch vụ của Google đang trục trặc. Hãy thử lại sau ít phút.")
        } else if why.is_empty() {
            err("Google từ chối yêu cầu này.")
        } else {
            err(format!("Google từ chối: {why}"))
        })
    }

    /// Đổi đoạn ghi thành chữ. Chế độ smart của Google bỏ tiếng ậm ừ, hiểu câu tự đính chính
    /// và thêm dấu câu. Có source thì đoạn ghi là lời dặn sửa, và chữ trả về là cả đoạn sau
    /// khi sửa.
    pub fn write(&self, ctx: &Ctx, audio: &[u8], mime: &str, source: &str) -> Res<String> {
        let key = self.key()?;
        let mut mode = json!({ "type": "smart" });
        if !source.is_empty() {
            mode["source_text"] = source.into();
        }
        let mut speech = json!({ "language_codes": ["vi-VN", "en-US"], "mode": mode });
        let words = self.get().words;
        if !words.is_empty() {
            speech["custom_vocabulary"] = json!(words);
        }
        let body = json!({
            "model": MODEL,
            "store": false, // mặc định của Google là giữ lại, nên luôn ghi rõ false
            "input": [{ "type": "audio", "data": BASE64_STANDARD.encode(audio), "mime_type": mime }],
            "generation_config": { "transcription_config": speech },
        })
        .to_string();
        let got: Heard = self.ask(ctx, &key, "POST", "interactions", Body::Bytes(body.as_bytes()))?;
        if !got.status.is_empty() && got.status != "completed" {
            log!("Google chưa làm xong: {}", got.status);
            return Err(err("Google chưa nhận xong đoạn đọc này. Hãy thử lại."));
        }
        let text: String =
            got.steps.iter().filter(|s| s.kind == "model_output").flat_map(|s| &s.content).filter(|c| c.kind == "text").map(|c| c.text.as_str()).collect();
        let out = text.replace("\r\n", "\n").trim().to_string();
        if out.is_empty() && source.is_empty() {
            return Err(err("Google không nghe ra chữ nào. Hãy nói gần micro hơn."));
        }
        Ok(out)
    }
}

/// Câu báo lỗi; Google gửi một đối tượng hoặc một mảng có một đối tượng.
pub fn google_error(b: &[u8]) -> String {
    let v: serde_json::Value = serde_json::from_slice(b).unwrap_or_default();
    let v = if v.is_array() { &v[0] } else { &v };
    v["error"]["message"].as_str().unwrap_or("").chars().take(300).collect()
}

pub fn clean_words(list: &[String]) -> Res<Vec<String>> {
    let mut out: Vec<String> = vec![];
    for x in list {
        let x = squeeze(x);
        if x.is_empty() || out.contains(&x) {
            continue;
        }
        if x.chars().count() > 80 {
            return Err(err("Mỗi từ hay dùng tối đa 80 chữ cái"));
        }
        out.push(x);
    }
    if out.len() > MAX_WORDS {
        return Err(err("Chỉ lưu được tối đa 200 từ hay dùng"));
    }
    Ok(out)
}

impl Server {
    pub fn voice_state(&self, _: &mut Req, w: &mut Resp) {
        let v = self.voice.get();
        w.json(&json!({ "ready": !v.key.is_empty(), "words": v.words }));
    }

    /// Lưu khóa và danh sách từ. Khóa mới được hỏi thử Google trước khi lưu.
    pub fn setup_voice(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            key: String,
            words: Option<Vec<String>>,
            forget: bool,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let words = match i.words.as_deref().map(clean_words).transpose() {
            Ok(x) => x,
            Err(e) => return w.conflict(&e),
        };
        let mut enc = None;
        let key = i.key.trim();
        if !key.is_empty() && !i.forget {
            if key.len() > 300 || !key.bytes().all(|c| c.is_ascii_graphic()) {
                return w.conflict(&bad_key());
            }
            if let Err(e) = self.voice.ask::<serde_json::Value>(&r.ctx, key, "GET", &format!("models/{MODEL}"), Body::None) {
                return w.conflict(&e);
            }
            match crate::sys::protect(key.as_bytes()) {
                Ok(b) => enc = Some(BASE64_STANDARD.encode(b)),
                Err(e) => return w.fail("mã hóa khóa Google", &e),
            }
        }
        let done = self.voice.change(|v| {
            if let Some(x) = words {
                v.words = x;
            }
            if i.forget {
                v.key.clear();
            } else if let Some(k) = enc {
                v.key = k;
            }
        });
        match done {
            Err(e) => w.fail("lưu cài đặt giọng nói", &e),
            Ok(()) => self.voice_state(r, w),
        }
    }

    /// Nhận một đoạn ghi (phần "audio") và, khi sửa câu, chữ đang có (phần "source").
    pub fn hear(&self, r: &mut Req, w: &mut Resp) {
        const SPARE: usize = 1 << 20;
        let long = "Đoạn đọc quá dài. Hãy chia thành đoạn ngắn hơn.";
        let kind = r.header("Content-Type").to_string();
        let (mut audio, mut mime, mut source) = (None, String::new(), Some(String::new()));
        let done = (|| -> Res<()> {
            let body = Limited::new(&mut *r, (MAX_VOICE + MAX_SOURCE + SPARE) as u64);
            let mut parts = Multipart::new(&kind, body).ok_or_else(|| err("không phải multipart"))?;
            while let Some(p) = parts.next_part()? {
                let mut b = vec![];
                parts.read_to_end(&mut b)?;
                if p.name == "audio" && !p.file.is_empty() && audio.is_none() {
                    mime = p.kind;
                    audio = Some(b);
                } else if p.name == "source" {
                    source = String::from_utf8(b).ok();
                }
            }
            Ok(())
        })();
        match done {
            Err(e) if e.kind == Kind::TooBig => return w.error(413, long),
            Err(_) => return w.error(400, "Đoạn đọc chưa tới đủ. Hãy thử lại."),
            Ok(()) => {}
        }
        let Some(audio) = audio else { return w.error(400, "Thiếu đoạn đọc") };
        let source = match source {
            Some(s) if !audio.is_empty() && matches!(mime.as_str(), "audio/wav" | "audio/m4a" | "audio/webm") => s,
            _ => return w.error(400, "Đoạn đọc không hợp lệ"),
        };
        if audio.len() > MAX_VOICE || source.len() > MAX_SOURCE {
            return w.error(413, long);
        }
        let from = Instant::now();
        match self.voice.write(&r.ctx, &audio, &mime, &source) {
            Err(e) => w.conflict(&e),
            Ok(text) => {
                log!("giọng nói: {} KB, sửa câu {}, Google trả lời sau {:.1} giây", audio.len() >> 10, !source.is_empty(), from.elapsed().as_secs_f64());
                w.json(&json!({ "text": text }));
            }
        }
    }
}
