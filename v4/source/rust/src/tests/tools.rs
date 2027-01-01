use super::*;
use crate::tools::{token, TOOLS_HEADER};

fn rig() -> (Rig, Head) {
    let key = "ab".repeat(32);
    let file = std::env::temp_dir().join(format!("hremote-core-{}", random_hex(6)));
    std::fs::write(&file, format!("{key}\n")).unwrap();
    let x = start_with(Pc::new(300, 200), |s| s.core_key = Some(file));
    (x, head(&[("Host", "127.0.0.1"), (TOOLS_HEADER, &token(&key))]))
}

#[test]
fn only_the_core() {
    let (x, k) = rig();
    assert_eq!(x.call("GET", "/api/focus", "", &k).code, 200);
    assert_eq!(x.call("GET", "/scan/", "", &k).code, 200);
    for (name, h) in [("không có mã", local()), ("sai mã", with(k.clone(), TOOLS_HEADER, "abc")), ("như điện thoại", remote())] {
        assert_eq!(x.call("GET", "/api/focus", "", &h).code, 403, "{name}");
    }
    // Phần của nhân thì phần phụ không làm.
    for path in ["/", "/api/info", "/api/screen", "/api/quit", "/api/clipboard"] {
        assert_eq!(x.call("GET", path, "", &k).code, 404, "{path}");
    }
    let plain = start();
    let key = plain.pair("iPhone");
    assert_eq!(plain.call("GET", "/api/tools", "", &with_key(&key)).code, 404, "bản thường không có đường này");
}

#[test]
fn one_app() {
    let (x, k) = rig();
    x.pc.0.lock().area = rect(320, 10, 100, 80);
    assert_eq!(x.call("POST", "/api/apps", r#"{"do":"open","id":7,"w":400,"h":700,"wide":1.2}"#, &k).code, 204);
    assert_eq!(x.pc.take(), "fit7:400x700*1.2");
    let see = || serde_json::from_str::<serde_json::Value>(&x.call("GET", "/api/tools?app=7", "", &k).text()).unwrap();
    let v = see();
    assert_eq!(v["area"], serde_json::json!([320, 10, 100, 80]));
    assert_eq!(v["screen"], serde_json::json!([300, -50, 300, 200]), "cửa sổ nằm ở màn thứ hai");
    assert_eq!(v["held"], true);
    x.pc.0.lock().area = Rect::default();
    assert_eq!(see()["gone"], true);
}

#[test]
fn view_waits_for_change() {
    let (x, k) = rig();
    let see = |q: &str| serde_json::from_str::<serde_json::Value>(&x.call("GET", &format!("/api/view?{q}"), "", &k).text()).unwrap();
    let v = see("mon=1&cursor=1&caret=1");
    assert_eq!(v["screen"], serde_json::json!([300, -50, 300, 200]));
    assert_eq!(v["area"], v["screen"]);
    assert_eq!((&v["mon"], &v["monitors"]), (&1.into(), &2.into()));
    assert!(v["cursor"][0].as_f64().unwrap() < 0.0, "con trỏ đang ở màn kia");
    assert!(v["caret"].is_null());
    assert!(see("").get("cursor").is_none());

    let tag = see("")["tag"].as_str().unwrap().to_string();
    let pc = x.pc.clone();
    let from = Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(ms(300));
        pc.0.lock().asleep = true;
    });
    assert_eq!(see(&format!("tag={tag}"))["locked"], true);
    assert!(from.elapsed() > ms(250) && from.elapsed() < ms(1500), "trả lời ngay khi có thay đổi");
}

#[test]
fn view_of_one_app() {
    let (x, k) = rig();
    x.pc.0.lock().area = rect(320, 10, 100, 80);
    let see = || serde_json::from_str::<serde_json::Value>(&x.call("GET", "/api/view?app=7", "", &k).text()).unwrap();
    let v = see();
    assert_eq!((&v["app"], &v["mon"], &v["held"]), (&7.into(), &1.into(), &false.into()));
    assert_eq!((&v["area"], &v["screen"]), (&serde_json::json!([320, 10, 100, 80]), &serde_json::json!([300, -50, 300, 200])));
    x.pc.0.lock().area = Rect::default();
    let v = see();
    assert_eq!((&v["gone"], &v["mon"]), (&true.into(), &0.into()));
}

#[test]
fn input_and_shared_photos() {
    let (x, k) = rig();
    let json = with(k.clone(), "Content-Type", "application/json");
    let say = r#"{"mon":1,"area":"300,-50,300,200","events":[{"t":"move","x":0.5,"y":0.5},{"t":"down","b":0},{"t":"up","b":0}]}"#;
    assert_eq!(x.call("POST", "/api/input", say, &json).code, 204);
    assert!(x.pc.take().contains("450,50"), "toạ độ tính theo khung trang đang xem");
    let t = "ab".repeat(16);
    assert_eq!(x.call("POST", "/api/share", &format!(r#"{{"ticket":"{t}"}}"#), &json).code, 204);
    assert!(x.call("GET", &format!("/api/share?t={t}"), "", &k).text().contains("wait"));
    assert_eq!(x.call("POST", "/api/share/photos?t=1234", "x", &k).code, 403);
    assert_eq!(x.call("POST", &format!("/api/share/photos?t={t}"), "ảnh", &k).code, 200, "mã đúng thì được nhận");
}

#[test]
fn door_for_other_pcs() {
    let x = start_with(Pc::new(64, 64), |s| {
        s.core_key = Some("khong-co-khoa".into());
        s.tail.run = Box::new(|_, _| (link::TWO.into(), Ok(())));
    });
    x.s.settings.change(|o| o.code_only = true).unwrap();
    let ctx = Ctx::new();
    assert_eq!(x.connect("100.64.0.3", "b@example.com").enter(&ctx, "").unwrap_err().kind, Kind::NeedCode, "tài khoản khác");
    let mine = x.connect("100.64.0.2", "a@example.com");
    let img = Mutex::new(Frame::default());
    assert_eq!(mine.frame(&ctx, &img, 0, 0, false).unwrap_err().kind, Kind::Unpaired);
    mine.enter(&ctx, "").unwrap();
    mine.frame(&ctx, &img, 0, 0, false).unwrap();
    assert_eq!(img.lock().w, 64);
    mine.start_files(&ctx, 10).unwrap();
    for path in ["/", "/api/update", "/api/quit", "/api/shortcuts", "/scan/"] {
        assert_eq!(mine.send(&ctx, "GET", path, "", crate::net::Body::None).unwrap().status, 404, "{path}");
    }
    // Chương trình trên chính máy này không đi cửa này được.
    assert_eq!(x.call("GET", "/api/info", "", &local()).code, 403);
}

#[test]
fn door_opens_once() {
    let calls = Arc::new(Mutex::new(vec![]));
    let door = |web: &str| {
        let (web, c) = (web.to_string(), calls.clone());
        c.lock().clear();
        let mut t = crate::tailscale::Tailscale::new(1);
        t.run = Box::new(move |_, a| {
            c.lock().push(a.join(" "));
            (web.clone(), Ok(()))
        });
        t.open_door(7545, 17592).is_ok()
    };
    assert!(door(r#"{"Web":{"pc.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8787"}}}}}"#));
    assert_eq!(*calls.lock(), ["serve status --json", "serve --bg --https=7545 http://127.0.0.1:17592"]);
    assert!(door(r#"{"Web":{"pc.ts.net:7545":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:17592"}}}}}"#) && calls.lock().len() == 1);
    assert!(!door(r#"{"Web":{"pc.ts.net:7545":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#) && calls.lock().len() == 1);
}
