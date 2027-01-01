//! Phần Mở khóa gồm ba vai, đều là HRemote.exe chạy với tham số khác nhau:
//!
//!   - Bộ cài, chạy một lần bằng quyền quản trị: chép chương trình vào Program Files và tạo
//!     dịch vụ.
//!   - Dịch vụ, chạy quyền hệ thống: mở một named pipe chỉ tài khoản đã cài dùng được, giữ
//!     mật khẩu đã mã hóa.
//!   - Trợ giúp, do dịch vụ mở trong phiên của người dùng khi màn hình đang khóa: chụp và gõ
//!     vào màn hình khóa.
//!
//! Trợ giúp từ chối mọi lệnh khi phiên không khóa. Nhờ vậy chương trình khác của người dùng
//! không mượn được nó để bấm vào hộp thoại quản trị. Bản trong Program Files không tự cập
//! nhật; chỉ bộ cài có quyền quản trị mới thay được.

use super::caret::{automation, com_ready, property, GET_FOCUSED, PROP_TYPE};
use super::desk::{desktop_name, WindowsDesktop, ON_HELPER};
use super::os::*;
use crate::base::*;
use crate::desktop::{Desktop, Frame, Rect};
use crate::lock::{locked, LockState};
use base64::prelude::*;
use parking_lot::Mutex;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoUninitialize;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::StationsAndDesktops::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::*;
use windows_sys::Win32::UI::Shell::*;

const SERVICE: &str = "HRemoteLock";
const PIPE: &str = r"\\.\pipe\HRemoteLock";
const EXE: &str = "HRemoteLock.exe";
pub const PROTOCOL: i32 = 2;
const MAX_FRAME: i64 = 16384 * 4096 * 4;

/// Quyền đọc ghi pipe, trừ quyền tạo thêm đầu pipe để không ai giả làm dịch vụ.
const PIPE_ACCESS: u32 = 0x0012019B;

pub const CURRENT_SESSION: u32 = u32::MAX;

/// Dữ liệu Windows giữ về một phiên đăng nhập.
pub fn session_info(session: u32, class: WTS_INFO_CLASS) -> Option<Vec<u8>> {
    unsafe {
        let (mut p, mut n) = (null_mut(), 0);
        if WTSQuerySessionInformationW(null_mut(), session, class, &mut p, &mut n) == 0 || p.is_null() {
            return None;
        }
        let b = std::slice::from_raw_parts(p as *const u8, n as usize).to_vec();
        WTSFreeMemory(p as *mut _);
        Some(b)
    }
}

