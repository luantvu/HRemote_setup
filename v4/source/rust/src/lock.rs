//! Mở khóa máy đích từ xa. Chương trình thường không thấy và không gõ được vào màn hình
//! khóa, nên việc đó do một dịch vụ Windows nhỏ làm (win/lock.rs). Dịch vụ giữ mật khẩu
//! đã mã hóa và chỉ gõ nó vào màn hình khóa; không có lệnh nào đọc mật khẩu ra.

use crate::base::*;
use crate::client::Link;
use crate::http::{Req, Resp};
use crate::net::Body;
use crate::server::Server;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Lý do không thấy được màn hình, kèm câu nói cho người dùng.
pub fn locked(kind: Kind) -> Error {
    Error::of(
        kind,
        match kind {
            Kind::AdminAsks => "Máy đích đang hiện hộp thoại quản trị. Cần trả lời trực tiếp trên máy đó.",
            Kind::SignIn => "Máy đích đang ở màn hình của Windows, như lúc vừa khóa, vừa mở khóa hoặc sau Ctrl + Alt + Del. Đang thử lại.",
            Kind::Saver => "Máy đích đang chạy trình bảo vệ màn hình. HRemote đang tắt nó.",
            Kind::Away => "Tài khoản chạy HRemote không hiện trên màn hình máy đích, vì máy đã chuyển sang tài khoản khác hoặc phiên Remote Desktop đã ngắt. Cần đăng nhập lại tài khoản đó.",
            Kind::NoPicture => "Windows trên máy đích chưa cho chụp màn hình. Đang thử lại.",
            Kind::NoMonitor => "Máy đích đang không có màn hình nào. Màn hình có thể đang tắt hoặc chưa cắm.",
            Kind::NoService => "Máy đích đang khóa màn hình. Máy này chưa cài phần Mở khóa nên HRemote chưa tự nhập mật khẩu được. Trên máy đó, mở HRemote, vào Cài đặt, bấm Cài phần này rồi lưu mật khẩu.",
            _ => "Máy đích đang khóa màn hình và phần Mở khóa chưa trả lời. Đang thử lại.",
        },
    )
}

/// Phần Mở khóa trên máy này đang thế nào.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LockState {
    pub installed: bool,
    pub old: bool,    // dịch vụ của bản khác, cần cài lại
    pub saved: bool,  // đã lưu mật khẩu
    pub failed: bool, // lần gõ gần nhất không mở được, chờ lưu lại
}

/// Lỗi khi thao tác nhắm vào cửa sổ chạy bằng quyền quản trị.
pub fn admin_window(name: &str) -> Error {
    let name = if name.is_empty() { "Cửa sổ này" } else { name };
    err(format!("{name} đang chạy bằng quyền quản trị nên Windows chặn thao tác từ xa vào nó. Các cửa sổ khác vẫn điều khiển được."))
}

// Giá trị của FrameHead.lock khi đang thấy màn hình khóa: chưa lưu mật khẩu, đã lưu, hoặc
// đã lưu nhưng lần gõ trước không mở được máy.
pub const LOCK_ASK: &str = "ask";
pub const LOCK_SAVED: &str = "saved";
pub const LOCK_FAILED: &str = "failed";

impl LockState {
    pub fn shown(&self) -> &'static str {
        if !self.saved {
            LOCK_ASK
        } else if self.failed {
            LOCK_FAILED
        } else {
            LOCK_SAVED
        }
    }

    /// Lý do không tự mở khóa được, rỗng nếu được.
    pub fn cannot(&self, auto: bool) -> &'static str {
        if !self.installed {
            "phần Mở khóa chưa cài"
        } else if !self.saved && self.old {
            "phần Mở khóa chưa trả lời, cần cài lại"
        } else if !self.saved {
            "chưa lưu mật khẩu"
        } else if self.failed {
            "mật khẩu đã lưu không mở được máy ở lần trước, cần lưu lại"
        } else if !auto {
            "đang tắt mục Tự mở khóa"
        } else {
            ""
        }
    }
}

/// Lo việc khi nào mở khóa và khi nào khóa lại.
pub struct Unlocker {
    busy: Mutex<()>,
    pub m: Mutex<Ours>,
    pub again: Duration,
}

pub struct Ours {
    pub ours: bool, // HRemote đã mở khóa phiên này nên phải khóa lại khi xong
    noted: Instant,
}

