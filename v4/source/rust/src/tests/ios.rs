//! Máy đích giả cho ứng dụng iPad chạy trên máy mô phỏng (xem ios/):
//! `HREMOTE_IOS_DEMO=8799 cargo test --lib ios_demo -- --nocapture`. Mã ghép luôn là 12345678.

use super::*;
use crate::stream::{Packet, Video};

/// Phát lại đoạn phim mẫu thay cho bộ nén thật.
struct Film(Arc<Vec<Packet>>, usize);

impl Video for Film {
    fn encode(&mut self, _: &[u8], key: bool) -> Res<Vec<Packet>> {
        if key {
            self.1 = 0;
        }
        let p = &self.0[self.1 % self.0.len()];
        self.1 += 1;
        Ok(vec![Packet { key: p.key, data: p.data.clone() }])
    }
    fn name(&self) -> String {
        "phim mẫu".into()
    }
}

/// Cắt phim Annex B thành từng hình: mỗi hình kết thúc ở một mảnh ảnh (kiểu 1 hoặc 5).
fn cut(b: &[u8]) -> Vec<Packet> {
    let mut at: Vec<usize> = memchr::memmem::find_iter(b, &[0, 0, 1]).collect();
    at.push(b.len());
    let (mut out, mut from) = (vec![], 0);
    for w in at.windows(2) {
        let kind = b[w[0] + 3] & 31;
        if kind == 1 || kind == 5 {
            let mut end = w[1];
            if end < b.len() && b[end - 1] == 0 {
                end -= 1; // số 0 thừa thuộc mã mở đầu 4 byte của hình sau
            }
            out.push(Packet { key: kind == 5, data: b[from..end].to_vec() });
            from = end;
        }
    }
    out
}

const FILM: &[u8] = include_bytes!("../../../ios/demo.h264");

#[test]
fn film_is_whole() {
    let l = cut(FILM);
    assert_eq!((l.len(), l.iter().filter(|p| p.key).count(), l[0].key), (120, 1, true));
    assert_eq!(l.iter().map(|p| p.data.len()).sum::<usize>(), FILM.len());
}

#[test]
fn ios_demo() {
    let Ok(port) = std::env::var("HREMOTE_IOS_DEMO") else { return };
    let img = image::open("../ios/demo.png").unwrap().to_rgba8();
    let pc = Pc::new(img.width() as i32, img.height() as i32);
    {
        let mut f = pc.0.lock();
        for (d, s) in f.screen.pix.chunks_exact_mut(4).zip(img.pixels()) {
            d.copy_from_slice(&[s[2], s[1], s[0], 0]);
        }
        f.film = Some(Arc::new(cut(FILM)));
    }
    let r = start_with(pc.clone(), |_| ());
    go("đổi hình", move || {
        let mut n = 0u8;
        loop {
            sleep(16);
            n = n.wrapping_add(8);
            pc.fill(rect(0, 0, 32, 32), [n; 3]);
        }
    });
    let ln = TcpListener::bind(("127.0.0.1", port.parse().unwrap())).unwrap();
    let (s, pc) = (r.s.clone(), r.pc.clone());
    let _srv = Service::start(
        ln,
        Arc::new(move |q, w| {
            if q.path == "/demo/log" {
                return w.text(&pc.take());
            }
            if q.path == "/api/pair" {
                s.devices.m.lock().code = "12345678".into();
            }
            for (k, v) in remote() {
                if k != "Origin" || !q.header("Origin").is_empty() {
                    q.headers.set(&k, v); // như khi đi qua Tailscale
                }
            }
            s.handle(q, w);
            let c = w.headers.get("Set-Cookie").replace("; Secure", ""); // http://localhost không giữ cookie Secure
            if !c.is_empty() {
                w.set("Set-Cookie", c);
            }
        }),
        |_| (),
    );
    println!("máy đích giả ở cổng {port}");
    loop {
        sleep(60_000);
    }
}

pub fn film(l: Arc<Vec<Packet>>) -> Box<dyn Video> {
    Box::new(Film(l, 0))
}