/// Hỏi Windows phiên đăng nhập có đang khóa không.
pub fn session_locked(session: u32) -> bool {
    // WTSINFOEXW: cấp, đệm, rồi số phiên, trạng thái, cờ; cờ 0 là đang khóa.
    let Some(b) = session_info(session, WTSSessionInfoEx) else { return false };
    let n = |i: usize| b.get(i * 4..i * 4 + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    n(0) == Some(1) && n(4) == Some(0)
}

/* ---- gói tin trên pipe: 4 byte độ dài, JSON, rồi dữ liệu hình nếu có ---- */

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AskMsg {
    pub op: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub secret: String,
    pub r: Rect,
    pub a: i32,
    pub b: i32,
    pub down: bool,
    pub text: String,
}

impl AskMsg {
    pub fn op(op: &str) -> AskMsg {
        AskMsg { op: op.into(), ..AskMsg::default() }
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub err: String,
    pub unlocked: bool, // phiên không còn khóa
    pub state: LockState,
    pub protocol: i32,
    pub size: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub steps: String, // các bước mở khóa, để ghi nhật ký
}

pub fn put_msg(w: &mut impl Write, v: &impl Serialize, extra: &[u8]) -> Res<()> {
    let mut j = serde_json::to_vec(v)?;
    let mut b = (j.len() as u32).to_be_bytes().to_vec();
    b.append(&mut j);
    w.write_all(&b)?;
    if !extra.is_empty() {
        w.write_all(extra)?;
    }
    Ok(())
}

pub fn get_msg<T: DeserializeOwned>(r: &mut impl Read) -> Res<T> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let size = u32::from_be_bytes(n) as usize;
    if size > 1 << 16 {
        return Err(err("gói tin quá lớn"));
    }
    let mut b = vec![0; size];
    r.read_exact(&mut b)?;
    Ok(serde_json::from_slice(&b)?)
}

/// Một đầu pipe. until có giá trị thì đọc ghi quá hạn là hỏng; việc đó cần pipe mở kiểu
/// OVERLAPPED.
pub struct PipeEnd {
    h: Owned,
    event: Option<Owned>,
    until: Instant,
}

impl PipeEnd {
    fn plain(h: Owned) -> PipeEnd {
        PipeEnd { h, event: None, until: Instant::now() }
    }

    fn timed(h: Owned) -> Res<PipeEnd> {
        let event = Owned::new(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        Ok(PipeEnd { h, event: Some(event), until: Instant::now() })
    }

    pub fn within(&mut self, d: Duration) {
        self.until = Instant::now() + d;
    }

    fn step(&self, start: impl FnOnce(HANDLE, *mut u32, *mut OVERLAPPED) -> i32) -> std::io::Result<usize> {
        let fail = std::io::Error::last_os_error;
        let mut n = 0;
        let Some(event) = &self.event else {
            if start(self.h.h(), &mut n, null_mut()) == 0 {
                return Err(fail());
            }
            return Ok(n as usize);
        };
        unsafe {
            let mut o: OVERLAPPED = std::mem::zeroed();
            o.hEvent = event.h();
            if start(self.h.h(), null_mut(), &mut o) == 0 {
                if code() != ERROR_IO_PENDING {
                    return Err(fail());
                }
                let left = self.until.saturating_duration_since(Instant::now()).as_millis() as u32;
                if WaitForSingleObject(event.h(), left) != WAIT_OBJECT_0 {
                    CancelIoEx(self.h.h(), &o);
                    GetOverlappedResult(self.h.h(), &o, &mut n, 1); // chờ Windows buông vùng nhớ ra
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
            }
            if GetOverlappedResult(self.h.h(), &o, &mut n, 1) == 0 {
                return Err(fail());
            }
        }
        Ok(n as usize)
    }

    /// Chờ bên kia đọc xong.
    fn flush_all(&self) {
        unsafe { FlushFileBuffers(self.h.h()) };
    }
}

impl Read for PipeEnd {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.step(|h, n, o| unsafe { ReadFile(h, b.as_mut_ptr(), b.len() as u32, n, o) })
    }
}

impl Write for PipeEnd {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.step(|h, n, o| unsafe { WriteFile(h, b.as_ptr(), b.len() as u32, n, o) })
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/* ---- phía HRemote của người dùng ---- */

pub struct LockClient {
    m: Mutex<Line>,
    state: Mutex<(LockState, Instant)>,
    opening: AtomicBool, // đang gõ mật khẩu đã lưu, có thể mất hơn nửa phút
}

struct Line {
    pipe: Option<PipeEnd>,
    shot: Frame,
    shot_of: Rect,
    shot_at: Instant,
}

impl Default for LockClient {
    fn default() -> LockClient {
        LockClient {
            m: Mutex::new(Line { pipe: None, shot: Frame::default(), shot_of: Rect::default(), shot_at: long_ago() }),
            state: Mutex::new((LockState::default(), long_ago())),
            opening: AtomicBool::new(false),
        }
    }
}

fn dial() -> Res<PipeEnd> {
    let name = wide(PIPE);
    let mut h = INVALID_HANDLE_VALUE;
    for _ in 0..10 {
        h = unsafe { CreateFileW(name.as_ptr(), PIPE_ACCESS, 0, null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, null_mut()) };
        if h != INVALID_HANDLE_VALUE || code() != ERROR_PIPE_BUSY {
            break;
        }
        std::thread::sleep(ms(50));
    }
    let h = Owned::new(h)?;
    // Chỉ dịch vụ Windows chạy ở phiên 0, nên chương trình khác không giả được.
    let mut session = 1;
    if unsafe { GetNamedPipeServerSessionId(h.h(), &mut session) } == 0 || session != 0 {
        return Err(err("pipe Mở khóa không phải của dịch vụ"));
    }
    PipeEnd::timed(h)
}

fn ask_once(q: &AskMsg) -> Res<Reply> {
    let mut f = dial()?;
    f.within(secs(10));
    put_msg(&mut f, q, &[])?;
    let r: Reply = get_msg(&mut f)?;
    if !r.err.is_empty() {
        return Err(err(r.err));
    }
    Ok(r)
}

impl Line {
    /// Gửi một lệnh cho trợ giúp đang giữ màn hình khóa.
    fn call(&mut self, c: &LockClient, q: &AskMsg, wait: Duration) -> Result<Reply, (Error, String)> {
        let plain = |e: Error| (e, String::new());
        if self.pipe.is_none() {
            if !c.get().installed {
                return Err(plain(locked(Kind::NoService)));
            }
            let start = || -> Res<PipeEnd> {
                let mut f = dial()?;
                f.within(secs(10));
                put_msg(&mut f, &AskMsg::op("screen"), &[])?;
                let r: Reply = get_msg(&mut f)?;
                if r.err.is_empty() { Ok(f) } else { Err(err(r.err)) }
            };
            self.pipe = Some(start().map_err(|_| plain(locked(Kind::LockHelper)))?);
        }
        let f = self.pipe.as_mut().unwrap();
        f.within(wait);
        let got = put_msg(f, q, &[]).and_then(|_| get_msg::<Reply>(f));
        match got {
            Ok(r) if !r.unlocked => {
                if r.err.is_empty() {
                    Ok(r)
                } else {
                    Err((err(r.err), r.steps))
                }
            }
            got => {
                self.pipe = None;
                Err((locked(Kind::LockHelper), got.map(|r| r.steps).unwrap_or_default()))
            }
        }
    }
}

impl LockClient {
    pub fn refresh(&self) -> LockState {
        let st = match ask_once(&AskMsg::op("status")) {
            Ok(r) => LockState { installed: true, old: r.protocol != PROTOCOL, ..r.state },
            Err(e) if e.kind == Kind::NotFound => LockState::default(),
            Err(_) => LockState { installed: true, old: true, ..LockState::default() },
        };
        *self.state.lock() = (st, Instant::now());
        st
    }

    pub fn get(&self) -> LockState {
        let (st, at) = *self.state.lock();
        if at.elapsed() > secs(3) {
            return self.refresh();
        }
        st
    }

    pub fn drop_pipe(&self) {
        self.m.lock().pipe = None;
    }

    pub fn act(&self, q: AskMsg) -> Res<()> {
        // Đứng chờ ở đây thì phần bàn phím và chuột bị coi là treo, HRemote sẽ bị mở lại.
        if self.opening.load(Ordering::SeqCst) {
            return Err(Error::of(Kind::UnlockBusy, "Đang mở khóa, hãy chờ một chút."));
        }
        self.m.lock().call(self, &q, secs(5)).map(|_| ()).map_err(|(e, _)| e)
    }

    /// Chụp màn hình khóa, tối đa khoảng năm lần mỗi giây.
    pub fn capture(&self, r: Rect, f: &mut Frame) -> Res<()> {
        let mut guard = self.m.lock();
        let m = &mut *guard;
        if r != m.shot_of || m.shot_at.elapsed() > ms(200) {
            let a = match m.call(self, &AskMsg { r, ..AskMsg::op("capture") }, secs(5)) {
                Ok(a) => a,
                Err((e, _)) => {
                    m.shot_of = Rect::default();
                    return Err(if e.locked() { e } else { locked(Kind::LockHelper) });
                }
            };
            let read = |m: &mut Line| -> Res<()> {
                if a.size as i64 != r.w as i64 * r.h as i64 * 4 {
                    return Err(err("cỡ hình không đúng"));
                }
                m.shot.size(r.w, r.h);
                m.pipe.as_mut().ok_or_else(|| err("mất pipe"))?.read_exact(&mut m.shot.pix)?;
                Ok(())
            };
            if read(m).is_err() {
                m.pipe = None;
                m.shot_of = Rect::default();
                return Err(locked(Kind::LockHelper));
            }
            m.shot_of = r;
            m.shot_at = Instant::now();
        }
        f.clone_from(&m.shot);
        Ok(())
    }
}

pub fn unlock(d: &WindowsDesktop, retry: bool) -> Res<()> {
    let st = d.lock.refresh();
    if !st.installed {
        return Err(locked(Kind::NoService));
    }
    if !st.saved {
        return Err(err("Chưa lưu mật khẩu. Lưu trong Cài đặt của HRemote trên máy đích, hoặc gõ thẳng vào màn hình khóa."));
    }
    if st.failed && !retry {
        return Err(wrong_secret());
    }
    if st.failed && st.old {
        return Err(err("Phần Mở khóa trên máy đích là bản cũ, chưa thử lại được. Hãy gõ thẳng vào màn hình khóa, rồi vào Cài đặt của HRemote bấm Cài lại."));
    }
    if st.old {
        open_curtain(d);
    }
    d.lock.opening.store(true, Ordering::SeqCst);
    let r = d.lock.m.lock().call(&d.lock, &AskMsg { down: retry, ..AskMsg::op("unlock") }, secs(45));
    d.lock.opening.store(false, Ordering::SeqCst);
    let (steps, done) = match r {
        Ok(r) => (r.steps, Ok(())),
        Err((e, steps)) => (steps, Err(e)),
    };
    if !steps.is_empty() {
        log!("các bước mở khóa: {steps}");
    }
    d.ask_lock_again();
    d.lock.refresh();
    if !d.locked() {
        return Ok(());
    }
    done
}

/// Mở màn che ngày giờ trước khi nhờ phần Mở khóa đời cũ gõ mật khẩu. Bản đó chỉ chờ một
/// giây rưỡi rồi gõ, nên màn hình dậy chậm là mất chữ.
fn open_curtain(d: &WindowsDesktop) {
    d.wake(true);
    std::thread::sleep(secs(1));
    let _ = d.key(0x20, true);
    let _ = d.key(0x20, false);
    std::thread::sleep(secs(3));
}

fn wrong_secret() -> Error {
    err("Mật khẩu đã lưu không mở được máy, nên HRemote không thử lại để tránh khóa tài khoản. Hãy bấm thử lại, hoặc gõ thẳng vào màn hình khóa rồi lưu lại mật khẩu trong Cài đặt của HRemote.")
}

pub fn save_secret(secret: String) -> Res<()> {
    let mut q = AskMsg { secret, ..AskMsg::op("save") };
    let r = ask_once(&q);
    wipe(unsafe { q.secret.as_bytes_mut() });
    r.map(|_| ())
}

pub fn forget_secret() -> Res<()> {
    ask_once(&AskMsg::op("forget")).map(|_| ())
}

/// Xóa mật khẩu khỏi bộ nhớ; ghi kiểu volatile để trình biên dịch không bỏ bước này.
pub fn wipe(b: &mut [u8]) {
    for x in b {
        unsafe { std::ptr::write_volatile(x, 0) };
    }
}

/* ---- cài và gỡ ---- */

fn own_sid(token: HANDLE) -> Res<String> {
    unsafe {
        let mut n = 0;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut n);
        let mut b = vec![0u64; (n as usize).div_ceil(8).max(1)];
        ok(GetTokenInformation(token, TokenUser, b.as_mut_ptr() as *mut _, n, &mut n))?;
        let mut s = null_mut();
        ok(ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s))?;
        let text = from_wide(s);
        LocalFree(s as *mut _);
        Ok(text)
    }
}

fn check_sid(sid: &str) -> Res<()> {
    unsafe {
        let mut p = null_mut();
        ok(ConvertStringSidToSidW(wide(sid).as_ptr(), &mut p))?;
        LocalFree(p);
    }
    Ok(())
}

fn my_token(access: u32) -> Res<Owned> {
    let mut t = null_mut();
    ok(unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut t) })?;
    Ok(Owned(t as usize))
}

