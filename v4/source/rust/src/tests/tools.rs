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
    for path in ["/", "/api/info", "/api/screen", "/api/quit", "/api/clipboard", "/api/unlock"] {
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
