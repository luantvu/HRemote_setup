//! HRemote trên Windows.

#[macro_use]
mod os;

mod apps;
mod backdrop;
mod bar;
mod caret;
mod cast;
mod desk;
mod display;
mod drawing;
mod fault;
mod frame;
mod gdip;
mod ink;
mod lock;
mod misc;
mod modes;
mod pane;
mod panel;
mod panel_present;
mod pick;
mod refusal;
mod seat;
mod skin;
mod stage;
#[cfg(test)]
mod stage_tests;
mod steer;
mod tap;
mod tray;
mod trust;
mod video;
mod job;
mod view;
mod view_panel;

pub use display::new_screens;
pub use fault::catch_faults;
pub use lock::{lock_role, protect, unprotect};
pub use misc::*;
pub use panel::start_panel;
pub use stage::{launch_stage, stage_role};
pub use tray::start_tray;
pub use trust::cert_verifier;
pub use view::{controlling, yield_views};

use crate::base::*;
use crate::desktop::Desktop;
use std::sync::Arc;
use std::time::Duration;

pub fn new_desktop() -> Res<Arc<dyn Desktop>> {
    Ok(Arc::new(desk::WindowsDesktop::new()))
}

/// Hỏi cửa sổ chính và các cửa sổ điều khiển máy khác xem có cái nào đang treo không.
pub fn window_stuck(wait: Duration) -> bool {
    let mut list = view::view_windows();
    list.push(panel::panel_wnd());
    any_stuck(&list, wait)
}