/// Mở lại chương trình bằng quyền quản trị; Windows sẽ hỏi người dùng.
pub fn ask_admin(remove: bool) -> Res<()> {
    let exe = std::env::current_exe()?;
    let args = if remove { "-lock-remove".into() } else { format!("-lock-install {}", own_sid(my_token(TOKEN_QUERY)?.h())?) };
    let r = unsafe { ShellExecuteW(null_mut(), wide("runas").as_ptr(), wide_path(&exe).as_ptr(), wide(&args).as_ptr(), null(), 0) } as usize;
    if r > 32 {
        return Ok(());
    }
    if code() == ERROR_CANCELLED {
        return Err(err("Bạn đã bấm Không trong hộp thoại của Windows, nên chưa có gì thay đổi."));
    }
    Err(last())
}

fn dir() -> Res<PathBuf> {
    super::misc::known(&FOLDERID_ProgramFiles).map(|p| p.join("HRemote")).ok_or_else(|| err("không tìm thấy thư mục Program Files"))
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    sid: String, // tài khoản được dùng phần Mở khóa
    #[serde(skip_serializing_if = "String::is_empty")]
    secret: String, // đã mã hóa, dạng base64
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
}

static CONFIG: Mutex<()> = Mutex::new(());

fn read_config() -> Res<Config> {
    Ok(serde_json::from_slice(&std::fs::read(dir()?.join("lock.json"))?)?)
}

