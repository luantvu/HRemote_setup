//! Danh sách thiết bị được phép điều khiển. Muốn thêm phải nhập mã đang hiện trên
//! màn hình máy đích.

use crate::base::*;
use chrono::{DateTime, FixedOffset, Local};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub hash: String, // SHA-256 của khóa; khóa gốc chỉ nằm trên thiết bị
    #[serde(default = "epoch")]
    pub added: DateTime<FixedOffset>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub node: String, // máy cùng tài khoản đã vào không cần mã
}

fn epoch() -> DateTime<FixedOffset> {
    DateTime::UNIX_EPOCH.fixed_offset()
}

pub struct Devices {
    path: PathBuf,
    pub m: Mutex<Known>,
}

pub struct Known {
    pub list: Vec<Device>,
    removed: Vec<String>, // máy cùng tài khoản đã bị gỡ
    pub code: String,
    failures: u32,
    pub blocked: Option<Instant>,
}

fn new_code() -> String {
    loop {
        let n = u32::from_le_bytes(random(4).try_into().unwrap());
        if n < 4_200_000_000 {
            return format!("{:08}", n % 100_000_000); // bỏ phần lẻ để mọi mã đều như nhau
        }
    }
}

pub fn hash(key: &str) -> String {
    hex(&Sha256::digest(key.as_bytes()))
}

/// So sánh mất thời gian như nhau dù khác ở đâu.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && std::hint::black_box(a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y))) == 0
}

pub fn clean_name(n: &str) -> String {
    let n = squeeze(n);
    if n.is_empty() {
        return "Thiết bị".into();
    }
    n.chars().take(40).collect()
}

fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Res<Vec<T>> {
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
        Ok(b) => serde_json::from_slice::<Option<Vec<T>>>(&b)
            .map(Option::unwrap_or_default)
            .map_err(|e| err(format!("tệp {} bị hỏng: {e}", path.display()))),
    }
}

impl Devices {
    pub fn load(path: &Path) -> Res<Devices> {
        let d = Devices {
            path: path.into(),
            m: Mutex::new(Known { list: read_list(path)?, removed: vec![], code: new_code(), failures: 0, blocked: None }),
        };
        d.m.lock().removed = read_list(&d.removed_path())?;
        Ok(d)
    }

    fn removed_path(&self) -> PathBuf {
        let p = self.path.to_string_lossy();
        format!("{}-removed.json", p.strip_suffix(".json").unwrap_or(&p)).into()
    }

    fn save(&self, m: &mut Known, list: Vec<Device>) -> Res<()> {
        write_whole(&self.path, &serde_json::to_vec_pretty(&list)?)?;
        m.list = list;
        Ok(())
    }

    fn save_removed(&self, m: &mut Known, list: Vec<String>) -> Res<()> {
        write_whole(&self.removed_path(), &serde_json::to_vec(&list)?)?;
        m.removed = list;
        Ok(())
    }

    pub fn pair(&self, code: &str, name: &str) -> Res<String> {
        let wait = || Error::of(Kind::Wait, "Nhập sai quá nhiều lần. Chờ 1 phút, rồi dùng mã mới trên máy đích.");
        let mut m = self.m.lock();
        if m.blocked.is_some_and(|t| Instant::now() < t) {
            return Err(wait());
        }
        let code: String = code.split_whitespace().collect();
        if !same(&code, &m.code) {
            m.failures += 1;
            if m.failures >= 5 {
                m.failures = 0;
                m.code = new_code();
                m.blocked = Some(Instant::now() + Duration::from_secs(60));
                return Err(wait());
            }
            return Err(Error::of(Kind::BadCode, "Mã không đúng. Xem mã mới nhất trên máy đích."));
        }
        let key = random_hex(32);
        let mut list = m.list.clone();
        list.push(fresh(&key, name, ""));
        self.save(&mut m, list)?;
        m.failures = 0;
        m.code = new_code(); // mỗi mã chỉ dùng một lần
        Ok(key)
    }

    pub fn valid(&self, key: &str) -> bool {
        if key.is_empty() {
            return false;
        }
        let h = hash(key);
        self.m.lock().list.iter().any(|x| same(&x.hash, &h))
    }

    pub fn remove(&self, id: &str) -> Res<()> {
        let mut m = self.m.lock();
        // Gỡ một máy cùng tài khoản thì nó không được tự vào lại.
        let node = m.list.iter().find(|x| x.id == id && !x.node.is_empty()).map(|x| x.node.clone());
        if let Some(n) = node {
            let mut list = without(&m.removed, &n);
            list.push(n);
            self.save_removed(&mut m, list)?;
        }
        let keep = m.list.iter().filter(|x| x.id != id).cloned().collect();
        self.save(&mut m, keep)
    }

    /// Cấp khóa cho một máy cùng tài khoản, thay khóa cũ của chính máy đó.
    pub fn join(&self, node: &str, name: &str) -> Res<String> {
        let mut m = self.m.lock();
        if m.removed.iter().any(|n| n == node) {
            return Err(Error::of(Kind::Removed, "Máy này đã bị gỡ, cần nhập mã ghép"));
        }
        let key = random_hex(32);
        let mut keep: Vec<Device> = m.list.iter().filter(|x| x.node != node).cloned().collect();
        keep.push(fresh(&key, name, node));
        self.save(&mut m, keep)?;
        Ok(key)
    }

    pub fn allow(&self, node: &str) {
        let mut m = self.m.lock();
        let list = without(&m.removed, node);
        let _ = self.save_removed(&mut m, list);
    }

    pub fn snapshot(&self) -> (String, Vec<Device>) {
        let m = self.m.lock();
        (m.code.clone(), m.list.clone())
    }
}

fn fresh(key: &str, name: &str, node: &str) -> Device {
    Device { id: random_hex(6), name: clean_name(name), hash: hash(key), added: Local::now().fixed_offset(), node: node.into() }
}

fn without(list: &[String], s: &str) -> Vec<String> {
    list.iter().filter(|x| *x != s).cloned().collect()
}
