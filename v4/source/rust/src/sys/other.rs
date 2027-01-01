//! Bản cho hệ khác chỉ để phát triển; HRemote thật chạy trên Windows.

use crate::account::Options;
use crate::base::*;
use crate::desktop::Desktop;
use crate::guard::Ward;
use crate::present::{Outlet, Say, Screens, Stage};
use crate::scan::FolderItem;
use crate::server::Server;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

fn only_windows() -> Error {
    err("chỉ có trên Windows")
}

pub fn new_desktop() -> Res<Arc<dyn Desktop>> {
    Err(err("HRemote chỉ điều khiển được máy Windows"))
}

struct NoScreens;

impl Screens for NoScreens {
    fn outlets(&self) -> Vec<Outlet> {
        vec![]
    }
    fn plugged(&self) -> Vec<String> {
        vec![]
    }
    fn mode(&self) -> String {
        String::new()
    }
    fn set_mode(&self, _: &str) -> Res<()> {
        Err(only_windows())
    }
}

pub fn new_screens() -> Box<dyn Screens> {
    Box::new(NoScreens)
}
pub fn launch_stage(_: &Path, _: &str, _: &str, _: Say) -> Res<Stage> {
    Err(only_windows())
}
pub fn stage_role(_: &[String]) -> bool {
    false
}
pub fn lock_role(_: &[String]) -> Option<Res<()>> {
    None
}
pub fn fine_timer() {}
pub fn start_panel(_: &Arc<Server>, _: bool) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| ())
}
pub fn start_tray(_: &Arc<Server>) -> Tray {
    Tray
}
pub struct Tray;
pub fn yield_views(_: &str) {}
pub fn free_space(_: &Path) -> Option<i64> {
    None
}
pub fn show_error(text: &str) {
    log!("lỗi: {text}");
}
pub fn hide_console(_: &mut Command) {}
pub fn download_dir() -> PathBuf {
    PathBuf::new()
}
pub fn tailscale_path() -> String {
    "tailscale".into()
}
pub fn autostart() -> bool {
    false
}
pub fn set_autostart(_: bool) -> Res<()> {
    Err(only_windows())
}
pub fn controlling() -> bool {
    false
}
pub fn window_stuck(_: Duration) -> bool {
    false
}
pub fn release_stuck() {}
pub fn stay_awake(_: &dyn Fn() -> Options) {}
pub fn tailscale_gone() -> bool {
    false
}
pub fn launch_tailscale() -> Res<()> {
    Err(only_windows())
}
pub fn protect(b: &[u8]) -> Res<Vec<u8>> {
    Ok([b"x", b].concat())
}
pub fn unprotect(b: &[u8]) -> Res<Vec<u8>> {
    b.strip_prefix(b"x").map(<[u8]>::to_vec).ok_or_else(|| err("khóa không đúng"))
}
pub fn scan_home(dir: &Path) -> PathBuf {
    dir.into()
}
pub fn scan_roots() -> Vec<FolderItem> {
    vec![FolderItem { name: "/".into(), path: "/".into() }]
}
pub fn hidden_folder(e: &std::fs::DirEntry) -> bool {
    e.file_name().to_string_lossy().starts_with('.')
}
pub fn thread_report() -> String {
    String::new()
}
pub fn open_ward(_: u32) -> Res<Ward> {
    Err(only_windows())
}

pub fn cert_verifier(p: &Arc<rustls::crypto::CryptoProvider>) -> Result<Arc<dyn rustls::client::danger::ServerCertVerifier>, rustls::Error> {
    Ok(Arc::new(rustls_platform_verifier::Verifier::new(p.clone())?))
}
