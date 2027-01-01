use super::*;
use crate::attach::win_name;
use crate::files::{gather, safe_name, unpack_files, Bundle, Stash};
use crate::tailscale::route_text;
use std::sync::atomic::AtomicUsize;

fn write(p: &Path, b: impl AsRef<[u8]>) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b).unwrap();
}

fn sample(d: &Path) -> Vec<PathBuf> {
    write(&d.join("Báo cáo.docx"), "nội dung");
    write(&d.join("Ảnh/a.txt"), vec![b'a'; 700_000]);
    write(&d.join("Ảnh/con/b.txt"), "");
    std::fs::create_dir_all(d.join("Ảnh/trống")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", d.join("Ảnh/ngoài")).unwrap();
    vec![d.join("Báo cáo.docx"), d.join("Ảnh")]
}

fn check(p: &[PathBuf]) {
    assert!(p.len() == 2 && p[0].ends_with("Báo cáo.docx") && p[1].ends_with("Ảnh"), "{p:?}");
    assert_eq!(read_file(&p[0]), "nội dung".as_bytes());
    assert_eq!(read_file(&p[1].join("a.txt")).len(), 700_000);
    assert!(p[1].join("con/b.txt").exists() && p[1].join("trống").is_dir());
    assert!(!p[1].join("ngoài").exists(), "đã đi theo liên kết");
}

fn kept(x: &Rig) -> usize {
    std::fs::read_dir(x.dir.join("d/Clip")).map_or(0, |l| l.count())
}

fn entered(x: &Rig) -> Arc<Link> {
    let c = x.connect("100.64.0.2", "a@example.com");
    c.enter(&Ctx::new(), "").unwrap();
    c
}

#[test]
fn both_ways() {
    let x = link::target(Pc::new(64, 64));
    let ctx = Ctx::new();
    let c = entered(&x);
    let from = Dir::new();
    let paths = sample(&from);
    let b: Bundle = gather(&ctx, &paths).map_err(|e| e.1).unwrap();
    assert!(b.count == 3 && b.label == "2 mục", "{b:?}");
    // Gửi sang: nội dung cũ bị xóa ngay từ đầu, trước khi tệp tới.
    x.pc.0.lock().clip = Clip::text("cũ");
    c.start_files(&ctx, b.size).unwrap();
    assert!(x.pc.0.lock().clip.empty(), "nội dung cũ vẫn còn");
    let moved = AtomicUsize::new(0);
    c.send_files(&ctx, &b, &|n| {
        moved.fetch_add(n, Ordering::SeqCst);
    }).unwrap();
    assert!(moved.load(Ordering::SeqCst) as i64 >= b.size);
    check(&x.pc.0.lock().clip.files);

    // Máy đích chép nội dung khác giữa chừng thì không bị ghi đè.
    c.start_files(&ctx, b.size).unwrap();
    x.pc.clear_clip().unwrap();
    assert!(c.send_files(&ctx, &b, &|_| ()).is_err());
    assert!(x.pc.0.lock().clip.files.is_empty(), "đã ghi đè nội dung mới của máy đích");
    assert_eq!(kept(&x), 1, "tệp đã nhận dở phải bị xóa");

    // Nhận về.
    let (_, since) = c.wait_clip(&ctx, 0).unwrap();
    x.pc.copy_files(&paths).unwrap();
    let (v, seq) = c.wait_clip(&ctx, since).unwrap();
    let o = v.unwrap().offer.unwrap();
    assert!(o.size == b.size && o.label == "2 mục", "{o:?}");
    let mine = Dir::new();
    let mut got = vec![];
    c.fetch_files(&ctx, seq, &|_| (), |r| {
        Stash { dir: mine.to_path_buf() }.receive(r, |p| {
            got = p.to_vec();
            Ok(())
        })
    })
    .unwrap();
    check(&got);
    assert!(c.fetch_files(&ctx, seq + 1, &|_| (), |_| Ok(())).is_err(), "gửi cả khi bộ nhớ tạm đã đổi");
    if let Err(e) = x.s.stash().room(1 << 60) {
        assert!(e.text.contains("trống"), "{e}");
    }
    x.pc.clear_clip().unwrap();
    x.pc.0.lock().clip.unknown = true;
    let (v, _) = c.wait_clip(&ctx, seq).unwrap();
    assert!(!v.unwrap().offer.unwrap().error.is_empty(), "không báo loại nội dung chưa hỗ trợ");
}

#[test]
fn need_pairing() {
    let x = link::target(Pc::new(64, 64));
    assert!(x.connect("100.64.0.3", "b@example.com").start_files(&Ctx::new(), 0).is_err());
}

#[test]
fn send_stops() {
    let x = link::target(Pc::new(64, 64));
    let ctx = Ctx::new();
    let c = entered(&x);
    c.start_files(&ctx, 1).unwrap();
    let d = Dir::new();
    let big = d.join("lớn.bin");
    write(&big, vec![b'x'; 20 << 20]);
    let b = gather(&ctx, &[big.clone()]).map_err(|e| e.1).unwrap();
    let stop = ctx.with_cancel();
    let s2 = stop.clone();
    assert!(c.send_files(&stop, &b, &move |_| s2.cancel()).is_err(), "không dừng");
    // Tệp ngắn đi giữa chừng cũng không được giao bản cụt.
    write(&big, "ngắn");
    let e = c.send_files(&ctx, &b, &|_| ()).unwrap_err();
    assert!(e.text.contains("thay đổi"), "{e}");
    eventually("dọn tệp cụt", || kept(&x) == 0);
    assert!(x.pc.0.lock().clip.files.is_empty());
}

fn one_tar(name: &str, kind: u8, link: &str) -> Vec<u8> {
    let mut h = tar::Header::new_ustar();
    let raw = h.as_mut_bytes();
    raw[..name.len()].copy_from_slice(name.as_bytes());
    raw[156] = kind;
    raw[157..157 + link.len()].copy_from_slice(link.as_bytes());
    h.set_mode(0o644);
    h.set_size(if kind == b'0' { 1 } else { 0 });
    h.set_cksum();
    let mut b = h.as_bytes().to_vec();
    if kind == b'0' {
        b.push(b'x');
        b.resize(1024, 0);
    }
    b.extend_from_slice(&[0; 1024]);
    b
}

#[test]
fn refuses_escapes() {
    let d = Dir::new();
    for n in ["../x", "/etc/x", "a/../../x", "a\\..\\x", "c:x", "a.txt:ads", "", "."] {
        assert!(unpack_files(&one_tar(n, b'0', "")[..], &d).is_err(), "nhận tên {n:?}");
    }
    assert!(unpack_files(&one_tar("tot.txt", b'0', "")[..], &d).is_ok());
    assert!(unpack_files(&one_tar("link", b'2', "/etc")[..], &d).is_err(), "nhận liên kết");
    assert!(gather(&Ctx::new(), &["/".into()]).is_err(), "nhận cả ổ đĩa");
}

#[test]
fn stash_cleans() {
    let d = Dir::new();
    let s = Stash { dir: d.to_path_buf() };
    let old = s.make().unwrap();
    #[cfg(unix)] // Windows không mở thư mục như tệp để đổi giờ
    {
        let t = std::time::SystemTime::now() - secs(7200);
        std::fs::File::open(&old).unwrap().set_modified(t).unwrap();
    }
    let now = s.make().unwrap();
    assert!(cfg!(windows) || !old.exists(), "chưa dọn thư mục cũ");
    assert!(now.exists());
}

#[test]
fn routes() {
    for (i, want) in [
        ("pong from pc (100.64.0.5) via 203.0.113.9:1090 in 1ms", "Nối thẳng, 1 ms"),
        ("pong from pc (100.64.0.5) via 192.168.1.20:41641 in 640µs", "Nối thẳng trong LAN, 1 ms"),
        ("pong from pc (100.64.0.5) via [fe80::1%5]:41641 in 2ms", "Nối thẳng trong LAN, 2 ms"),
        ("pong from pc (100.64.0.5) via DERP(hkg) in 85ms\ndirect connection not established", "Đi vòng qua máy chủ trung gian, 85 ms"),
        ("pong from pc (100.64.0.5) via peer-relay(203.0.113.7:7777:vni:1) in 1.2s", "Đi vòng qua máy chủ trung gian, 1200 ms"),
        ("no reply", ""),
    ] {
        assert_eq!(route_text(i), want, "{i}");
    }
}

#[test]
fn attach() {
    let x = start();
    let k = with_key(&x.pair("x"));
    let send = |cut: usize, h: &Head, names: &[&str]| {
        let data: Vec<String> = names.iter().map(|n| format!("nội dung {n}")).collect();
        let parts: Vec<_> = names.iter().zip(&data).map(|(n, d)| ("f", *n, "application/octet-stream", d.as_bytes())).collect();
        let (kind, b) = multipart(&parts);
        x.call("POST", "/api/attach", &b[..b.len() - cut], &with(h.clone(), "Content-Type", &kind)).code
    };
    assert_eq!(send(0, &remote(), &["a.txt"]), 401);
    assert_eq!(send(0, &k, &["Báo cáo.pdf", "Báo cáo.pdf", "a:b?.txt"]), 204);
    let files = x.pc.0.lock().clip.files.clone();
    let got: Vec<_> = files.iter().map(|p| p.file_name().unwrap().to_string_lossy()).collect();
    assert_eq!(got.join("|"), "Báo cáo.pdf|Báo cáo (2).pdf|a_b_.txt");
    assert_eq!(read_file(&files[0]), "nội dung Báo cáo.pdf".as_bytes());
    assert_eq!(x.pc.take(), "k11true k56true k56false k11false");
    assert_eq!(send(30, &k, &["cut.txt"]), 409, "tệp cụt vẫn được dán");
    assert!(x.pc.take().is_empty() && x.pc.0.lock().clip.files.len() == 3);
    assert_ne!(send(0, &k, &[]), 204, "không có tệp mà vẫn báo xong");
    assert_eq!(kept(&x), 1, "còn thư mục thừa");
}

#[test]
fn win_names() {
    let long = "a".repeat(300) + ".pdf";
    let cut = "a".repeat(146) + ".pdf";
    for (i, want) in [
        ("ảnh 1.heic", "ảnh 1.heic"),
        ("..\\..\\x.exe", ".._.._x.exe"),
        ("nul.txt", "_nul.txt"),
        ("COM1", "_COM1"),
        ("...", "tep"),
        ("a. ", "a"),
        (&long, &cut),
    ] {
        assert_eq!(win_name(i), want);
        assert!(safe_name(want).is_some(), "{want} không an toàn");
    }
}
