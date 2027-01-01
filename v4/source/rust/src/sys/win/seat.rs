//! Ứng dụng nằm thẳng trên máy chiếu, chạy trong tiến trình con. Cửa sổ thật được dời sang
//! máy chiếu và phủ kín nó, cửa sổ nền của HRemote nằm ngay bên dưới. Nhờ vậy ứng dụng
//! đóng, thu nhỏ hay bị lỗi thì máy chiếu hiện hình nền chứ không lộ màn hình làm việc. Tạm
//! dừng, nền chờ và lúc đang vẽ thì cửa sổ nền được đưa lên trên.

use super::apps::*;
use super::caret::hung;
use super::desk::available;
use super::os::*;
use super::skin::*;
use super::stage::{Show, TIMER_SEAT};
use crate::desktop::Rect;
use crate::present::seat::{grown, inside, SeatOrder};
use crate::present::{PANE_GONE, PANE_LEFT, PANE_SMALL};
use windows_sys::Win32::Graphics::Gdi::HDC;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const SEAT_EVERY: u32 = 150; // mili giây giữa hai lần xem lại cửa sổ
const SEAT_TRIES: i32 = 12; // số lần đặt lại trước khi chấp nhận cỡ ứng dụng tự chọn
const STAY: u32 = SWP_NOMOVE | SWP_NOSIZE;

#[derive(Default)]
pub struct Seat {
    pub o: SeatOrder,
    home: Option<WINDOWPLACEMENT>,
    frame: Rect,  // khung ngoài lúc chưa chiếu
    top: bool,    // vốn đã luôn nằm trên cùng
    raised: bool, // HRemote đã đặt nó luôn nằm trên cùng
    tries: i32,
    settled: bool,
    pub why: &'static str,
    covered: bool,
    glass: bool,           // cửa sổ nền đang trong mờ rất nhẹ
    kept: Option<Surface>, // hình cuối lúc tạm dừng
    have: bool,
}

impl Seat {
    /// Cửa sổ nền phải nằm dưới ứng dụng.
    pub fn under(&self) -> bool {
        self.o.wnd != 0 && self.settled && self.why.is_empty() && !self.o.cover
    }

    /// Vẽ hình cuối lúc tạm dừng; false là phải vẽ hình nền.
    pub fn show(&self, dc: HDC, w: i32, h: i32) -> bool {
        match &self.kept {
            Some(s) if self.o.wnd != 0 && self.have && (s.w, s.h) == (w, h) => {
                s.show(dc, 0, 0);
                true
            }
            _ => false,
        }
    }
}

impl Show {
    /// Làm theo lệnh mới nhất về cửa sổ nằm trên máy chiếu.
    pub fn sit(&mut self, o: SeatOrder, still: bool) {
        if (o.wnd, o.turn) != (self.seat.o.wnd, self.seat.o.turn) {
            self.stand();
            self.seat.o = o;
            if o.wnd == 0 {
                unsafe { KillTimer(hw(self.wnd), TIMER_SEAT) };
                return;
            }
            timer(self.wnd, TIMER_SEAT, SEAT_EVERY);
            let wnd = o.wnd as Wnd;
            let s = &mut self.seat;
            let mut home = placement(wnd);
            (s.frame, s.top) = (outer(wnd), window_style(wnd).1 & WS_EX_TOPMOST != 0);
            if self.at.w > 0 && inside(seen_bounds(wnd), self.at) && o.home.w > 0 {
                // tiến trình con trước đã đặt nó ở đây
                (home.showCmd, home.flags, home.rcNormalPosition) = (SW_SHOWNORMAL as u32, 0, edges(o.home));
                (s.top, s.frame) = (false, o.home);
            }
            s.home = Some(home);
            s.covered = true; // cửa sổ nền đang ở trên, settle hạ nó xuống khi đã đặt xong
        }
        if self.seat.o.wnd == 0 {
            return;
        }
        // Giữ hình cuối trước khi cửa sổ nền lên trên.
        if !still {
            self.seat.have = false;
        } else if !self.seat.have && !self.seat.covered {
            let at = self.at;
            self.seat.have = available().is_ok() && sized(&mut self.seat.kept, at.w, at.h).is_some_and(|s| s.grab(at.x, at.y));
        }
        (self.seat.o.home, self.seat.o.cover) = (o.home, o.cover);
        self.settle();
    }

