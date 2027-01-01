//! Nhận diện máy chiếu và đổi chế độ chiếu, giống bấm Windows + P.

use super::os::*;
use crate::base::*;
use crate::desktop::Rect;
use crate::present::{Outlet, Screens, MODE_EXTEND};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

/// Các chế độ của Windows + P; số trùng với cờ của SetDisplayConfig.
const TOPOLOGIES: [(&str, i32); 4] = [("internal", 1), ("clone", 2), (MODE_EXTEND, 4), ("external", 8)];

/// Các đường nối card với màn hình, và chế độ hiện tại nếu hỏi QDC_DATABASE_CURRENT.
fn paths(which: u32) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, i32)> {
    for _ in 0..3 {
        // số màn hình có thể đổi giữa hai lần gọi
        let (mut n, mut m, mut now) = (0, 0, 0);
        unsafe {
            if GetDisplayConfigBufferSizes(which, &mut n, &mut m) != 0 || n == 0 {
                return None;
            }
            let mut list: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); n as usize];
            let mut spare: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); m as usize + 1];
            let topology = if which == QDC_DATABASE_CURRENT { &mut now } else { null_mut() };
            if QueryDisplayConfig(which, &mut n, list.as_mut_ptr(), &mut m, spare.as_mut_ptr(), topology) == 0 {
                list.truncate(n as usize);
                return Some((list, now));
            }
        }
    }
    None
}

fn list_of(which: u32) -> Vec<DISPLAYCONFIG_PATH_INFO> {
    paths(which).map(|p| p.0).unwrap_or_default()
}

/// Đường dẫn thiết bị và tên của màn hình ở cuối đường p.
fn target(p: &DISPLAYCONFIG_PATH_INFO) -> Option<(String, String)> {
    unsafe {
        let mut t: DISPLAYCONFIG_TARGET_DEVICE_NAME = std::mem::zeroed();
        t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of_val(&t) as u32,
            adapterId: p.targetInfo.adapterId,
            id: p.targetInfo.id,
        };
        (DisplayConfigGetDeviceInfo(&mut t.header) == 0)
            .then(|| (narrow(&t.monitorDevicePath), narrow(&t.monitorFriendlyDeviceName).trim().to_string()))
    }
}

fn source(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    unsafe {
        let mut s: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
        s.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of_val(&s) as u32,
            adapterId: p.sourceInfo.adapterId,
            id: p.sourceInfo.id,
        };
        (DisplayConfigGetDeviceInfo(&mut s.header) == 0).then(|| narrow(&s.viewGdiDeviceName))
    }
}

pub struct Monitor {
    device: String,
    pub at: Rect,
    main: bool,
}

unsafe extern "system" fn step(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> i32 {
    let mut m: MONITORINFOEXW = std::mem::zeroed();
    m.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h, &mut m as *mut _ as *mut MONITORINFO) != 0 {
        let i = &m.monitorInfo;
        (*(l as *mut Vec<Monitor>)).push(Monitor { device: narrow(&m.szDevice), at: area_of(&i.rcMonitor), main: i.dwFlags & MONITORINFOF_PRIMARY != 0 });
    }
    1
}

pub fn monitors_now() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(step), &mut list as *mut _ as LPARAM) };
    list
}

pub struct WindowsScreens;

impl Screens for WindowsScreens {
    fn outlets(&self) -> Vec<Outlet> {
        let labels: Vec<_> = list_of(QDC_ONLY_ACTIVE_PATHS)
            .iter()
            .filter_map(|p| Some((source(p)?, target(p)?)))
            .filter(|(d, t)| !d.is_empty() && !t.0.is_empty())
            .collect();
        (1..)
            .zip(monitors_now())
            .map(|(i, m)| {
                let (mut key, mut name) = labels.iter().find(|l| l.0 == m.device).map(|l| l.1.clone()).unwrap_or_default();
                if key.is_empty() {
                    key = m.device; // trình điều khiển không cho biết thì dùng tên của Windows
                }
                if name.is_empty() {
                    name = format!("Màn hình {i}");
                }
                Outlet { key, name, at: m.at, primary: m.main }
            })
            .collect()
    }

    fn plugged(&self) -> Vec<String> {
        let wired = list_of(QDC_ALL_PATHS).into_iter().filter(|p| p.targetInfo.targetAvailable != 0).filter_map(|p| Some(target(&p)?.0));
        let mut keys: Vec<String> = vec![];
        for k in wired.chain(self.outlets().into_iter().map(|o| o.key)) {
            if !k.is_empty() && !keys.contains(&k) {
                keys.push(k);
            }
        }
        keys
    }

    fn mode(&self) -> String {
        let now = paths(QDC_DATABASE_CURRENT).map(|p| p.1);
        if let Some((name, _)) = TOPOLOGIES.iter().find(|t| Some(t.1) == now) {
            return name.to_string();
        }
        // Windows không trả lời: đoán từ số màn hình đang hiện hình.
        if monitors_now().len() > 1 {
            MODE_EXTEND.into()
        } else if list_of(QDC_ONLY_ACTIVE_PATHS).len() > 1 {
            "clone".into()
        } else {
            "internal".into()
        }
    }

    fn set_mode(&self, mode: &str) -> Res<()> {
        let (_, flag) = TOPOLOGIES.iter().find(|t| t.0 == mode).ok_or_else(|| err(format!("không có chế độ {mode:?}")))?;
        match unsafe { SetDisplayConfig(0, null(), 0, null(), SDC_APPLY | *flag as u32) } {
            0 => Ok(()),
            code => Err(win_err(code as u32)),
        }
    }
}

pub fn new_screens() -> Box<dyn Screens> {
    Box::new(WindowsScreens)
}
