//! Đưa con trỏ qua lại giữa khung làm việc và máy chiếu. Windows chờ phần này trả lời ở mỗi
//! lần chuột di chuyển, nên nó có luồng riêng và không làm gì khác. Để chung với phần chép
//! và vẽ hình thì chuột cả máy bị khựng theo.

use super::os::*;
use crate::base::*;
use crate::desktop::Rect;
use crate::present::area::Pt;
use crate::present::seat::Portal;
use parking_lot::Mutex;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const REENTER: Duration = Duration::from_millis(150);

pub struct Steering {
    wnd: Wnd, // khung làm việc
    thread: AtomicU32,
    done: Arc<Signal>,
    m: Mutex<Course>, // không giữ khi gọi Windows, vì đặt con trỏ có thể gọi lại hook
}

#[derive(Default)]
struct Course {
    portal: Portal,
    live: bool,            // hình trong khung là máy chiếu, con trỏ vào được
    left: Option<Instant>, // lần cuối con trỏ ra khỏi khung
}

static NOW: Mutex<Option<Arc<Steering>>> = Mutex::new(None);

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && w == WM_MOUSEMOVE as usize {
        let now = NOW.lock().clone();
        if let Some(s) = now {
            let e = &*(l as *const MSLLHOOKSTRUCT);
            if s.steer((e.pt.x, e.pt.y), e.flags & LLMHF_INJECTED != 0) {
                return 1;
            }
        }
    }
    CallNextHookEx(null_mut(), code, w, l)
}

fn put_cursor(at: Pt) {
    unsafe { SetCursorPos(at.0, at.1) };
}

/// Bước kế tiếp của con trỏ.
#[derive(Debug, PartialEq)]
enum Step {
    Free,     // để Windows lo
    To(Pt),   // đặt ở đây
    MayEnter, // đang ở trên hình trong khung và có thể vào
}

/// Bắt đầu theo dõi chuột cho khung wnd.
pub fn open_steering(wnd: Wnd) -> Arc<Steering> {
    let s = Arc::new(Steering { wnd, thread: AtomicU32::new(0), done: Signal::new(), m: Mutex::default() });
    let ready = Signal::new();
    let (me, up) = (s.clone(), ready.clone());
    go("dẫn chuột", move || unsafe {
        me.thread.store(GetCurrentThreadId(), Ordering::SeqCst);
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, null_mut(), 0, 0, PM_NOREMOVE); // để luồng có hàng đợi trước khi nhận lệnh dừng
        *NOW.lock() = Some(me.clone());
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module(), 0);
        if hook.is_null() {
            log!("trình chiếu: khung chỉ xem được, không bấm được: {}", last());
        }
        up.set();
        if !hook.is_null() {
            pump(|_| false);
            UnhookWindowsHookEx(hook);
        }
        let mut now = NOW.lock();
        if now.as_ref().is_some_and(|n| Arc::ptr_eq(n, &me)) {
            *now = None;
        }
        drop(now);
        me.done.set();
    });
    ready.wait_forever();
    s
}

impl Steering {
    pub fn close(&self) {
        self.aim(Rect::default(), Rect::default(), false);
        unsafe { PostThreadMessageW(self.thread.load(Ordering::SeqCst), WM_QUIT, 0, 0) };
        self.done.wait_forever();
    }

    /// Báo hình trong khung đang ở đâu, máy chiếu ở đâu và con trỏ có vào được không. Đổi
    /// một trong các điều đó thì con trỏ đang ở máy chiếu được đưa về khung trước.
    pub fn aim(&self, view: Rect, out: Rect, live: bool) {
        let back = {
            let mut m = self.m.lock();
            let p = &mut m.portal;
            let back = (p.inside && (!live || view != p.view || out != p.out)).then(|| p.leave());
            (p.view, p.out) = (view, out);
            m.live = live;
            back
        };
        if let Some(at) = back {
            put_cursor(at);
        }
    }

    /// Con trỏ đang ở máy chiếu qua khung.
    pub fn inside(&self) -> bool {
        self.m.lock().portal.inside
    }

    /// Xử lý một lần chuột di chuyển; true là HRemote đã tự đặt con trỏ. Chuột do người điều
    /// khiển từ xa gửi tới (injected) nói thẳng một điểm trên màn hình, nên chỉ đổi điểm đó
    /// sang máy chiếu.
    fn steer(&self, to: Pt, injected: bool) -> bool {
        let held = [1, 2, 4].into_iter().any(key_now);
        let at = match self.next(to, injected, held) {
            Step::Free => None,
            Step::To(at) => Some(at),
            Step::MayEnter if unsafe { WindowFromPoint(POINT { x: to.0, y: to.1 }) } as Wnd != self.wnd => None,
            Step::MayEnter => self.enter(to, injected),
        };
        if let Some(at) = at {
            put_cursor(at);
        }
        at.is_some()
    }

    fn next(&self, to: Pt, injected: bool, held: bool) -> Step {
        let mut m = self.m.lock();
        let p = &mut m.portal;
        if p.inside && !injected {
            if to == p.last {
                return Step::Free;
            }
            let at = p.moved(to, held);
            if !p.inside {
                m.left = Some(Instant::now());
            }
            return Step::To(at);
        }
        if !m.live || !m.portal.view.has(to.0, to.1) {
            if injected && to != m.portal.last {
                m.portal.inside = false;
            }
            return Step::Free;
        }
        // Vừa ra thì chưa vào lại ngay: có thể còn thao tác gửi từ lúc con trỏ ở máy chiếu.
        // Đang kéo thứ khác ngang qua khung cũng không vào.
        if injected || !held && m.left.is_none_or(|t| t.elapsed() > REENTER) {
            Step::MayEnter
        } else {
            Step::Free
        }
    }

    fn enter(&self, to: Pt, injected: bool) -> Option<Pt> {
        let mut m = self.m.lock();
        if !m.live || !m.portal.view.has(to.0, to.1) {
            return None; // khung vừa đổi
        }
        let at = m.portal.enter(to);
        m.portal.inside = !injected;
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::rect;

    #[test]
    fn steering() {
        let (view, out) = (rect(100, 100, 640, 400), rect(1920, 0, 1280, 800));
        let s = Steering { wnd: 0, thread: AtomicU32::new(0), done: Signal::new(), m: Mutex::default() };
        let in_view = (420, 300);
        let enters = |injected, held| s.next(in_view, injected, held) == Step::MayEnter;
        assert!(!enters(false, false), "khung chưa sẵn sàng mà con trỏ vẫn vào");
        s.aim(view, out, true);
        assert!(enters(false, false) && !enters(false, true), "phải vào khi không giữ nút chuột, và chỉ khi đó");
        let at = s.enter(in_view, false).unwrap();
        assert!(out.has(at.0, at.1) && s.inside());
        let last = s.m.lock().portal.last;
        let Step::To(at) = s.next((last.0 - 1000, last.1), false, false) else { panic!("không ra khỏi khung") };
        assert!(!s.inside() && !view.has(at.0, at.1));
        assert!(!enters(false, false), "vừa ra đã vào lại");
        s.m.lock().left = None;
        assert!(enters(false, false), "không vào lại được");
        // Người điều khiển từ xa nói thẳng từng điểm, con trỏ không bị giữ lại trong khung.
        assert!(s.enter(in_view, true).is_some() && !s.inside());
    }
}