/// Bản mô tả quyền dựng từ chuỗi, tự nhả.
struct Rights {
    sd: PSECURITY_DESCRIPTOR,
    sa: SECURITY_ATTRIBUTES,
}

impl Rights {
    fn new(text: &str) -> Res<Rights> {
        let mut sd = null_mut();
        ok(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(text).as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) })?;
        Ok(Rights { sd, sa: SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 } })
    }
}

impl Drop for Rights {
    fn drop(&mut self) {
        unsafe { LocalFree(self.sd) };
    }
}

/// Ghi tệp chỉ tài khoản hệ thống và quản trị đọc được.
fn write_config(c: &Config) -> Res<()> {
    use std::os::windows::io::FromRawHandle;
    let path = dir()?.join("lock.json");
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let rights = Rights::new("D:P(A;;FA;;;SY)(A;;FA;;;BA)")?;
    let h = unsafe { CreateFileW(wide_path(&tmp).as_ptr(), GENERIC_WRITE, 0, &rights.sa, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, null_mut()) };
    if h == INVALID_HANDLE_VALUE {
        return Err(last());
    }
    let mut f = unsafe { std::fs::File::from_raw_handle(h as _) };
    f.write_all(&serde_json::to_vec(c)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Handle của bộ quản lý dịch vụ, tự đóng.
struct Service(SC_HANDLE);

impl Service {
    fn new(h: SC_HANDLE) -> Res<Service> {
        if h.is_null() { Err(last()) } else { Ok(Service(h)) }
    }
    fn manager() -> Res<Service> {
        Service::new(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_ALL_ACCESS) })
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn install(sid: &str) -> Res<()> {
    check_sid(sid)?;
    let dir = dir()?;
    let me = std::env::current_exe()?;
    let old = read_config().unwrap_or_default();
    remove_service()?;
    std::fs::create_dir_all(&dir)?;
    let target = dir.join(EXE);
    copy_exe(&me, &target)?;
    // Cùng tài khoản thì giữ mật khẩu cũ; phần mới được thử lại một lần.
    let c = if old.sid == sid { Config { failed: false, ..old } } else { Config { sid: sid.into(), ..Config::default() } };
    write_config(&c)?;
    let m = Service::manager()?;
    let line = wide(&format!("\"{}\" -lock-service", target.display()));
    unsafe {
        let s = Service::new(CreateServiceW(
            m.0,
            wide(SERVICE).as_ptr(),
            wide("HRemote mở khóa").as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            line.as_ptr(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
        ))?;
        let mut text = wide("Cho HRemote xem và gõ vào màn hình khóa của máy này. Gỡ trong Cài đặt của HRemote.");
        let about = SERVICE_DESCRIPTIONW { lpDescription: text.as_mut_ptr() };
        ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, &about as *const _ as *const _);
        let mut again = SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5000 };
        let fail = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 3600, lpRebootMsg: null_mut(), lpCommand: null_mut(), cActions: 1, lpsaActions: &mut again };
        ChangeServiceConfig2W(s.0, SERVICE_CONFIG_FAILURE_ACTIONS, &fail as *const _ as *const _);
        ok(StartServiceW(s.0, 0, null()))
    }
}

fn copy_exe(from: &Path, to: &Path) -> Res<()> {
    let mut last = Ok(0);
    for _ in 0..20 {
        // Bản cũ có thể còn vài giây mới thoát hẳn.
        last = std::fs::copy(from, to);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(ms(250));
    }
    last?;
    Ok(())
}