impl Default for Unlocker {
    fn default() -> Self {
        Unlocker { busy: Mutex::new(()), m: Mutex::new(Ours { ours: false, noted: long_ago() }), again: secs(2) }
    }
}

const RELOCK_AFTER: Duration = Duration::from_secs(120);

impl Server {
    pub fn unlock(&self, who: &str, retry: bool) -> Res<()> {
        let Some(_busy) = self.unlocker.busy.try_lock() else {
            return Err(Error::of(Kind::UnlockBusy, "Đang mở khóa, hãy chờ một chút."));
        };
        if !self.desk.locked() {
            return Ok(());
        }
        let r = self.desk.unlock(retry);
        log!("mở khóa ({who}): {}", how(&r));
        if r.is_ok() {
            self.set_ours(&mut self.unlocker.m.lock(), true);
        }
        r
    }

    /// Chạy khi một trang hoặc cửa sổ điều khiển vừa mở. Tự mở khóa chỉ ở lúc này: nếu máy
    /// bị khóa trong khi đang xem thì có người chủ động khóa nó.
    pub fn greet(&self) {
        if !self.desk.locked() {
            return;
        }
        for n in 0.. {
            let why = self.desk.lock_state().cannot(self.settings.get().auto_unlock);
            if !why.is_empty() {
                log!("máy đang khóa, không tự mở: {why}");
                return;
            }
            // Sai mật khẩu thì lock_state báo failed và vòng sau dừng; các lỗi khác, như màn
            // hình chưa kịp bật dậy, thì thử lại khi vẫn còn người chờ.
            if self.unlock("tự động", false).is_ok() || n == 2 {
                return;
            }
            std::thread::sleep(self.unlocker.again);
            if self.watching() == 0 || !self.desk.locked() {
                return;
            }
        }
    }

    /// Gõ mật khẩu đã lưu thêm đúng một lần cho mỗi lần người dùng bấm nút.
    pub fn unlock_now(&self, _: &mut Req, w: &mut Resp) {
        match self.unlock("bấm nút", true) {
            Err(e) => w.conflict(&e),
            Ok(()) => w.no_content(),
        }
    }

    /// Ghi cả ra đĩa, để bản mới sau khi cập nhật vẫn nhớ phải khóa lại máy.
    pub fn set_ours(&self, m: &mut Ours, on: bool) {
        m.ours = on;
        m.noted = Instant::now();
        let mark = self.data_dir.join("relock");
        if !on {
            let _ = std::fs::remove_file(mark);
        } else if let Err(e) = std::fs::write(mark, b"") {
            log!("ghi dấu khóa lại máy: {e}");
        }
    }

    /// Chạy khi khởi động. Dấu được ghi lại mỗi phút, nên dấu cũ hơn vài phút là của lần
    /// chạy trước khi máy tắt.
    pub fn recall_ours(&self) {
        let mark = self.data_dir.join("relock");
        let Ok(st) = std::fs::metadata(&mark) else { return };
        if st.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d > secs(300)) {
            let _ = std::fs::remove_file(mark);
            return;
        }
        self.m.lock().last_seen = Instant::now(); // chờ người đang xem nối lại sau khi cập nhật
        self.set_ours(&mut self.unlocker.m.lock(), true);
    }

    /// Khóa lại máy mà HRemote đã mở, khi không còn ai xem và cũng không ai dùng chuột, bàn
    /// phím trong một lúc.
    pub fn relock(&self) {
        let mut m = self.unlocker.m.lock();
        if !m.ours {
            return;
        }
        if self.desk.locked() {
            return self.set_ours(&mut m, false);
        }
        if m.noted.elapsed() > secs(60) {
            self.set_ours(&mut m, true);
        }
        let seen = self.m.lock().last_seen.elapsed();
        if self.present.holding() || self.settings.get().no_relock || seen < RELOCK_AFTER || self.desk.idle() < RELOCK_AFTER {
            return;
        }
        log!("không còn ai điều khiển, khóa lại máy");
        self.set_ours(&mut m, false);
        self.desk.lock_screen();
    }
}

impl Link {
    pub fn unlock(&self, ctx: &Ctx) -> Res<()> {
        let mut r = self.send(&ctx.with_timeout(secs(55)), "POST", "/api/unlock", "", Body::None)?;
        if r.status != 204 {
            return Err(err(r.said()));
        }
        Ok(())
    }
}
