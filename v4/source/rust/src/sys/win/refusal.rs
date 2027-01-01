//! Vì sao Windows không cho thấy màn hình hoặc không nhận thao tác. Nhiều nguyên nhân cho
//! cùng một mã lỗi, nên phải hỏi thêm mới nói đúng cho người dùng.

use super::lock::{session_info, session_locked, CURRENT_SESSION};
use super::os::*;
use crate::base::*;
use crate::lock::{admin_window, locked};
use parking_lot::Mutex;
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Những dấu hiệu Windows cho biết khi màn hình làm việc không ở trước.
pub struct Clues {
    pub desktop: String, // tên màn hình đang nhận phím, rỗng nếu không mở được
    pub away: bool,      // phiên này không hiện trên màn hình nào
    pub consent: bool,   // hộp thoại quản trị đang mở trong phiên này
}

impl Clues {
    pub fn reason(&self) -> Kind {
        if self.away {
            Kind::Away
        } else if self.desktop.eq_ignore_ascii_case("Screen-saver") {
            Kind::Saver
        } else if self.consent {
            Kind::AdminAsks
        } else {
            Kind::SignIn
        }
    }
}

static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Tìm lý do màn hình làm việc không ở trước, và ghi nhật ký khi đổi.
pub fn why_hidden(desktop: &str, code: u32) -> Error {
    let s = Clues { desktop: desktop.into(), away: session_away(), consent: running_here("consent.exe") };
    let why = s.reason();
    if why == Kind::Saver {
        close_saver();
    }
    let text = format!(
        "màn hình {desktop:?}, lỗi {code}, phiên khóa {}, phiên không hiện {}, hộp thoại quản trị {}",
        session_locked(CURRENT_SESSION),
        s.away,
        s.consent
    );
    let mut m = LAST.lock();
    if m.as_ref().is_none_or(|(t, at)| *t != text || at.elapsed() > secs(60)) {
        log!("không thấy màn hình làm việc: {text}");
    }
    *m = Some((text, Instant::now()));
    locked(why)
}

/// true khi người dùng khác đang dùng màn hình, hoặc phiên Remote Desktop đã ngắt.
fn session_away() -> bool {
    session_info(CURRENT_SESSION, WTSConnectState).is_some_and(|b| b.len() >= 4 && b[..4] != WTSActive.to_le_bytes())
}

/// Chương trình có tên exe đang chạy trong phiên này không.
fn running_here(exe: &str) -> bool {
    let mut mine = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut mine) } == 0 {
        return false;
    }
    processes().unwrap_or_default().iter().any(|(name, pid)| {
        let mut its = 0;
        name.eq_ignore_ascii_case(exe) && (unsafe { ProcessIdToSessionId(*pid, &mut its) } == 0 || its == mine)
    })
}

/// Tắt trình bảo vệ màn hình đang chạy trên màn hình riêng của nó. Nếu nó có mật khẩu thì
/// Windows khóa máy, và phần Mở khóa lo tiếp.
fn close_saver() {
    unsafe {
        let h = OpenDesktopW(wide("Screen-saver").as_ptr(), 0, 0, DESKTOP_READOBJECTS | DESKTOP_ENUMERATE | DESKTOP_WRITEOBJECTS);
        if h.is_null() {
            return;
        }
        each_window_on(h, |w| {
            post(w, WM_CLOSE, 0, 0);
            true
        });
        CloseDesktop(h);
    }
}

/// Giải thích vì sao SendInput không nhận thao tác. Windows chặn thao tác giả lập khi cửa
/// sổ nhận nó chạy bằng quyền cao hơn HRemote.
pub fn refused(by_mouse: bool, code: u32) -> Error {
    let mut list = vec![front()];
    if by_mouse {
        let (x, y) = cursor();
        list.insert(0, unsafe { WindowFromPoint(POINT { x, y }) } as Wnd);
    }
    for w in list {
        let (name, higher) = higher_owner(w);
        if higher {
            log!("Windows chặn thao tác vào cửa sổ quyền quản trị của {name}");
            return admin_window(&name);
        }
    }
    log!("Windows không nhận thao tác: {}", win_err(code));
    err("Windows chưa nhận thao tác vừa rồi. Hãy thử lại.")
}

/// Báo lỗi khi cửa sổ sắp nhận thao tác chạy bằng quyền cao hơn HRemote.
pub fn above(by_mouse: bool) -> Res<()> {
    let w = if by_mouse {
        let (x, y) = cursor();
        unsafe { WindowFromPoint(POINT { x, y }) as Wnd }
    } else {
        front()
    };
    match higher_owner(w) {
        (name, true) => Err(admin_window(&name)),
        _ => Ok(()),
    }
}

fn elevated(token: HANDLE) -> bool {
    let (mut e, mut n) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
    unsafe { GetTokenInformation(token, TokenElevation, &mut e as *mut _ as *mut _, size_of::<TOKEN_ELEVATION>() as u32, &mut n) != 0 && e.TokenIsElevated != 0 }
}

/// Tên chương trình của cửa sổ, và nó có quyền cao hơn HRemote không.
pub fn higher_owner(w: Wnd) -> (String, bool) {
    let mut pid = 0;
    if w != 0 {
        unsafe { GetWindowThreadProcessId(hw(w), &mut pid) };
    }
    if pid == 0 {
        return (String::new(), false);
    }
    let denied = || code() == ERROR_ACCESS_DENIED;
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return (String::new(), denied());
        }
        let p = Owned(p as usize);
        let name = image_name(&p).rsplit('\\').next().unwrap_or_default().to_string();
        let mut t: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(p.h(), TOKEN_QUERY, &mut t) == 0 {
            return (name, denied());
        }
        let theirs = Owned(t as usize);
        let mut mine: HANDLE = std::ptr::null_mut();
        let own = OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut mine) != 0 && elevated(Owned(mine as usize).h());
        (name, elevated(theirs.h()) && !own)
    }
}

pub fn image_name(p: &Owned) -> String {
    let mut path = [0u16; 1024];
    let mut n = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(p.h(), PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut n) } == 0 {
        return String::new();
    }
    narrow(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons() {
        let c = |desktop: &str, away, consent| Clues { desktop: desktop.into(), away, consent }.reason();
        assert_eq!(c("", false, true), Kind::AdminAsks);
        assert_eq!(c("Winlogon", false, false), Kind::SignIn);
        assert_eq!(c("", false, false), Kind::SignIn); // không rõ thì không đổ cho hộp thoại quản trị
        assert_eq!(c("Screen-saver", false, false), Kind::Saver);
        assert_eq!(c("", true, true), Kind::Away);
        assert!(!running_here("khong-co.exe"));
        assert_eq!(higher_owner(0), (String::new(), false));
    }
}
