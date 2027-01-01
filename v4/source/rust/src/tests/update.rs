use super::*;
use crate::online::*;
use crate::server::VERSION;
use crate::update::{newer, open_update, signed_text, update_key};
use base64::prelude::*;
use ed25519_dalek::{Signer, SigningKey};
use std::io::Cursor;

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn packed(key: &SigningKey, ver: &str, exe: &[u8], signed: &[u8]) -> Vec<u8> {
    let sig = BASE64_STANDARD.encode(key.sign(signed_text(ver, signed).as_bytes()).to_bytes());
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (n, b) in [("HRemote.exe", exe.to_vec()), ("HRemote.sig", serde_json::json!({ "version": ver, "sig": sig }).to_string().into_bytes())] {
        z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(&b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// Kho phát hành giả trên GitHub.
fn releases(ver: &str, file: Vec<u8>) -> (String, Arc<AtomicU32>) {
    let n = Arc::new(AtomicU32::new(0));
    let (count, ver) = (n.clone(), ver.to_string());
    let (base, srv) = web(move |r, w| match r.path.as_str() {
        "/main/version.txt" if !ver.is_empty() => w.text(&format!("{ver}\n")),
        p if !ver.is_empty() && p == format!("/main/HRemote-{ver}.zip") => {
            count.fetch_add(1, Ordering::SeqCst);
            w.bytes("application/zip", &file);
        }
        _ => w.error(404, "không có"),
    });
    std::mem::forget(srv);
    (format!("{base}/main"), n)
}

#[test]
fn opens() {
    let k = key(1);
    let good = packed(&k, "9.1", b"app", b"app");
    let (exe, ver) = open_update(&good, &k.verifying_key()).unwrap();
    assert!(exe == b"app" && ver == "9.1");
    for (name, b) in [
        ("bị sửa", packed(&k, "9.1", b"evil", b"app")),
        ("người lạ ký", packed(&key(2), "9.1", b"app", b"app")),
        ("cụt", good[..good.len() - 9].to_vec()),
        ("rỗng", vec![]),
    ] {
        assert!(open_update(&b, &k.verifying_key()).is_err(), "nhận gói {name}");
    }
}

#[test]
fn compares() {
    for (a, b, want) in [("2.10", "2.9", true), ("2.7", "2.7", false), ("2.6", "2.7", false), ("2.7.1", "2.7", true), ("3", "2.9", true), ("3.0", "2.47", true)] {
        assert_eq!(newer(a, b), want, "{a} {b}");
    }
}

#[test]
fn needs_pairing() {
    let x = start();
    assert_eq!(x.call("POST", "/api/update", "", &remote()).code, 401);
    assert_eq!(x.call("POST", "/api/update/now", "", &remote()).code, 401);
}

#[test]
fn latest() {
    let (page, _) = releases("9.1", b"zip".to_vec());
    assert_eq!(latest_release(&page).unwrap(), "9.1");
    assert_eq!(fetch_release(&page, "9.1", &|_| ()).unwrap(), b"zip");
    assert!(fetch_release(&page, "9.2", &|_| ()).is_err());
    assert_eq!(latest_release(&releases("", vec![]).0).unwrap_err().kind, Kind::NoneYet);
    assert!(latest_release(&releases("..", vec![]).0).is_err(), "nhận phiên bản lạ");
}

fn follow(x: &Rig, page: &str) {
    let (s, page) = (x.s.clone(), page.to_string());
    std::thread::spawn(move || s.follow_releases(&page, ms(1), ms(1)));
}

#[test]
fn bad_release_is_downloaded_once() {
    let x = start();
    let (page, n) = releases("9.1", packed(&key(2), "9.1", b"app", b"app"));
    follow(&x, &page);
    sleep(300);
    assert_eq!(n.load(Ordering::SeqCst), 1);
    assert!(x.s.updating.lock().is_none());
}

#[test]
fn waits_for_work() {
    let x = start();
    assert!(x.s.good_moment(), "không ai dùng mà vẫn chờ");
    let k = with_key(&x.pair("x"));
    x.call("GET", &format!("/api/screen?v={}", "a".repeat(16)), "", &k);
    assert!(x.s.good_moment(), "chỉ xem mà không thao tác thì được cập nhật");
    let busy = x.s.work.begin();
    assert!(!x.s.good_moment(), "cập nhật cắt ngang lúc chép tệp");
    drop(busy);
    assert!(!x.s.good_moment(), "vừa thao tác xong");
}

#[test]
fn waits_for_relock() {
    let x = start();
    x.s.unlocker.m.lock().ours = true;
    assert!(!x.s.good_moment(), "cập nhật làm quên việc khóa lại máy");
    x.s.unlocker.m.lock().ours = false;
    assert!(x.s.good_moment());
}

/// Kiểm tra tệp sắp phát hành: đúng khóa thật và đúng phiên bản.
#[test]
fn release_file() {
    let Ok(path) = std::env::var("HREMOTE_RELEASE") else { return };
    let (_, ver) = open_update(&std::fs::read(path).unwrap(), &update_key()).unwrap();
    assert_eq!(ver, VERSION);
}

#[test]
fn update_now() {
    let x = start();
    let (said, started) = x.s.update_now(&releases(VERSION, vec![]).0).unwrap();
    assert!(!started && said.contains("mới nhất") && x.s.up.get() == News::default(), "{said}");
    assert!(x.s.update_now(&releases("99.1", vec![]).0).unwrap().1 && x.s.up.forced());
    assert!(x.s.update_now("http://127.0.0.1:1").is_err(), "mất mạng mà không báo");
}

#[test]
fn off_only_offers() {
    let x = start();
    x.s.settings.change(|o| o.no_auto_update = true).unwrap();
    let (page, n) = releases("99.1", packed(&key(2), "99.1", b"app", b"app"));
    follow(&x, &page);
    sleep(150);
    assert_eq!(n.load(Ordering::SeqCst), 0);
    assert_eq!(x.s.up.get(), News { stage: NEWS_OFFER.into(), version: "99.1".into(), ..News::default() });
    x.s.update_now(&page).unwrap();
    eventually("báo gói hỏng", || x.s.up.get().stage == NEWS_FAIL);
    assert!(n.load(Ordering::SeqCst) == 1 && !x.s.up.forced());
}

#[test]
fn news_reaches_viewer() {
    let x = link::target(Pc::new(64, 64));
    let want = News { stage: NEWS_DOWNLOAD.into(), version: "9.1".into(), percent: 42, note: "tiếng Việt: 100%".into() };
    x.s.up.set(want.clone());
    let c = x.connect("100.64.0.2", "a@example.com");
    c.enter(&Ctx::new(), "").unwrap();
    c.frame(&Ctx::new(), &Mutex::default(), 0, 0, false).unwrap();
    assert_eq!(c.heard(), (want, VERSION.to_string()));
}

#[test]
fn arrives() {
    let d = Dir::new();
    assert_eq!(arrive(&d), None);
    std::fs::write(d.join("last-version.txt"), "2.7").unwrap();
    assert_eq!(arrive(&d).as_deref(), Some("2.7"));
    assert_eq!(arrive(&d), None, "báo hai lần");
}
