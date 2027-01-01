//! Bảng phím tắt nhanh trên điện thoại.

use crate::base::*;
use crate::http::{Req, Resp};
use crate::input::vkey;
use crate::server::Server;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Shortcut {
    pub name: String,
    pub keys: Vec<String>,
}

pub fn first_shortcuts() -> Vec<Shortcut> {
    [
        ("Chép", "ctrl c"),
        ("Dán", "ctrl v"),
        ("Hoàn tác", "ctrl z"),
        ("Chọn hết", "ctrl a"),
        ("Lưu", "ctrl s"),
        ("Tìm", "ctrl f"),
        ("Đổi cửa sổ", "alt tab"),
        ("Desktop", "win d"),
        ("Đóng", "alt f4"),
        ("Mở thư mục", "win e"),
    ]
    .iter()
    .map(|(n, k)| Shortcut { name: n.to_string(), keys: k.split(' ').map(String::from).collect() })
    .collect()
}

pub fn check_shortcuts(list: &[Shortcut]) -> Res<()> {
    if list.len() > 60 {
        return Err(err("Phím tắt chỉ lưu được tối đa 60 ô"));
    }
    for s in list {
        if s.name.chars().count() > 24 || s.keys.is_empty() || s.keys.len() > 5 {
            return Err(err("Phím tắt không hợp lệ"));
        }
        for k in &s.keys {
            if vkey(k).is_none() {
                return Err(err(format!("Phím {k:?} không dùng được")));
            }
        }
    }
    Ok(())
}

impl Server {
    pub fn shortcuts(&self, _: &mut Req, w: &mut Resp) {
        let saved = std::fs::read(self.data_dir.join("shortcuts.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Shortcut>>(&b).ok())
            .filter(|l| check_shortcuts(l).is_ok());
        w.json(&saved.unwrap_or_else(first_shortcuts));
    }

    pub fn save_shortcuts(&self, r: &mut Req, w: &mut Resp) {
        let Some(list) = r.json_list::<Shortcut>(w) else { return };
        if let Err(e) = check_shortcuts(&list) {
            return w.error(400, &e.text);
        }
        let b = serde_json::to_vec_pretty(&list).unwrap_or_default();
        match write_whole(&self.data_dir.join("shortcuts.json"), &b) {
            Err(e) => w.fail("lưu phím tắt", &e),
            Ok(()) => w.no_content(),
        }
    }
}
