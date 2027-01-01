//! Phần phụ thuộc hệ điều hành.

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
pub use other::*;

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;