fn remove_service() -> Res<()> {
    let m = Service::manager()?;
    unsafe {
        let Ok(s) = Service::new(OpenServiceW(m.0, wide(SERVICE).as_ptr(), SERVICE_ALL_ACCESS)) else {
            return Ok(()); // chưa cài
        };
        let mut st: SERVICE_STATUS = std::mem::zeroed();
        ControlService(s.0, SERVICE_CONTROL_STOP, &mut st);
        for _ in 0..40 {
            if QueryServiceStatus(s.0, &mut st) == 0 || st.dwCurrentState == SERVICE_STOPPED {
                break;
            }
            std::thread::sleep(ms(250));
        }
        let r = ok(DeleteService(s.0));
        drop(s);
        std::thread::sleep(ms(500));
        r
    }
}

fn remove() -> Res<()> {
    remove_service()?;
    let dir = dir()?;
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let secret = gone(std::fs::remove_file(dir.join("lock.json"))); // mật khẩu phải mất ngay
    for _ in 0..20 {
        if gone(std::fs::remove_file(dir.join(EXE))).is_ok() {
            break;
        }
        std::thread::sleep(ms(250));
    }
    let _ = std::fs::remove_dir(&dir);
    Ok(secret?)
}

/// Chạy một trong các vai của phần Mở khóa. None khi đây là HRemote bình thường.
pub fn lock_role(args: &[String]) -> Option<Res<()>> {
    let role = args.first()?.as_str();
    if !matches!(role, "-lock-install" | "-lock-remove" | "-lock-service" | "-lock-helper") {
        return None;
    }
    // Các vai này có quyền cao: chỉ nạp thư viện từ thư mục hệ thống.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
        return Some(Err(last()));
    }
    Some(match role {
        "-lock-install" if args.len() != 2 => Err(err("thiếu tài khoản")),
        "-lock-install" => install(&args[1]),
        "-lock-remove" => remove(),
        "-lock-service" => run_service(),
        _ => run_helper(),
    })
}

/* ---- dịch vụ ---- */

enum Change {
    Stop,
    Failed,
}

static STATUS: OnceLock<usize> = OnceLock::new();
static CHANGES: Mutex<Option<Sender<Change>>> = Mutex::new(None);

fn tell(state: u32, exit: u32) {
    let Some(&h) = STATUS.get() else { return };
    let accepts = if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN } else { 0 };
    let s = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: accepts,
        dwWin32ExitCode: if exit == 0 { 0 } else { ERROR_SERVICE_SPECIFIC_ERROR },
        dwServiceSpecificExitCode: exit,
        dwCheckPoint: 0,
        dwWaitHint: 0,
    };
    unsafe { SetServiceStatus(h as SERVICE_STATUS_HANDLE, &s) };
}

unsafe extern "system" fn control(cmd: u32, _: u32, _: *mut std::ffi::c_void, _: *mut std::ffi::c_void) -> u32 {
    match cmd {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            tell(SERVICE_STOP_PENDING, 0);
            if let Some(to) = &*CHANGES.lock() {
                let _ = to.send(Change::Stop);
            }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR, // Windows đã giữ trạng thái gần nhất
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut windows_sys::core::PWSTR) {
    let h = RegisterServiceCtrlHandlerExW(wide(SERVICE).as_ptr(), Some(control), null());
    if h.is_null() {
        return;
    }
    let _ = STATUS.set(h as usize);
    tell(SERVICE_START_PENDING, 0);
    let (to, changes) = channel();
    *CHANGES.lock() = Some(to.clone());
    go("pipe mở khóa", move || {
        let _ = serve();
        let _ = to.send(Change::Failed);
    });
    tell(SERVICE_RUNNING, 0);
    let exit = match changes.recv() {
        Ok(Change::Stop) => 0,
        _ => 1,
    };
    stop_helpers();
    tell(SERVICE_STOPPED, exit);
}

fn run_service() -> Res<()> {
    let mut name = wide(SERVICE);
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(service_main) }, unsafe { std::mem::zeroed() }];
    ok(unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) })
}

fn serve() -> Res<()> {
    let sid = read_config()?.sid;
    check_sid(&sid)?;
    let rights = Rights::new(&format!("D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;0x{PIPE_ACCESS:x};;;{sid})"))?;
    const BUFFER: u32 = 1 << 20;
    let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE;
    loop {
        let h = unsafe { CreateNamedPipeW(wide(PIPE).as_ptr(), mode, PIPE_REJECT_REMOTE_CLIENTS, 8, BUFFER, BUFFER, 0, &rights.sa) };
        if h == INVALID_HANDLE_VALUE {
            if code() == ERROR_PIPE_BUSY {
                std::thread::sleep(ms(200));
                continue;
            }
            return Err(last());
        }
        let h = Owned(h as usize);
        mode = PIPE_ACCESS_DUPLEX;
        if unsafe { ConnectNamedPipe(h.h(), null_mut()) } == 0 && code() != ERROR_PIPE_CONNECTED {
            continue;
        }
        let sid = sid.clone();
        go("trả lời mở khóa", move || serve_one(PipeEnd::plain(h), &sid));
    }
}

