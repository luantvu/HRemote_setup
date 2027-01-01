//! Đọc và đổi độ phân giải màn hình.

use super::os::*;
use crate::base::*;
use crate::desktop::Rect;
use crate::display::{mode, pick_modes, ModeChange, ScreenMode, ScreenModes};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Graphics::Gdi::*;

const INTERLACED: u32 = 2; // DM_INTERLACED

type Name = [u16; 32];

fn read_mode(device: &Name, n: u32) -> Option<DEVMODEW> {
    unsafe {
        let mut m: DEVMODEW = std::mem::zeroed();
        m.dmSize = size_of::<DEVMODEW>() as u16;
        (EnumDisplaySettingsW(device.as_ptr(), n, &mut m) != 0).then_some(m)
    }
}

fn flags(m: &DEVMODEW) -> u32 {
    unsafe { m.Anonymous2.dmDisplayFlags }
}

fn apply(device: &Name, m: &DEVMODEW, how: u32) -> Res<()> {
    match unsafe { ChangeDisplaySettingsExW(device.as_ptr(), m, null_mut(), how, null()) } {
        0 => Ok(()),
        -2 => Err(err("Màn hình đó không nhận cỡ này.")),
        r => Err(err(format!("Windows trên máy đó không cho đổi độ phân giải (mã {r})."))),
    }
}

/// Tên thiết bị của màn hình thứ mon.
fn device(list: &[Rect], mon: i32) -> Res<Name> {
    let r = usize::try_from(mon).ok().and_then(|i| list.get(i)).ok_or_else(|| err("Không tìm thấy màn hình đó."))?;
    unsafe {
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let h = MonitorFromRect(&edges(*r), MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(h, &mut info as *mut _ as *mut MONITORINFO) == 0 {
            return Err(err("Không đọc được thông tin màn hình."));
        }
        Ok(info.szDevice)
    }
}

fn unreadable() -> Error {
    err("Không đọc được độ phân giải của máy đó.")
}

pub fn modes(list: &[Rect], mon: i32) -> Res<ScreenModes> {
    let device = device(list, mon)?;
    let now = read_mode(&device, ENUM_CURRENT_SETTINGS).ok_or_else(unreadable)?;
    let at = mode(now.dmPelsWidth as i32, now.dmPelsHeight as i32);
    let mut all: Vec<ScreenMode> = (0..5000)
        .map_while(|i| read_mode(&device, i))
        .filter(|m| m.dmBitsPerPel == now.dmBitsPerPel && flags(m) & INTERLACED == 0)
        .map(|m| mode(m.dmPelsWidth as i32, m.dmPelsHeight as i32))
        .collect();
    all.push(at);
    Ok(pick_modes(&all, at, native_mode(&narrow(&device)).unwrap_or_default()))
}

pub fn set_mode(list: &[Rect], mon: i32, want: ScreenMode) -> Res<ModeChange> {
    let device = device(list, mon)?;
    let mut before = read_mode(&device, ENUM_CURRENT_SETTINGS).ok_or_else(unreadable)?;
    let mut next = before;
    next.dmPelsWidth = want.w as u32;
    next.dmPelsHeight = want.h as u32;
    next.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    let same = |m: DEVMODEW| {
        m.dmPelsWidth == next.dmPelsWidth && m.dmPelsHeight == next.dmPelsHeight && m.dmDisplayFrequency == before.dmDisplayFrequency && flags(&m) & INTERLACED == 0
    };
    if (0..5000).map_while(|i| read_mode(&device, i)).any(same) {
        next.dmFields |= DM_DISPLAYFREQUENCY; // không thì để Windows tự chọn tần số quét
    }
    apply(&device, &next, 0)?;
    before.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    let (next, before) = (Sent(next), Sent(before));
    Ok(ModeChange {
        keep: Box::new(move || apply(&device, next.get(), CDS_UPDATEREGISTRY)),
        undo: Box::new(move || apply(&device, before.get(), 0)),
    })
}

/// DEVMODEW chỉ có số, nên chuyển giữa các luồng được.
struct Sent(DEVMODEW);
unsafe impl Send for Sent {}
unsafe impl Sync for Sent {}
impl Sent {
    fn get(&self) -> &DEVMODEW {
        &self.0
    }
}

/// Hỏi cỡ gốc của màn hình, cỡ mà Windows ghi "Recommended".
fn native_mode(device: &str) -> Option<ScreenMode> {
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) != 0 || paths == 0 || modes == 0 {
            return None;
        }
        let mut list = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); paths as usize];
        let mut spare = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); modes as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, list.as_mut_ptr(), &mut modes, spare.as_mut_ptr(), null_mut()) != 0 {
            return None;
        }
        list.truncate(paths as usize);
        for p in list {
            let mut source: DISPLAYCONFIG_SOURCE_DEVICE_NAME = std::mem::zeroed();
            source.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of_val(&source) as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 || narrow(&source.viewGdiDeviceName) != device {
                continue;
            }
            let mut target: DISPLAYCONFIG_TARGET_PREFERRED_MODE = std::mem::zeroed();
            target.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE,
                size: size_of_val(&target) as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                continue;
            }
            let (w, h) = (target.width as i32, target.height as i32);
            let turned = matches!(p.targetInfo.rotation, DISPLAYCONFIG_ROTATION_ROTATE90 | DISPLAYCONFIG_ROTATION_ROTATE270);
            return Some(if turned { mode(h, w) } else { mode(w, h) });
        }
    }
    None
}
