use super::*;
use crate::display::ModeTrials;
use crate::input::{event, Controller, Event};
use crate::server::MAX_PHOTO;
use crate::shortcuts::{check_shortcuts, first_shortcuts};
use crate::tailscale::Tailscale;
use image::{ImageFormat, Rgba, RgbaImage};
use std::collections::BTreeMap;
use std::io::Cursor;

#[test]
fn access() {
    let x = start();
    let key = x.pair("iPhone");
    let ev = r#"{"events":[{"t":"text","s":"x"}]}"#;
    let mine = || with_key(&key);
    for (name, method, path, want, h) in [
        ("chưa ghép", "POST", "/api/input", 401, remote()),
        ("chưa ghép, hình", "GET", "/api/screen?v=0123456789abcdef", 401, remote()),
        ("chưa ghép, ảnh", "POST", "/api/photo", 401, remote()),
        ("http thường", "POST", "/api/input", 403, with(mine(), "X-Forwarded-Proto", "")),
        ("sai khóa", "POST", "/api/input", 401, with_key("abc")),
        ("có khóa nhưng không có danh tính (funnel)", "POST", "/api/input", 403, with(mine(), "Tailscale-User-Login", "")),
        ("trang khác", "POST", "/api/input", 403, with(mine(), "Origin", "https://evil.example")),
        ("không origin", "POST", "/api/input", 403, with(mine(), "Origin", "")),
        ("đổi tên miền", "GET", "/api/info", 403, with(local(), "Host", "evil.example")),
        ("mở cửa sổ từ xa", "POST", "/api/show", 403, mine()),
        ("thoát từ xa", "POST", "/api/quit", 403, mine()),
        ("tại máy", "GET", "/api/info", 200, local()),
        ("sai lệnh", "GET", "/api/input", 405, mine()),
        ("không có đường này", "GET", "/api/xyz", 404, mine()),
    ] {
        assert_eq!(x.call(method, path, ev, &h).code, want, "{name}");
    }
    assert_eq!(x.pc.take(), "", "yêu cầu bị từ chối vẫn có tác dụng");
    assert_eq!(x.call("POST", "/api/input", ev, &mine()).code, 204);
    assert_eq!(x.pc.take(), "type:x");
    let id = x.s.devices.snapshot().1[0].id.clone();
    x.s.devices.remove(&id).unwrap();
    assert_eq!(x.call("POST", "/api/input", ev, &mine()).code, 401, "máy đã gỡ vẫn dùng được");
}

