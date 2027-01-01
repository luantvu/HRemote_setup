//! Chọn những phím phải chặn trước khi Windows và ứng dụng trên máy này nhận được, để
//! chuyển sang máy đích: mọi tổ hợp có Ctrl, Alt hoặc phím Windows, và phím Print
//! Screen. Phím gõ chữ vẫn đi đường thường để bộ gõ trên máy này như UniKey dùng được.

use crate::input::VKEYS;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

// Mã phím Windows của các phím bổ trợ, như hook bàn phím báo về.
pub const LSHIFT: u32 = 0xA0;
pub const RSHIFT: u32 = 0xA1;
pub const LCTRL: u32 = 0xA2;
pub const RCTRL: u32 = 0xA3;
pub const LALT: u32 = 0xA4;
pub const RALT: u32 = 0xA5;
pub const LWIN: u32 = 0x5B;
pub const RWIN: u32 = 0x5C;
pub const PRINT: u32 = 0x2C;

const MODS: [u32; 6] = [LCTRL, RCTRL, LALT, RALT, LWIN, RWIN];

#[derive(Default)]
pub struct KeyGrab {
    pub taken: HashSet<u32>,
}

impl KeyGrab {
    /// true khi phím vk phải chặn. on là đang được chuyển phím; was cho biết máy này đã
    /// thấy phím đó được nhấn từ trước.
    pub fn take(&mut self, vk: u32, up: bool, on: bool, was: impl Fn(u32) -> bool) -> bool {
        if self.taken.contains(&vk) {
            if up {
                self.taken.remove(&vk); // đã chặn lúc nhấn thì chặn tới lúc nhả
            }
            return true;
        }
        // Phím nhấn từ trước phải để máy này thấy lúc nhả, nếu không nó bị kẹt.
        if up || !on || vk_name(plain_key(vk)).is_empty() || was(vk) {
            return false;
        }
        if !MODS.contains(&vk) && vk != PRINT && !MODS.iter().any(|m| self.taken.contains(m) || was(*m)) {
            return false;
        }
        self.taken.insert(vk);
        true
    }
}

/// Bỏ phân biệt trái, phải của Shift, Ctrl, Alt.
pub fn plain_key(vk: u32) -> u16 {
    match vk {
        LSHIFT | RSHIFT => 0x10,
        LCTRL | RCTRL => 0x11,
        LALT | RALT => 0x12,
        _ => vk as u16,
    }
}

static NAMES: LazyLock<HashMap<u16, &'static str>> = LazyLock::new(|| {
    let mut m: HashMap<u16, &str> = VKEYS.iter().map(|(n, vk)| (*vk, n.as_str())).collect();
    m.insert(RWIN as u16, "win");
    m
});

pub fn vk_name(vk: u16) -> &'static str {
    NAMES.get(&vk).copied().unwrap_or("")
}