    /// Một nhịp: đặt cửa sổ đầy máy chiếu và giữ nó ở đó.
    pub fn settle(&mut self) {
        let wnd = self.seat.o.wnd as Wnd;
        if wnd == 0 {
            return;
        }
        let was = self.seat.why;
        if !exists(wnd) {
            self.seat.why = PANE_GONE;
        } else if self.at.w == 0 {
            // máy chiếu đang rút: trả cửa sổ về, cắm lại thì đặt lại
            (self.seat.settled, self.seat.tries) = (false, 0);
            return self.layer();
        } else if hung(wnd) {
        } else if !self.seat.settled {
            self.seat_at(wnd);
        } else if iconic(wnd) || !visible(wnd) {
            self.seat.why = PANE_SMALL;
        } else if !inside(seen_bounds(wnd), self.at) {
            self.seat.why = PANE_LEFT;
        } else {
            self.seat.why = "";
            if !key_now(1) && !zoomed(wnd) && self.seat.tries < SEAT_TRIES && seen_bounds(wnd) != self.at {
                self.seat_at(wnd); // vừa bị kéo lệch
            }
        }
        if was != self.seat.why {
            log!("trình chiếu: ứng dụng trên máy chiếu: {:?}", self.seat.why);
        }
        self.layer();
    }

    /// Đặt cửa sổ phủ kín máy chiếu. Ứng dụng có thể tự đổi cỡ khi sang màn hình có tỉ lệ
    /// khác, nên mỗi nhịp xem lại cho tới khi vừa.
    fn seat_at(&mut self, wnd: Wnd) {
        let s = &mut self.seat;
        if iconic(wnd) || zoomed(wnd) {
            s.tries += 1;
            if s.tries < 4 * SEAT_TRIES {
                unsafe { ShowWindowAsync(hw(wnd), SW_SHOWNOACTIVATE) };
                return;
            }
        }
        let seen = seen_bounds(wnd);
        if seen == self.at {
            (s.settled, s.tries) = (true, 0);
            return;
        }
        s.tries += 1;
        if s.tries >= SEAT_TRIES {
            if !s.settled {
                log!("trình chiếu: ứng dụng giữ cỡ {}x{}", seen.w, seen.h);
            }
            s.settled = true;
            return;
        }
        place(wnd, 0, grown(self.at, outer(wnd), seen), SWP_NOZORDER | SWP_ASYNCWINDOWPOS);
    }

    /// Cho ứng dụng nằm trên cùng máy chiếu, che cả thanh tác vụ; không thì hạ nó xuống, để
    /// dù có đang được dùng nó cũng không vượt lên trên cửa sổ nền.
    fn raise(&mut self, on: bool) {
        let s = &mut self.seat;
        if s.raised == on || s.o.wnd == 0 {
            return;
        }
        s.raised = on;
        place(s.o.wnd as Wnd, if on { TOP } else { NOT_TOP }, Rect::default(), STAY | SWP_ASYNCWINDOWPOS);
    }

    /// Xếp cửa sổ nền lên trên hoặc xuống dưới ứng dụng.
    fn layer(&mut self) {
        let up = !self.seat.under();
        if up != self.seat.covered {
            self.seat.covered = up;
            if up {
                self.repaint(); // có hình đúng rồi mới đưa lên
                place(self.wnd, TOP, Rect::default(), STAY);
            }
        }
        self.raise(!up);
        // Trình duyệt ngừng vẽ khi bị một cửa sổ đục che kín. Cửa sổ nền trong mờ 1/255, mắt
        // không thấy được, nên ứng dụng vẫn chạy và khung làm việc vẫn có hình mới. Lúc DWM
        // đang vẽ lớp mực lên đây thì để đục.
        let glass = self.seat.o.wnd != 0 && up && self.pane.on.wnd == 0;
        if glass != self.seat.glass {
            self.seat.glass = glass;
            let ex = window_style(self.wnd).1;
            unsafe {
                if glass {
                    SetWindowLongPtrW(hw(self.wnd), GWL_EXSTYLE, (ex | WS_EX_LAYERED) as isize);
                    SetLayeredWindowAttributes(hw(self.wnd), 0, 254, LWA_ALPHA);
                } else {
                    SetWindowLongPtrW(hw(self.wnd), GWL_EXSTYLE, (ex & !WS_EX_LAYERED) as isize);
                }
            }
            self.repaint();
        }
    }

    /// Trả cửa sổ về chỗ cũ, đúng cỡ và trạng thái lúc chưa chiếu.
    pub fn stand(&mut self) {
        let wnd = self.seat.o.wnd as Wnd;
        if wnd != 0 {
            self.seat.o.cover = true; // phủ máy chiếu trước khi cửa sổ rời đi
            self.layer();
            if exists(wnd) {
                if self.seat.top {
                    self.raise(true);
                }
                if let Some(mut home) = self.seat.home.filter(|_| self.seat.why != PANE_LEFT) {
                    // người dùng đã tự dời đi thì để yên
                    home.flags = WPF_ASYNCWINDOWPLACEMENT | home.flags & WPF_RESTORETOMAXIMIZED;
                    if unsafe { SetWindowPlacement(hw(wnd), &home) } == 0 {
                        place(wnd, 0, self.seat.frame, SWP_NOZORDER | SWP_ASYNCWINDOWPOS);
                    }
                }
            }
        }
        self.seat = Seat { glass: self.seat.glass, ..Seat::default() };
        self.layer();
    }
}