fn serve_one(mut f: PipeEnd, sid: &str) {
    let Ok(mut q) = get_msg::<AskMsg>(&mut f) else { return };
    let mut r = Reply { protocol: PROTOCOL, ..Reply::default() };
    let done = match q.op.as_str() {
        "status" => Ok(()),
        "save" => change_config(|c| {
            if q.secret.is_empty() || q.secret.len() > 512 {
                return Err(err("Mật khẩu trống hoặc quá dài."));
            }
            c.secret = BASE64_STANDARD.encode(protect(q.secret.as_bytes())?);
            c.failed = false;
            Ok(())
        }),
        "forget" => change_config(|c| {
            c.secret.clear();
            c.failed = false;
            Ok(())
        }),
        "screen" => match start_helper(&f, sid) {
            Ok(()) => return, // trợ giúp trả lời và dùng tiếp pipe này
            e => e,
        },
        _ => Err(err("lệnh không đúng")),
    };
    wipe(unsafe { q.secret.as_bytes_mut() });
    if let Err(e) = done {
        r.err = e.text;
    }
    if let Ok(c) = read_config() {
        r.state = LockState { saved: !c.secret.is_empty(), failed: c.failed, ..LockState::default() };
    }
    let _ = put_msg(&mut f, &r, &[]);
    f.flush_all(); // chờ bên kia đọc xong rồi mới đóng
}

fn change_config(f: impl FnOnce(&mut Config) -> Res<()>) -> Res<()> {
    let _one = CONFIG.lock();
    let mut c = read_config()?;
    f(&mut c)?;
    write_config(&c)
}

/// Mã hóa bằng khóa của tài khoản đang chạy, trên đúng máy này: tài khoản hệ thống khi dịch
/// vụ gọi, tài khoản người dùng khi HRemote gọi (voice.rs).
pub fn protect(b: &[u8]) -> Res<Vec<u8>> {
    crypt(b, true)
}

pub fn unprotect(b: &[u8]) -> Res<Vec<u8>> {
    if b.is_empty() {
        return Err(err("chưa lưu mật khẩu"));
    }
    crypt(b, false)
}

fn crypt(b: &[u8], hide: bool) -> Res<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        ok(if hide {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        })?;
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let v = data.to_vec();
        wipe(data);
        LocalFree(out.pbData as *mut _);
        Ok(v)
    }
}

static HELPERS: Mutex<Option<HashMap<u32, usize>>> = Mutex::new(None);

fn stop_helpers() {
    for &p in HELPERS.lock().get_or_insert_default().values() {
        unsafe { TerminateProcess(p as HANDLE, 0) };
    }
}

/// Mở trợ giúp trong phiên của người gọi, và trao pipe cho nó.
fn start_helper(pipe: &PipeEnd, sid: &str) -> Res<()> {
    unsafe {
        let mut session = 0;
        ok(GetNamedPipeClientSessionId(pipe.h.h(), &mut session))?;
        let mut user = null_mut();
        ok(WTSQueryUserToken(session, &mut user))?;
        let user = Owned(user as usize);
        if own_sid(user.h())? != sid {
            return Err(err("phiên này không phải của tài khoản đã cài"));
        }
        if !session_locked(session) {
            return Err(err("màn hình không khóa"));
        }
        let own = my_token(TOKEN_ALL_ACCESS)?;
        let mut token = null_mut();
        ok(DuplicateTokenEx(own.h(), TOKEN_ALL_ACCESS, null(), SecurityIdentification, TokenPrimary, &mut token))?;
        let token = Owned(token as usize);
        ok(SetTokenInformation(token.h(), TokenSessionId, &session as *const _ as *const _, 4))?;
        let exe = std::env::current_exe()?;
        let mut line = wide(&format!("\"{}\" -lock-helper", exe.display()));

        let mut list = HELPERS.lock();
        ok(SetHandleInformation(pipe.h.h(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT))?;
        // Chỉ trao đúng một handle, không để lọt handle nào khác của dịch vụ.
        let only = [pipe.h.h()];
        let attrs = OnlyThese::new(&only)?;
        let mut desk = wide(r"winsta0\Winlogon");
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.lpDesktop = desk.as_mut_ptr();
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = pipe.h.h();
        si.lpAttributeList = attrs.list();
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        ok(CreateProcessAsUserW(
            token.h(),
            wide_path(&exe).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
            null(),
            null(),
            &si.StartupInfo,
            &mut pi,
        ))?;
        CloseHandle(pi.hThread);
        let (pid, process) = (pi.dwProcessId, pi.hProcess as usize);
        list.get_or_insert_default().insert(pid, process);
        go("chờ trợ giúp", move || {
            WaitForSingleObject(process as HANDLE, INFINITE);
            let mut list = HELPERS.lock();
            list.get_or_insert_default().remove(&pid);
            CloseHandle(process as HANDLE);
        });
    }
    Ok(())
}

/// Danh sách thuộc tính tiến trình chỉ cho thừa kế những handle đã nêu.
struct OnlyThese<'a> {
    b: Vec<u64>,
    _of: &'a [HANDLE],
}

