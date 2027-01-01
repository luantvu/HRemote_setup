use super::*;
use crate::scan::Scans;
use crate::server::VERSION;
use serde_json::{json, Value};

fn jpeg(w: u16, h: u16) -> Vec<u8> {
    let mut b = vec![];
    let px = vec![0u8; w as usize * h as usize];
    jpeg_encoder::Encoder::new(&mut b, 75).encode(&px, w, h, jpeg_encoder::ColorType::Luma).unwrap();
    b
}

struct Scan {
    x: Rig,
    k: Head,
    out: Dir,
}

fn scanner() -> Scan {
    let x = start();
    let out = Dir::new();
    let k = with_key(&x.pair("x"));
    let mut v = x.s.scans.get();
    v.folder = out.to_string_lossy().into();
    x.s.scans.set(v).unwrap();
    Scan { x, k, out }
}

impl Scan {
    fn send(&self, meta: Value, pages: &[&[u8]]) -> Got {
        let meta = meta.to_string();
        let mut parts = vec![("meta", "", "", meta.as_bytes())];
        parts.extend(pages.iter().map(|p| ("page", "p.jpg", "image/jpeg", *p)));
        let (kind, b) = multipart(&parts);
        self.x.call("POST", "/api/scan/save", b, &with(self.k.clone(), "Content-Type", &kind))
    }
    fn save(&self, id: &str, name: &str, pages: &[&[u8]]) -> Got {
        let words = json!([{"t": "Đất ở", "b": [0.1, 0.1, 0.3, 0.13]}, {"t": "hỏng", "b": [-1, 0, 9, 1]}]);
        let list: Vec<Value> = pages.iter().map(|_| json!({"paper": "A4", "words": words})).collect();
        self.send(json!({"id": id, "name": name, "pages": list}), pages)
    }
    fn names(&self) -> String {
        let mut l: Vec<String> = std::fs::read_dir(&*self.out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        l.sort();
        l.join("|")
    }
}

fn path(w: Got) -> PathBuf {
    assert_eq!(w.code, 200, "lưu không được: {}", w.text());
    serde_json::from_slice::<Value>(&w.body).unwrap()["path"].as_str().unwrap().into()
}

fn id(c: &str) -> String {
    c.repeat(16)
}

#[test]
fn save() {
    let s = scanner();
    let page = jpeg(210, 297);
    let at = path(s.save(&id("a"), "Biên bản: số 1/2", &[&page, &page]));
    assert_eq!(at, s.out.join("Biên bản_ số 1_2.pdf"));
    let b = read_file(&at);
    let copies = memchr::memmem::find_iter(&b, &page).count();
    assert!(b.starts_with(b"%PDF-") && b.ends_with(b"%%EOF\n") && copies == 2, "PDF không đủ hai trang nguyên vẹn");
    if let Ok(o) = std::process::Command::new("pdftotext").arg(&at).arg("-").output() {
        let t = String::from_utf8_lossy(&o.stdout);
        assert!(t.matches("Đất ở").count() == 2 && !t.contains("hỏng"), "lớp chữ sai: {t}");
    }
    assert_eq!(path(s.save(&id("a"), "khác", &[&page])), at, "gửi lại cùng một lần lưu mà tạo tệp mới");
    let second = path(s.save(&id("b"), "Biên bản: số 1/2", &[&page]));
    assert_eq!(second, s.out.join("Biên bản_ số 1_2 (2).pdf"));
    assert_eq!(read_file(&at), b, "đã đè tệp cũ");
    assert_eq!(s.names().split('|').count(), 2, "còn sót tệp tạm: {}", s.names());
}

#[test]
fn images_and_faults() {
    let s = scanner();
    let page = jpeg(40, 30);
    let mut v = s.x.s.scans.get();
    v.images = true;
    s.x.s.scans.set(v).unwrap();
    assert_eq!(s.save(&id("c"), "Ảnh", &[&page, "không phải ảnh".as_bytes()]).code, 409);
    assert_eq!(s.names(), "", "lưu hỏng mà còn sót tệp");
    // Lần gửi lại sau khi hỏng dùng cùng mã và phải lưu được.
    path(s.save(&id("c"), "Ảnh", &[&page, &page]));
    for n in ["Ảnh - trang 1.jpg", "Ảnh - trang 2.jpg"] {
        assert_eq!(read_file(&s.out.join(n)), page);
    }
    std::fs::remove_dir_all(&*s.out).unwrap();
    assert_eq!(s.save(&id("d"), "x", &[&page]).code, 409, "nơi lưu đã mất mà không báo");
}

#[test]
fn replace() {
    let s = scanner();
    let page = jpeg(40, 30);
    let save = |i: &str, old: &str, images: bool, n: usize| {
        s.send(json!({"id": id(i), "name": "Hồ sơ", "replace": old, "images": images, "pages": vec![json!({}); n]}), &vec![&page[..]; n])
    };
    let file = |i: &str| s.x.call("GET", &format!("/api/scan/file?id={}", id(i)), "", &s.k);
    let at = path(save("a", "", false, 1));
    let w = file("a");
    assert!(w.code == 200 && w.body.starts_with(b"%PDF-"));
    // Khởi động lại vẫn nhớ, và cập nhật giữ nguyên tên.
    let again = Scans::load(&s.x.dir.join("d"));
    assert_eq!(again.get().folder, s.x.s.scans.get().folder);
    assert_eq!(path(save("b", &id("a"), false, 3)), at);
    assert_eq!(s.names(), "Hồ sơ.pdf");
    assert_eq!(file("a").code, 404, "mã cũ vẫn dùng được");
    path(save("c", &id("b"), true, 2));
    let two = "Hồ sơ - trang 1.jpg|Hồ sơ - trang 2.jpg";
    assert_eq!(s.names(), two);
    // Người dùng đã sửa tệp thì không được đụng vào.
    std::fs::write(s.out.join("Hồ sơ - trang 2.jpg"), "đã sửa").unwrap();
    assert_eq!(save("d", &id("c"), false, 1).code, 409);
    assert_eq!(s.names(), two, "đã đè tệp người dùng sửa");
}

#[test]
fn folders() {
    let s = scanner();
    let out = s.out.to_string_lossy().into_owned();
    let post = |p: &str, b: Value| s.x.call("POST", p, b.to_string(), &s.k);
    assert_eq!(post("/api/scan/folders", json!({"path": out, "name": "Hồ sơ"})).code, 200);
    std::fs::write(s.out.join("tệp.txt"), "").unwrap();
    let t = s.x.call("GET", &format!("/api/scan/folders?path={}", crate::http::escape(&out)), "", &s.k).text();
    assert!(t.contains("Hồ sơ") && !t.contains("tệp"), "{t}");
    assert_eq!(s.x.call("GET", "/api/scan/folders?path=..", "", &s.k).code, 400);
    let to = s.out.join("Hồ sơ").to_string_lossy().into_owned();
    assert_eq!(post("/api/scan/setup", json!({ "folder": to })).code, 200);
    let v = Scans::load(&s.x.dir.join("d")).get();
    assert!(v.folder == to && v.recent.len() >= 2, "không nhớ nơi lưu: {v:?}");
    assert_eq!(post("/api/scan/setup", json!({"folder": "/khong/co"})).code, 409);
}

#[test]
fn page() {
    let x = start();
    let get = |u: &str| x.call("GET", u, "", &remote());
    let w = get("/scan/");
    assert!(w.code == 200 && !w.text().contains("{{version}}") && w.headers.get("Content-Security-Policy").contains("wasm-unsafe-eval"));
    let w = get(&format!("/scan/ort.wasm?v={VERSION}"));
    let h = |n: &str| w.headers.get(n);
    assert!(h("Content-Encoding") == "gzip" && h("Content-Type") == "application/wasm" && h("Cache-Control").contains("immutable"));
    assert_eq!(get("/scan/scan.mjs").code, 200);
    assert_eq!(get("/scan/../server.go").code, 404, "ra ngoài thư mục scan");
}
