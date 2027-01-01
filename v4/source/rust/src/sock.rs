//! Ổ cắm không chặn có thời hạn và có thể hủy, dùng chung cho máy chủ và máy khách.

use crate::base::*;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub struct Sock {
    pub s: TcpStream,
    pub ctx: Ctx,
    pub until: Option<Instant>,
}

impl Sock {
    pub fn new(s: TcpStream) -> io::Result<Sock> {
        s.set_nonblocking(true)?;
        let _ = s.set_nodelay(true);
        Ok(Sock { s, ctx: Ctx::new(), until: None })
    }

    pub fn connect(at: SocketAddr, limit: Duration, ctx: &Ctx) -> Res<Sock> {
        ctx.check()?;
        let s = TcpStream::connect_timeout(&at, limit)?;
        let mut k = Sock::new(s)?;
        k.ctx = ctx.clone();
        Ok(k)
    }

    fn hold(&self, write: bool) -> io::Result<()> {
        loop {
            self.ctx.check()?;
            if self.until.is_some_and(|t| Instant::now() >= t) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if ready(&self.s, write, 100)? {
                return Ok(());
            }
        }
    }

    /// Kết nối đang nghỉ còn dùng được không: bên kia chưa đóng và chưa gửi gì thêm.
    pub fn idle_ok(&self) -> bool {
        let mut b = [0u8; 1];
        matches!(self.s.peek(&mut b), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    }

    pub fn close(&self) {
        let _ = self.s.shutdown(Shutdown::Both);
    }
}

impl Read for Sock {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.s.read(b) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.hold(false)?,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                r => return r,
            }
        }
    }
}

impl Write for Sock {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        loop {
            match self.s.write(b) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.hold(true)?,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                r => return r,
            }
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
fn ready(s: &TcpStream, write: bool, wait: i32) -> io::Result<bool> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::*;
    let mut p = WSAPOLLFD { fd: s.as_raw_socket() as _, events: if write { POLLWRNORM } else { POLLRDNORM } as _, revents: 0 };
    match unsafe { WSAPoll(&mut p, 1, wait) } {
        n if n < 0 => Err(io::Error::last_os_error()),
        n => Ok(n > 0),
    }
}

#[cfg(unix)]
fn ready(s: &TcpStream, write: bool, wait: i32) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    let mut p = libc::pollfd { fd: s.as_raw_fd(), events: if write { libc::POLLOUT } else { libc::POLLIN }, revents: 0 };
    match unsafe { libc::poll(&mut p, 1, wait) } {
        n if n < 0 => {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted { Ok(false) } else { Err(e) }
        }
        n => Ok(n > 0),
    }
}