impl<'a> OnlyThese<'a> {
    fn new(of: &'a [HANDLE]) -> Res<OnlyThese<'a>> {
        unsafe {
            let mut n = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut n);
            let mut b = vec![0u64; n.div_ceil(8)];
            let p = b.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            ok(InitializeProcThreadAttributeList(p, 1, 0, &mut n))?;
            let me = OnlyThese { b, _of: of };
            ok(UpdateProcThreadAttribute(p, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, of.as_ptr() as *const _, size_of_val(of), null_mut(), null()))?;
            Ok(me)
        }
    }
    fn list(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.b.as_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
}

impl Drop for OnlyThese<'_> {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/* ---- trợ giúp trong màn hình khóa ---- */

enum No {
    NotLocked, // màn hình không khóa
    Bad(Error),
}

impl From<Error> for No {
    fn from(e: Error) -> No {
        No::Bad(e)
    }
}

/// Gắn luồng hiện tại vào màn hình khóa. Khi Windows đã mở khóa, các lệnh gõ phím từ luồng
/// này không còn tới ứng dụng nào.
fn on_lock_screen(held: &mut usize) -> Result<(), No> {
    if !session_locked(CURRENT_SESSION) {
        return Err(No::NotLocked);
    }
    const ALL: u32 = 0x01FF;
    unsafe {
        let h = OpenInputDesktop(0, 0, ALL);
        if h.is_null() {
            return Err(No::Bad(locked(Kind::SignIn)));
        }
        if SetThreadDesktop(h) == 0 {
            let e = last();
            CloseDesktop(h);
            return Err(No::Bad(e));
        }
        if *held != 0 {
            CloseDesktop(*held as HDESK);
        }
        *held = h as usize;
    }
    Ok(())
}

fn run_helper() -> Res<()> {
    let mut pipe = PipeEnd::plain(Owned::new(unsafe { GetStdHandle(STD_INPUT_HANDLE) })?);
    ON_HELPER.store(true, Ordering::Relaxed);
    let d = WindowsDesktop::new();
    let (mut mine, draws) = (0, Mutex::new(0));
    put_msg(&mut pipe, &Reply { protocol: PROTOCOL, ..Reply::default() }, &[])?;
    let mut shot = Frame::default();
    loop {
        let q: AskMsg = get_msg(&mut pipe)?; // hỏng khi HRemote đã đóng pipe
        let mut r = Reply::default();
        let mut pix: &[u8] = &[];
        let done = on_lock_screen(&mut mine).and_then(|_| {
            match q.op.as_str() {
                "capture" => {
                    let a = q.r;
                    if a.w < 1 || a.h < 1 || a.w > 16384 || a.h > 16384 || a.w as i64 * a.h as i64 * 4 > MAX_FRAME {
                        return Err(err("vùng chụp không đúng").into());
                    }
                    d.run(|_| on_lock_screen(&mut draws.lock()))?;
                    d.capture(a, &mut shot)?;
                    r.size = shot.pix.len();
                }
                "move" => d.move_to(q.a, q.b)?,
                "button" if !(0..=2).contains(&q.b) => return Err(err("nút chuột không đúng").into()),
                "button" => d.button(q.b, q.down)?,
                "wheel" => d.wheel(q.a, q.b)?,
                "key" => d.key(q.a as u16, q.down)?,
                "type" => d.type_text(&q.text)?,
                "wake" => d.wake(q.down),
                "unlock" => return type_secret(&d, &mut mine, q.down, &mut r.steps),
                _ => return Err(err("lệnh không đúng").into()),
            }
            Ok(())
        });
        match done {
            Ok(()) if r.size > 0 => pix = &shot.pix,
            Ok(()) => {}
            Err(No::NotLocked) => {
                r.err = "màn hình không khóa".into();
                r.unlocked = true;
            }
            Err(No::Bad(e)) => {
                r.size = 0;
                r.err = e.text;
            }
        }
        put_msg(&mut pipe, &r, pix)?;
        if r.unlocked {
            return Ok(());
        }
    }
}

/// Gõ mật khẩu đã lưu đúng một lần. Dấu failed được ghi trước khi gõ và chỉ xóa khi máy đã
/// mở, nên dù chương trình bị tắt giữa chừng cũng không có lần tự thử thứ hai làm Windows
/// khóa tài khoản; retry là khi người dùng tự bấm. steps kể lại các bước cho nhật ký, không
/// bao giờ chứa mật khẩu.
fn type_secret(d: &WindowsDesktop, held: &mut usize, retry: bool, steps: &mut String) -> Result<(), No> {
    let mut c = read_config()?;
    if c.failed && !retry {
        return Err(wrong_secret().into());
    }
    let unread = |_| err("Không đọc được mật khẩu đã lưu. Hãy lưu lại trong Cài đặt của HRemote.");
    let hidden = BASE64_STANDARD.decode(&c.secret).map_err(|e| unread(err(e.to_string())))?;
    let mut secret = Secret(unprotect(&hidden).map_err(unread)?);
    open_field(d, held, steps)?;
    let tap = |vk: u16| -> Res<()> {
        let down = d.key(vk, true);
        d.key(vk, false).and(down)
    };
    const END: u16 = 0x23;
    const BACK: u16 = 0x08;
    const ENTER: u16 = 0x0D;
    let _ = tap(END);
    for _ in 0..64 {
        tap(BACK)?; // xóa thứ đang có sẵn trong ô
    }
    c.failed = true;
    write_config(&c)?;
    let text = std::str::from_utf8_mut(&mut secret.0).map_err(|_| unread(err("")))?;
    for ch in text.chars() {
        // Gõ dồn một lúc có thể rơi mất chữ.
        if let Err(e) = d.type_text(ch.encode_utf8(&mut [0; 4])) {
            steps.push_str("; đang gõ thì hỏng");
            return Err(e.into());
        }
        std::thread::sleep(ms(15));
    }
    // Mã PIN tự nhận khi đủ số; chỉ bấm Enter nếu máy vẫn còn khóa.
    let opened = |wait: Duration| {
        let end = Instant::now() + wait;
        while Instant::now() < end {
            if !session_locked(CURRENT_SESSION) {
                return true;
            }
            std::thread::sleep(ms(100));
        }
        false
    };
    if !opened(ms(1200)) {
        let _ = tap(ENTER);
        if !opened(secs(20)) {
            steps.push_str("; đã gõ nhưng máy vẫn khóa");
            return Err(wrong_secret().into());
        }
    }
    c.failed = false;
    steps.push_str("; đã mở");
    let _ = write_config(&c);
    Err(No::NotLocked)
}

/// Mật khẩu trong bộ nhớ, tự xóa khi bỏ.
struct Secret(Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

const FIELD_WAIT: Duration = Duration::from_secs(12);
const BLIND_WAIT: Duration = Duration::from_secs(6);

const FIELD_SECRET: &str = "ô mật khẩu";
const FIELD_OTHER: &str = "phần tử khác";
const FIELD_UNKNOWN: &str = "chưa rõ";

/// Mở màn che ngày giờ và chờ tới khi ô mật khẩu đang được chọn. Màn hình vừa bật dậy có
/// thể mất vài giây; gõ sớm hơn là mất chữ và thành mật khẩu sai.
fn open_field(d: &WindowsDesktop, held: &mut usize, steps: &mut String) -> Result<(), No> {
    const TAB: u16 = 0x09;
    const SPACE: u16 = 0x20;
    let tap = |vk: u16| {
        let _ = d.key(vk, true);
        let _ = d.key(vk, false);
    };
    let begin = Instant::now();
    let (mut last, mut blind) = (String::new(), true);
    let mut turn = 0;
    while begin.elapsed() < FIELD_WAIT {
        match on_lock_screen(held) {
            Ok(()) => {}
            Err(No::NotLocked) => return Err(No::NotLocked),
            Err(No::Bad(_)) => {
                std::thread::sleep(ms(300)); // Windows đang đổi màn hình
                turn += 1;
                continue;
            }
        }
        let mut kind = lock_field();
        let desk = desktop_name(*held);
        let now = format!("{desk} {kind}");
        if now != last {
            steps.push_str(&format!("[{:.1} giây: {now}] ", begin.elapsed().as_secs_f64()));
            last = now;
        }
        // Ô mật khẩu thật chỉ nằm trên màn hình Winlogon. Màn che ngày giờ nằm trên màn hình
        // làm việc, nơi ô đang chọn có thể là của một ứng dụng.
        let secure = desk.eq_ignore_ascii_case("Winlogon");
        if kind == FIELD_SECRET && !secure {
            kind = FIELD_UNKNOWN;
        }
        if kind == FIELD_SECRET {
            return Ok(());
        }
        blind = blind && kind == FIELD_UNKNOWN;
        if turn % 4 == 0 {
            d.wake(true);
            // Phím cách mở màn che. Khi đã thấy nút khác được chọn thì phím cách sẽ bấm nút
            // đó, nên chuyển sang phần tử kế tiếp bằng Tab.
            tap(if kind == FIELD_UNKNOWN || turn == 0 { SPACE } else { TAB });
        }
        if blind && secure && begin.elapsed() > BLIND_WAIT {
            // Windows không cho hỏi phần tử đang chọn; ô mật khẩu mặc định được chọn sẵn.
            steps.push_str("[gõ mà không thấy ô]");
            return Ok(());
        }
        std::thread::sleep(ms(400));
        turn += 1;
    }
    Err(err("Chưa thấy ô mật khẩu trên màn hình khóa, nên HRemote chưa gõ gì. Hãy bấm Mở khóa lần nữa, hoặc gõ thẳng vào hình.").into())
}

/// Phần tử đang được chọn trên màn hình khóa có phải ô mật khẩu không. Mỗi lần hỏi dùng một
/// luồng mới, vì luồng đã dùng COM không đổi sang màn hình khác được.
fn lock_field() -> &'static str {
    let (reply, answer): (_, Receiver<&'static str>) = sync_channel(1);
    go("tìm ô mật khẩu", move || {
        let mut desk = 0;
        let kind = if on_lock_screen(&mut desk).is_ok() {
            com_ready();
            let k = secret_focused().unwrap_or(FIELD_UNKNOWN);
            unsafe { CoUninitialize() };
            k
        } else {
            FIELD_UNKNOWN
        };
        let _ = reply.send(kind);
    });
    answer.recv_timeout(secs(2)).unwrap_or(FIELD_UNKNOWN)
}

fn secret_focused() -> Option<&'static str> {
    const PASSWORD: usize = 30019;
    const PANE: u32 = 50033;
    const WINDOW: u32 = 50032;
    let el = automation()?.get(GET_FOCUSED, &[]).ok()?;
    let secret = property(&el, PASSWORD).filter(|v| v.vt == VT_BOOL)?;
    if secret.yes() {
        return Some(FIELD_SECRET);
    }
    let kind = property(&el, PROP_TYPE).filter(|v| v.vt == VT_I4)?.val as u32;
    // Pane và Window: mới thấy khung ngoài, như màn che ngày giờ.
    (kind != PANE && kind != WINDOW).then_some(FIELD_OTHER)
}