#[test]
fn pairing() {
    let x = start();
    let code = x.code();
    let body = format!(r#"{{"code":"{} {}","name":"iPad"}}"#, &code[..4], &code[4..]);
    let w = x.call("POST", "/api/pair", body, &remote());
    let c = w.headers.get("Set-Cookie").to_string();
    assert_eq!(w.code, 204);
    assert!(c.contains("; Secure") && c.contains("; HttpOnly") && c.contains("SameSite=Strict"), "{c}");
    let key = c.split(['=', ';']).nth(1).unwrap().to_string();
    assert!(x.s.devices.valid(&key));
    assert_eq!(x.call("POST", "/api/pair", format!(r#"{{"code":"{code}"}}"#), &remote()).code, 403, "mã dùng lại");
    let path = x.dir.join("d/devices.json");
    assert!(devices(&path).valid(&key), "mất sau khi mở lại");
    assert!(!String::from_utf8(read_file(&path)).unwrap().contains(&key), "khóa nằm nguyên trên đĩa");
    let before = x.code();
    for _ in 0..5 {
        let _ = x.s.devices.pair("1", "x");
    }
    assert_ne!(x.code(), before, "đoán nhiều lần mà mã không đổi");
    assert_eq!(x.s.devices.pair(&x.code(), "x").unwrap_err().kind, Kind::Wait);
}

fn mv(x: f64, y: f64) -> Event {
    Event { x, y, ..event("move") }
}
fn wheel(dy: i32, ms: i32) -> Event {
    Event { dy, ms, ..event("wheel") }
}
fn key(t: &str, k: &str) -> Event {
    Event { k: k.into(), ..event(t) }
}
fn text(s: &str) -> Event {
    Event { s: s.into(), ..event("text") }
}
fn press(keys: &[&str], n: i32) -> Event {
    Event { keys: keys.iter().map(|k| k.to_string()).collect(), n, ..event("press") }
}

#[test]
fn input() {
    let pc = Pc::new(300, 200);
    let c = Controller::new(Arc::new(pc.clone()));
    let m = pc.monitors();
    let run = |want: &str, ev: &[Event]| {
        c.apply(m[1], ev).unwrap();
        assert_eq!(pc.take(), want);
    };
    run("m450,50 b0true b0false", &[mv(0.5, 0.5), event("down"), event("up")]);
    run("m599,149", &[mv(1.0, 7.0)]);
    run("k11true k43true k43false k11false", &[press(&["ctrl", "c"], 0)]);
    run("type:Chào bạn 👋", &[text("Chào bạn 👋")]);
    run(r#"copy:"một\nhai" k11true k56true k56false k11false"#, &[text("một\r\nhai")]);
    run("k8true k8false k8true k8false type:ế", &[press(&["backspace"], 2), text("ế")]);
    // Ctrl đang giữ trên bàn phím thật không được biến chữ thành phím tắt.
    run("k11true k11false type:a", &[key("keydown", "ctrl"), text("a")]);
    run("b0true", &[event("down")]);
    c.m.lock().last = ago(60);
    c.release_idle(secs(5));
    assert_eq!(pc.take(), "b0false", "nút chuột kẹt sau khi mất kết nối");
    assert!(c.apply(Rect::default(), &[event("move")]).is_err());
    assert!(c.apply(m[0], &[Event { b: 7, ..event("down") }]).is_err());
    assert!(c.apply(m[0], &[press(&[], 9999)]).is_err());
}

// Quãng cuộn từ điện thoại được rải đều và không sót; thao tác khác tới giữa chừng thì
// phần còn lại phải cuộn xong trước nó. Chuột thật thì giữ nguyên từng nấc.
#[test]
fn roll() {
    let pc = Pc::new(300, 200);
    let c = Controller::new(Arc::new(pc.clone()));
    let m = rect(0, 0, 300, 200);
    let sum = |log: &str| {
        let l: Vec<i32> = log.split(' ').filter_map(|w| w.strip_prefix("w0,")?.parse().ok()).collect();
        (l.iter().sum::<i32>(), l.len())
    };
    c.apply(m, &[wheel(-120, 0)]).unwrap();
    assert_eq!(pc.take(), "w0,-120", "nấc chuột bị chia nhỏ");
    c.apply(m, &[wheel(401, 60)]).unwrap();
    sleep(20);
    c.apply(m, &[wheel(100, 40)]).unwrap();
    sleep(250);
    let (n, steps) = sum(&pc.take());
    assert!(n == 501 && steps >= 4, "cuộn thiếu hoặc không rải: {n} {steps}");
    c.apply(m, &[wheel(300, 80)]).unwrap();
    c.apply(m, &[mv(0.5, 0.5)]).unwrap();
    let got = pc.take();
    assert!(sum(&got).0 == 300 && got.ends_with("m150,100"), "chưa cuộn hết đã dời chuột: {got}");
    sleep(50);
    assert_eq!(pc.take(), "", "còn cuộn sau khi dời chuột");
}

#[test]
fn photo() {
    let x = start();
    let k = with_key(&x.pair("x"));
    let mut im = RgbaImage::new(3, 2); // phần còn lại trong suốt
    im.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    let mut b = vec![];
    im.write_to(&mut Cursor::new(&mut b), ImageFormat::Png).unwrap();
    let w = x.call("POST", "/api/photo", &b, &k);
    assert_eq!(w.code, 204, "{}", w.text());
    assert_eq!(x.pc.take(), "image3x2 k11true k56true k56false k11false");
    let p = x.pc.0.lock().image.clone().unwrap().pix;
    assert!(p[0] == 0 && p[2] == 255 && p[4] == 255 && p[5] == 255, "màu {:?}", &p[..8]);
    assert_eq!(std::fs::read_dir(x.dir.join("p")).unwrap().count(), 1, "không lưu bản sao");
    assert_eq!(x.call("POST", "/api/photo", "<html>", &k).code, 415);
    assert_eq!(x.call("POST", "/api/photo", vec![b'x'; MAX_PHOTO + 1], &k).code, 413);
    b[16..24].copy_from_slice(&[0, 0, 255, 255, 0, 0, 255, 255]);
    assert_ne!(x.call("POST", "/api/photo", &b, &k).code, 204, "nhận ảnh quá lớn");
}

const STATUS: &str = r##"# warning
{"BackendState":"Running","Self":{"DNSName":"pc.tail1.ts.net.","TailscaleIPs":["100.1.2.3"]},"Peer":{"a":{"OS":"iOS","Online":true}}}"##;

/// Lệnh tailscale giả, nhớ các cổng đã được bật.
#[derive(Default)]
struct Tail {
    web: BTreeMap<&'static str, &'static str>,
    calls: Vec<String>,
    prefs: String,
    bg: Option<(&'static str, bool)>,
}

fn tail(web: &[(&'static str, &'static str)]) -> (Tailscale, Arc<Mutex<Tail>>) {
    let f = Arc::new(Mutex::new(Tail { web: web.iter().copied().collect(), prefs: "{}".into(), ..Tail::default() }));
    let mut t = Tailscale::new(8787);
    let me = f.clone();
    t.run = Box::new(move |_, a| {
        let mut f = me.lock();
        let c = a.join(" ");
        match c.as_str() {
            "status --json" => return (STATUS.into(), Ok(())),
            "debug prefs" => return (f.prefs.clone(), Ok(())),
            "serve status --json" => {
                let l: Vec<String> = f
                    .web
                    .iter()
                    .map(|(p, to)| format!(r#""pc.tail1.ts.net:{p}":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{to}"}}}}}}"#))
                    .collect();
                return (format!(r#"{{"Web":{{{}}}}}"#, l.join(",")), Ok(()));
            }
            _ => {}
        }
        f.calls.push(c.clone());
        if let Some((out, ok)) = f.bg {
            return (out.into(), if ok { Ok(()) } else { Err(err("killed")) });
        }
        f.web.insert(if c.contains("--http=80") { "80" } else { "443" }, "8787");
        (String::new(), Ok(()))
    });
    t.probe = Box::new(|_, _, _| Ok(()));
    (t, f)
}

#[test]
fn tailscale() {
    let (mut x, f) = tail(&[]);
    let s = x.state();
    assert!(s.url == "https://pc.tail1.ts.net" && !s.serving && s.problem.is_empty(), "{s:?}");
    assert_eq!(x.serve().unwrap(), None);
    assert!(f.lock().web["443"] == "8787" && f.lock().web["80"] == "8787");
    let s = x.state();
    assert!(s.serving && s.plain, "{s:?}");
    assert!(x.diagnose().contains("Quét mã QR"), "{}", x.diagnose());
    f.lock().prefs = r#"{"ShieldsUp":true}"#.into();
    assert!(x.diagnose().contains("Allow incoming"));
    f.lock().prefs = "{}".into();
    x.probe = Box::new(|_, _, _| Err(err("no certificate")));
    assert!(x.diagnose().contains("no certificate"));

    let (x, f) = tail(&[("443", "3000")]);
    assert!(x.serve().is_err() && f.lock().calls.is_empty(), "đè dịch vụ khác");
    let (x, f) = tail(&[("80", "3000")]);
    x.serve().unwrap();
    assert!(f.lock().web["80"] == "3000" && f.lock().web["443"] == "8787");
    let (x, f) = tail(&[]);
    f.lock().bg = Some(("To enable, visit:\n\n  https://login.tailscale.com/f/serve?node=abc\n", false));
    assert_eq!(x.serve().unwrap().unwrap(), "https://login.tailscale.com/f/serve?node=abc");
    f.lock().bg = Some(("access denied", false));
    assert!(x.serve().is_err(), "giấu lỗi");
}

#[test]
fn plain_http_redirects() {
    let x = start_with(Pc::new(300, 200), |s| s.tail = tail(&[("443", "8787")]).0);
    for host in ["pc", HOST] {
        // gõ tên ngắn cũng được
        let w = x.call("GET", "/", "", &with(with(remote(), "Host", host), "X-Forwarded-Proto", ""));
        assert!(w.code == 302 && w.headers.get("Location") == "https://pc.tail1.ts.net/", "{host} {}", w.code);
    }
    let w = x.call("GET", "/", "", &remote());
    assert!(w.code == 200 && w.text().contains("<canvas") && !w.text().contains("{{version}}"));
}

#[test]
fn scroll_at() {
    let x = start();
    let k = with_key(&x.pair("x"));
    x.pc.0.lock().scroll = SCROLL_YES;
    let r = x.call("GET", "/api/scroll?mon=0&x=0.5&y=1", "", &k);
    assert!(r.code == 200 && r.text().trim() == r#""yes""#, "{}", r.text());
    assert_eq!(x.pc.0.lock().asked, (150, 199));
    for q in ["", "mon=9&x=0&y=0", "mon=0&x=NaN&y=0", "mon=0&x=2&y=0"] {
        assert_eq!(x.call("GET", &format!("/api/scroll?{q}"), "", &k).code, 400, "{q}");
    }
    assert_eq!(x.call("GET", "/api/scroll?mon=0&x=0&y=0", "", &remote()).code, 401);
}

#[test]
fn shortcuts() {
    let x = start();
    let k = with_key(&x.pair("x"));
    let get = || x.call("GET", "/api/shortcuts", "", &k).text().trim().to_string();
    let save = |b: &str| x.call("POST", "/api/shortcuts", b, &k).code;
    assert!(get().contains("Chép") && check_shortcuts(&first_shortcuts()).is_ok());
    let one = r#"[{"name":"Lưu","keys":["ctrl","s"]}]"#;
    assert_eq!(save(one), 204);
    assert_eq!(get(), one);
    for bad in [r#"[{"name":"x","keys":["nope"]}]"#, r#"[{"name":"x","keys":[]}]"#, "{"] {
        assert_eq!(save(bad), 400, "{bad}");
    }
    assert_eq!(save("[]"), 204);
    assert_eq!(get(), "[]");
}

#[test]
fn pick() {
    let all = [mode(800, 600), mode(1920, 1080), mode(1920, 1080), mode(2560, 1080), mode(1234, 777), mode(1080, 1920)];
    let got = pick_modes(&all, mode(1234, 777), mode(2560, 1080));
    let want = [ScreenMode { best: true, ..mode(2560, 1080) }, mode(1920, 1080), mode(1080, 1920), mode(1234, 777)];
    assert_eq!(got.list, want);
}

#[test]
fn trials() {
    let did = Arc::new(Mutex::new(Vec::<String>::new()));
    let change = |n: &'static str| {
        let did = did.clone();
        move || {
            did.lock().push(format!("try{n}"));
            let (a, b) = (did.clone(), did.clone());
            Ok(ModeChange {
                keep: Box::new(move || {
                    a.lock().push(format!("keep{n}"));
                    Ok(())
                }),
                undo: Box::new(move || {
                    b.lock().push(format!("undo{n}"));
                    Ok(())
                }),
            })
        }
    };
    let m = ModeTrials::default();
    m.start(change("1"), ms(20)).unwrap();
    eventually("tự quay về", || did.lock().len() == 2);
    assert!(m.finish(true).is_err());
    m.start(change("2"), secs(60)).unwrap();
    m.start(change("3"), ms(60)).unwrap();
    m.finish(true).unwrap();
    sleep(120);
    assert_eq!(did.lock().join(" "), "try1 undo1 try2 undo2 try3 keep3");
}

#[test]
fn set_mode_over_network() {
    let x = start();
    let k = with_key(&x.pair("x"));
    let run = |b: &str| x.call("POST", "/api/display", b, &k).code;
    assert_eq!(x.call("POST", "/api/display", r#"{"do":"try","w":1280,"h":720}"#, &remote()).code, 401);
    assert_eq!(run(r#"{"do":"try","w":999,"h":720}"#), 409);
    assert_eq!(run(r#"{"do":"try","w":1280,"h":720}"#), 204);
    assert_eq!(run(r#"{"do":"keep"}"#), 204);
    assert_eq!(run(r#"{"do":"keep"}"#), 409, "giữ hai lần");
    assert_eq!(x.pc.take(), "mode1280 × 720 keep");
}

#[test]
fn share() {
    let x = start();
    let (key, other) = (x.pair("x"), x.pair("y"));
    let (mine, theirs) = (with_key(&key), with_key(&other));
    let app = with(remote(), "Origin", "");
    let tick = "ab".repeat(16);
    let up = format!("/api/share/photos?t={tick}");
    let ask = format!("/api/share?t={tick}");
    let body = format!(r#"{{"ticket":"{tick}"}}"#);
    let code = |want: u16, method: &str, path: &str, b: &[u8], h: &Head| {
        let r = x.call(method, path, b, h);
        assert_eq!(r.code, want, "{method} {path}: {}", r.text());
        r
    };
    code(403, "POST", &up, b"x", &app); // chưa có mã
    code(401, "POST", "/api/share", body.as_bytes(), &remote());
    code(403, "POST", "/api/share", body.as_bytes(), &with(mine.clone(), "Origin", ""));
    code(400, "POST", "/api/share", br#"{"ticket":"../x"}"#, &mine);
    code(204, "POST", "/api/share", body.as_bytes(), &mine);
    code(403, "POST", &up, b"x", &with(remote(), "Origin", "https://evil.example"));
    code(400, "POST", &up, b"", &app);
    assert!(code(200, "GET", &ask, b"", &mine).text().contains("không gửi ảnh"));

    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (n, b) in [("../../a.heic", &b"\x00\x00\x00\x18ftypheic...."[..]), ("__MACOSX/._a", b"x"), ("b.jpg", b"\xff\xd8\xff\xe0abc")] {
        z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    let z = z.finish().unwrap().into_inner();
    code(200, "POST", &up, &z, &app);
    code(403, "POST", &up, b"lan hai", &app);
    let got = code(200, "GET", &ask, b"", &mine).text();
    assert!(got.contains(r#""ready""#) && got.contains(r#""count":2"#), "{got}");
    assert!(code(200, "GET", &ask, b"", &theirs).text().contains("gone"));
    code(404, "GET", &format!("/api/share/photo?n=0&t={tick}"), b"", &theirs);
    code(404, "GET", &format!("/api/share/photo?n=2&t={tick}"), b"", &mine);
    let r = code(200, "GET", &format!("/api/share/photo?n=0&t={tick}"), b"", &mine);
    assert!(r.headers.get("Content-Type") == "image/heic" && r.text().contains("ftypheic"));
    let kept = || std::fs::read_dir(x.dir.join("d/Clip")).map_or(0, |l| l.count());
    assert_eq!(kept(), 1);
    code(204, "POST", "/api/share/end", body.as_bytes(), &mine);
    assert_eq!(kept(), 0, "còn ảnh sau khi lấy xong");

    // Mã cũ hết hạn, và mã của thiết bị đã gỡ không dùng được.
    code(204, "POST", "/api/share", body.as_bytes(), &mine);
    x.s.shares.lock().list.get_mut(&tick).unwrap().born = ago(crate::share::SHARE_LIFE.as_secs() + 1);
    code(403, "POST", &up, b"x", &app);
    code(204, "POST", "/api/share", body.as_bytes(), &mine);
    let id = x.s.devices.snapshot().1.iter().find(|d| d.name == "x").unwrap().id.clone();
    x.s.devices.remove(&id).unwrap();
    code(403, "POST", &up, b"x", &app);
}
