//! HRemote: điều khiển máy Windows này từ iPhone, iPad hoặc máy tính khác bằng trình
//! duyệt, gõ chữ và dán ảnh thẳng vào ứng dụng đang mở.
//!
//! Chương trình chỉ lắng nghe trên 127.0.0.1. Thiết bị khác vào được là nhờ "tailscale
//! serve", và phải được ghép bằng mã hiện trên máy này.

#[macro_use]
pub mod base;
pub mod account;
pub mod apps;
pub mod attach;
pub mod auth;
pub mod borrow;
pub mod client;
pub mod clipboard;
pub mod desktop;
pub mod display;
pub mod files;
pub mod guard;
pub mod http;
pub mod input;
pub mod journal;
pub mod keygrab;
pub mod lock;
pub mod net;
pub mod online;
pub mod pdf;
pub mod picture;
pub mod present;
pub mod progress;
pub mod ready;
pub mod run;
pub mod scale;
pub mod scan;
pub mod screen;
pub mod server;
pub mod share;
pub mod shortcuts;
pub mod sock;
pub mod stream;
pub mod sys;
pub mod tailscale;
pub mod tools;
pub mod update;
pub mod voice;

#[cfg(test)]
mod tests;
