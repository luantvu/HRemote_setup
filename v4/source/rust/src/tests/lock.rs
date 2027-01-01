use super::*;
use crate::client::unpack;
use crate::lock::{locked, LOCK_ASK, LOCK_FAILED, LOCK_SAVED};
use crate::screen::{Ask, FrameHead, Viewer};

const READY: LockState = LockState { installed: true, saved: true, failed: false, old: false };


#[test]
fn unlock() {
    let x = start();
    let k = with_key(&x.pair("x"));
    let post = |h: &Head| x.call("POST", "/api/unlock", "", h).code;
    {
        let mut f = x.pc.0.lock();
        f.asleep = true;
        f.lock = READY;
    }
    assert_eq!(post(&remote()), 401);
    x.s.greet();
    assert_eq!(x.pc.take(), "", "chưa bật tự mở mà vẫn mở");
    x.s.settings.change(|o| o.auto_unlock = true).unwrap();
    x.pc.0.lock().bad_secret = true;
    x.s.greet();
    x.s.greet();
    assert_eq!(x.pc.take(), "unlock", "mật khẩu sai chỉ được thử một lần");
    assert_eq!(post(&k), 409);
    assert_eq!(x.pc.take(), "unlock", "người dùng bấm thì được thử lại đúng một lần");
    x.pc.0.lock().bad_secret = false;
    assert_eq!(post(&k), 204);
    assert!(x.pc.take() == "unlock" && !x.pc.locked());
    assert_eq!(post(&k), 204);
    assert_eq!(x.pc.take(), "", "máy đang mở thì không làm gì");
}

#[test]
fn relock() {
    let x = start();
    x.pc.0.lock().lock = READY;
    x.pc.0.lock().idle = secs(3600);
    x.s.relock();
    assert_eq!(x.pc.take(), "", "khóa máy mà HRemote không mở");
    x.pc.0.lock().asleep = true;
    x.s.unlock("thử", false).unwrap();
    x.pc.take();
    x.s.m.lock().last_seen = Instant::now();
    x.s.relock(); // còn người xem
    x.s.m.lock().last_seen = ago(3600);
    x.pc.0.lock().idle = secs(1);
    x.s.relock(); // có người đang dùng máy
    assert_eq!(x.pc.take(), "");
    x.pc.0.lock().idle = secs(3600);
    x.s.relock();
    x.s.relock();
    assert_eq!(x.pc.take(), "lock");
}

#[test]
fn relock_after_update() {
    let x = start();
    {
        let mut f = x.pc.0.lock();
        f.asleep = true;
        f.lock = READY;
    }
    x.s.unlock("thử", false).unwrap();
    // Bản mới dùng lại thư mục dữ liệu.
    let open = || Server::new(Arc::new(x.pc.clone()), &x.dir.join("p"), &x.dir.join("d"), 8787).unwrap();
    let next = open();
    next.recall_ours();
    x.pc.take();
    x.pc.0.lock().idle = secs(3600);
    next.relock();
    assert_eq!(x.pc.take(), "", "khóa ngay khi vừa cập nhật xong");
    next.m.lock().last_seen = ago(3600);
    next.relock();
    assert_eq!(x.pc.take(), "lock", "bản mới quên khóa lại máy");
    let last = open();
    last.recall_ours();
    assert!(!last.unlocker.m.lock().ours, "đã khóa rồi mà vẫn còn dấu");
    x.pc.0.lock().asleep = true;
    let _ = x.s.unlocker.m.lock().ours; // lần mở khóa mới ghi lại dấu
    x.s.unlock("thử", false).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(x.dir.join("d/relock")).unwrap();
    f.set_modified(std::time::SystemTime::now() - secs(3600)).unwrap();
    drop(f);
    last.recall_ours();
    assert!(!last.unlocker.m.lock().ours, "dấu cũ từ trước khi máy tắt không được dùng");
}

// Windows đổi màn hình trong chốc lát khi mở khóa; người xem không được thấy thông báo
// khóa thoáng qua, nhưng phải thấy khi nó kéo dài.
#[test]
fn short_switch_is_quiet() {
    let look = |d: u64| -> FrameHead {
        let pc = Pc::new(64, 64);
        pc.0.lock().refuse = Some(locked(Kind::SignIn));
        let me = pc.clone();
        std::thread::spawn(move || {
            sleep(d);
            me.0.lock().refuse = None;
        });
        unpack(&Viewer::default().poll(&Ctx::new(), &pc, &Ask::default()).unwrap()).unwrap().0
    };
    assert!(!look(300).locked, "báo khóa cho lần đổi màn hình ngắn");
    let h = look(3500);
    assert!(h.locked && h.note == locked(Kind::SignIn).text, "không báo khi kéo dài: {h:?}");
}

#[test]
fn greet_tries_again() {
    let x = start();
    x.s.settings.change(|o| o.auto_unlock = true).unwrap();
    x.s.viewer_for(&"a".repeat(16)); // không qua HTTP, vì đường đó còn mở thêm một luồng greet
    let sleepy = |slow| {
        let mut f = x.pc.0.lock();
        f.asleep = true;
        f.lock = READY;
        f.slow = slow;
    };
    sleepy(1);
    x.s.greet();
    assert!(x.pc.take() == "unlock unlock" && !x.pc.locked(), "màn hình dậy chậm thì phải thử lại");
    sleepy(9);
    x.s.greet();
    assert_eq!(x.pc.take(), "unlock unlock unlock", "phải dừng sau ba lần");
    x.s.forget_viewers();
    x.s.greet();
    assert_eq!(x.pc.take(), "unlock", "không còn ai xem thì thôi");
}

#[test]
fn shown() {
    assert_eq!(LockState { saved: false, ..READY }.shown(), LOCK_ASK);
    assert_eq!(READY.shown(), LOCK_SAVED);
    assert_eq!(LockState { failed: true, ..READY }.shown(), LOCK_FAILED);
}
