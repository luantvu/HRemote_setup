//! Đổi độ phân giải của máy đích từ xa. Người điều khiển có thể không ngồi cạnh máy đó,
//! nên cỡ mới chỉ được giữ khi họ bấm giữ; không thì tự quay về.

use crate::base::*;
use crate::client::Link;
use crate::http::{Req, Resp};
use crate::net::Body;
use crate::server::Server;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

pub const MODE_TRIAL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenMode {
    pub w: i32,
    pub h: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub best: bool, // cỡ gốc của màn hình
}

pub const fn mode(w: i32, h: i32) -> ScreenMode {
    ScreenMode { w, h, best: false }
}

impl ScreenMode {
    pub fn same(&self, o: &ScreenMode) -> bool {
        self.w == o.w && self.h == o.h
    }
}

impl fmt::Display for ScreenMode {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} × {}", self.w, self.h)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenModes {
    pub now: ScreenMode,
    pub list: Vec<ScreenMode>,
}

type Act = Box<dyn Fn() -> Res<()> + Send + Sync>;

/// Một lần đổi đã có hiệu lực nhưng chưa được lưu.
pub struct ModeChange {
    pub keep: Act,
    pub undo: Act,
}

const COMMON: [ScreenMode; 26] = [
    mode(3840, 2160), mode(3440, 1440), mode(2880, 1800), mode(2560, 1600), mode(2560, 1440), mode(2560, 1080),
    mode(1920, 1200), mode(1920, 1080), mode(1680, 1050), mode(1600, 900), mode(1440, 900),
    mode(1366, 768), mode(1280, 800), mode(1280, 720), mode(1024, 768),
    // Tỉ lệ 3:2 và 4:3, hợp với iPad.
    mode(2736, 1824), mode(2400, 1600), mode(2256, 1504), mode(2160, 1440), mode(1920, 1280),
    mode(2048, 1536), mode(1920, 1440), mode(1600, 1200), mode(1440, 1080), mode(1400, 1050), mode(1280, 960),
];

/// Giữ các cỡ phổ biến trong những cỡ màn hình nhận được, cộng cỡ gốc và cỡ đang dùng,
/// lớn trước nhỏ sau.
pub fn pick_modes(all: &[ScreenMode], now: ScreenMode, best: ScreenMode) -> ScreenModes {
    let mut out = ScreenModes { now: mode(now.w, now.h), list: vec![] };
    for m in all {
        let m = ScreenMode { best: best.w > 0 && m.same(&best), ..*m };
        let common = COMMON.iter().any(|c| c.same(&m) || c.w == m.h && c.h == m.w);
        if (common || m.best || m.same(&now)) && !out.list.iter().any(|x| x.same(&m)) {
            out.list.push(m);
        }
    }
    out.list.sort_by_key(|m| std::cmp::Reverse((m.w * m.h, m.w)));
    out
}

#[derive(Default)]
struct Trial {
    now: Option<ModeChange>,
    turn: u64,
}

#[derive(Default, Clone)]
pub struct ModeTrials(Arc<Mutex<Trial>>);

impl Trial {
    fn end(&mut self, keep: bool) -> Res<()> {
        let Some(c) = self.now.take() else { return Ok(()) };
        let r = if keep { (c.keep)() } else { (c.undo)() };
        if let Err(e) = &r {
            log!("đổi độ phân giải: {e}");
        }
        r
    }
}

impl ModeTrials {
    pub fn start(&self, apply: impl FnOnce() -> Res<ModeChange>, wait: Duration) -> Res<()> {
        let mut t = self.0.lock();
        let _ = t.end(false);
        t.now = Some(apply()?);
        t.turn += 1;
        let (turn, me) = (t.turn, self.0.clone());
        go("thử độ phân giải", move || {
            std::thread::sleep(wait);
            let mut t = me.lock();
            if t.turn == turn && t.now.is_some() {
                log!("không ai bấm giữ, quay về độ phân giải cũ");
                let _ = t.end(false);
            }
        });
        Ok(())
    }

    pub fn finish(&self, keep: bool) -> Res<()> {
        let mut t = self.0.lock();
        if t.now.is_none() && keep {
            return Err(err("Đã hết giờ chờ nên máy đó đã quay về cỡ cũ."));
        }
        t.end(keep)
    }
}

impl Server {
    pub fn show_modes(&self, r: &mut Req, w: &mut Resp) {
        match self.desk.modes(r.q("mon").parse().unwrap_or(0)) {
            Err(e) => w.conflict(&e),
            Ok(m) => w.json(&m),
        }
    }

    pub fn set_mode(&self, r: &mut Req, w: &mut Resp) {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct In {
            #[serde(rename = "do")]
            act: String, // try, keep, undo
            mon: i32,
            w: i32,
            h: i32,
        }
        let Some(i) = r.json::<In>(w) else { return };
        let done = match i.act.as_str() {
            "try" => {
                let want = mode(i.w, i.h);
                let done = self.desk.modes(i.mon).and_then(|have| {
                    if !have.list.iter().any(|m| m.same(&want)) {
                        return Err(err("Màn hình đó không nhận cỡ này."));
                    }
                    self.trials.start(|| self.desk.set_mode(i.mon, want), MODE_TRIAL)
                });
                log!("đổi độ phân giải màn {} thành {want}: {}", i.mon, how(&done));
                done
            }
            "keep" | "undo" => self.trials.finish(i.act == "keep"),
            _ => return w.error(400, "Lệnh không đúng"),
        };
        match done {
            Err(e) => w.conflict(&e),
            Ok(()) => w.no_content(),
        }
    }
}

impl Link {
    pub fn modes(&self, ctx: &Ctx, mon: i32) -> Res<ScreenModes> {
        let mut r = self.send(&ctx.with_timeout(secs(15)), "GET", &format!("/api/display?mon={mon}"), "", Body::None)?;
        match r.status {
            200 => r.json(1 << 16),
            404 => Err(Error::of(Kind::OldDisplay, "Máy kia cần HRemote 2.16 trở lên để đổi độ phân giải.")),
            _ => Err(err(r.said())),
        }
    }

    pub fn set_mode(&self, ctx: &Ctx, act: &str, mon: i32, m: ScreenMode) -> Res<()> {
        let b = serde_json::json!({ "do": act, "mon": mon, "w": m.w, "h": m.h }).to_string();
        let mut r = self.send(&ctx.with_timeout(secs(15)), "POST", "/api/display", "application/json", Body::Bytes(b.as_bytes()))?;
        if r.status != 204 {
            return Err(err(r.said()));
        }
        Ok(())
    }
}
