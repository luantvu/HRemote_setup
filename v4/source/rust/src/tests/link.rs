use super::*;
use crate::account::why_not;
use crate::client::{unpack, Ahead, CLIP_EVENT};
use crate::clipboard::dib_frame;
use crate::input::{event, Event};
use crate::net::Client;
use crate::screen::{pack, FrameHead};
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(deprecated)]
fn ring() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub const TWO: &str = r#"{"BackendState":"Running","Self":{"DNSName":"pc.tail1.ts.net.","UserID":7,"TailscaleIPs":["100.64.0.1"]},
"User":{"7":{"LoginName":"a@example.com"},"8":{"LoginName":"b@example.com"}},
"Peer":{"x":{"DNSName":"laptop.tail1.ts.net.","OS":"windows","UserID":7,"TailscaleIPs":["100.64.0.2"],"Online":true},
"y":{"DNSName":"theirs.tail1.ts.net.","OS":"windows","UserID":8,"TailscaleIPs":["100.64.0.3"],"Online":true},
"z":{"DNSName":"phone.tail1.ts.net.","OS":"iOS","UserID":7,"TailscaleIPs":["100.64.0.4"],"Online":true}}}"#;

/// Máy đích thật trong mạng Tailscale giả có hai tài khoản.
pub fn target(pc: Pc) -> Rig {
    start_with(pc, |s| s.tail.run = Box::new(|_, _| (TWO.into(), Ok(()))))
}

#[test]
fn join_same_account() {
    let x = target(Pc::new(64, 64));
    let ctx = Ctx::new();
    for (from, login) in [
        ("100.64.0.3", "b@example.com"), // tài khoản khác
        ("100.64.0.3", "a@example.com"), // địa chỉ không thuộc tài khoản
        ("100.64.0.9", "a@example.com"),
    ] {
        assert_eq!(x.connect(from, login).enter(&ctx, "").unwrap_err().kind, Kind::NeedCode, "{from} {login}");
    }
    let mine = x.connect("100.64.0.2", "a@example.com");
    for _ in 0..2 {
        mine.enter(&ctx, "").unwrap(); // vào lại thì thay khóa, không thêm dòng
    }
    let (code, list) = x.s.devices.snapshot();
    assert!(list.len() == 1 && list[0].node == "laptop.tail1.ts.net");
    let img = Mutex::new(Frame::default());
    let look = || mine.frame(&ctx, &img, 0, 0, false);
    look().unwrap();
    assert_eq!(img.lock().w, 64);
    // Bị gỡ thì mất quyền ngay và phải nhập mã mới vào lại được.
    x.s.devices.remove(&list[0].id).unwrap();
    assert_eq!(look().unwrap_err().kind, Kind::Unpaired);
    assert_eq!(mine.enter(&ctx, "").unwrap_err().kind, Kind::NeedCode);
    assert_eq!(devices(&x.dir.join("d/devices.json")).join("laptop.tail1.ts.net", "x").unwrap_err().kind, Kind::Removed, "quên máy đã gỡ sau khi mở lại");
    mine.enter(&ctx, &code).unwrap();
    mine.enter(&ctx, "").expect("nhập mã rồi vẫn không vào thẳng được");
    x.s.settings.change(|o| o.code_only = true).unwrap();
    assert_eq!(x.connect("100.64.0.2", "a@example.com").enter(&ctx, "").unwrap_err().kind, Kind::NeedCode);
}

#[test]
fn join_rejects_foreign_page() {
    let x = target(Pc::new(64, 64));
    let h = with(with(remote(), "X-Forwarded-For", "100.64.0.2"), "Origin", "https://evil.example");
    assert_eq!(x.call("POST", "/api/join", r#"{"name":"x"}"#, &h).code, 403);
}

#[test]
fn picture() {
    let pc = Pc::new(200, 130);
    for (i, p) in pc.0.lock().screen.pix.iter_mut().enumerate() {
        *p = (200 - i % 4 * 60) as u8;
    }
    let x = target(pc);
    let ctx = Ctx::new();
    let c = x.connect("100.64.0.2", "a@example.com");
    c.enter(&ctx, "").unwrap();
    let img = Mutex::new(Frame::default());
    let (head, changed) = c.frame(&ctx, &img, 0, 0, false).unwrap();
    assert!(!changed.is_empty());
    {
        let (a, b) = (img.lock(), x.pc.0.lock());
        for i in (0..a.pix.len()).filter(|i| i % 4 < 3) {
            assert!((a.pix[i] as i32 - b.screen.pix[i] as i32).abs() <= 4, "màu sai ở {i}");
        }
    }
    x.pc.0.lock().screen.pix[(100 * 200 + 150) * 4] ^= 255;
    let (_, changed) = c.frame(&ctx, &img, head.seq, 0, false).unwrap();
    assert!(changed.len() == 1 && changed[0] != rect(0, 0, 200, 130), "{changed:?}");
}

#[test]
fn pictures_ahead() {
    let x = target(Pc::new(640, 256));
    let ctx = Ctx::new();
    let c = x.connect_far("100.64.0.2", "a@example.com", 60);
    c.enter(&ctx, "").unwrap();
    let on = Arc::new(AtomicBool::new(true));
    let (pc, go_on) = (x.pc.clone(), on.clone());
    let t = std::thread::spawn(move || {
        for n in 0u32.. {
            pc.fill(rect(0, 0, 640, 40), [(n * 40) as u8; 3]);
            if !go_on.load(Ordering::SeqCst) {
                return;
            }
            sleep(10);
        }
    });
    let img = Mutex::new(Frame::default());
    let count = |f: &mut dyn FnMut()| {
        let (from, mut n) = (Instant::now(), 0);
        while from.elapsed() < ms(1200) {
            f();
            n += 1;
        }
        n
    };
    let mut seq = 0;
    let one = count(&mut || seq = c.frame(&ctx, &img, seq, 0, false).unwrap().0.seq);
    let (mut a, mut seq) = (Ahead::default(), 0);
    let many = count(&mut || {
        let h = c.next(&ctx, &mut a, &img, seq, 0, false).unwrap().0;
        assert!(seq == 0 || h.seq == seq + 1, "sai thứ tự: {seq} rồi {}", h.seq);
        seq = h.seq;
    });
    println!("từng hình {one}, xin trước {many}");
    assert!(many * 2 > one * 5, "từng hình {one}, xin trước {many}");
    on.store(false, Ordering::SeqCst);
    t.join().unwrap();
    // Yên rồi thì hình phải đúng và đủ nét.
    for _ in 0..8 {
        seq = c.next(&ctx, &mut a, &img, seq, 0, false).unwrap().0.seq;
        if img.lock().pix.iter().zip(&x.pc.0.lock().screen.pix).enumerate().all(|(i, (a, b))| i % 4 == 3 || a.abs_diff(*b) <= 4) {
            return;
        }
    }
    panic!("hình cuối không khớp");
}

#[test]
fn clipboard() {
    let x = target(Pc::new(64, 64));
    let ctx = Ctx::new().with_cancel();
    {
        let mut f = x.pc.0.lock();
        f.clip_seq = 5;
        f.clip = Clip::text("có từ trước");
    }
    let c = x.connect("100.64.0.2", "a@example.com");
    assert_eq!(c.wait_clip(&ctx, 0).unwrap_err().kind, Kind::Unpaired);
    c.enter(&ctx, "").unwrap();
    let (v, seq) = c.wait_clip(&ctx, 0).unwrap();
    assert!(v.is_none() && seq == 5, "nội dung cũ bị gửi đi");
    let pc = x.pc.clone();
    let t = std::thread::spawn(move || {
        sleep(50);
        let mut f = pc.0.lock();
        f.clip = Clip::text("mới chép");
        f.clip_seq = 6;
    });
    let (v, seq) = c.wait_clip(&ctx, seq).unwrap();
    t.join().unwrap();
    assert!(v.unwrap().text == "mới chép" && seq == 6);
    // Chữ chép sang phải tới trước phím bấm sau đó.
    let (c2, ctx2) = (c.clone(), ctx.clone());
    let t = std::thread::spawn(move || c2.pump(&ctx2, &|e| panic!("{e}")));
    let ev = |t: &str, s: &str, k: &str| Event { s: s.into(), k: k.into(), ..event(t) };
    c.push(0, [ev("text", "a", ""), ev(CLIP_EVENT, "đoạn\nchép", ""), ev("keydown", "", "v")]);
    eventually("phím V", || x.pc.0.lock().log.iter().any(|l| l == "k56true"));
    let got = x.pc.take();
    assert!(got.find("chép").unwrap() < got.find("k56true").unwrap(), "{got}");
    let mut pic = Frame::new(3, 2);
    pic.pix[..2].copy_from_slice(&[10, 20]);
    c.send_clip(&ctx, &Clip::image(pic)).unwrap();
    let im = x.pc.0.lock().image.clone().unwrap();
    assert!(im.w == 3 && im.pix[..2] == [10, 20], "{im:?}");
    ctx.cancel();
    t.join().unwrap();
}

#[test]
fn unpack_rejects_bad_sizes() {
    for (w, h, rects) in [(100000, 100000, vec![]), (10, 10, vec![[5, 5, 10, 10, 0]]), (10, 10, vec![[-1, 0, 2, 2, 0]]), (10, 10, vec![[0, 0, 2, 2, 99]])] {
        let b = pack(&FrameHead { w, h, rects, ..FrameHead::default() }, &[]).unwrap();
        assert!(unpack(&b).is_err());
    }
    assert!(unpack(&[]).is_err() && unpack(&[0, 0, 1, 0, 1]).is_err());
}

#[test]
fn dib() {
    let want = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
    let mut b = vec![0u8; 40 + 16];
    (b[0], b[4], b[8], b[12], b[14]) = (40, 2, 2, 1, 24);
    b[40..54].copy_from_slice(&[7, 8, 9, 10, 11, 12, 0, 0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(dib_frame(&b).unwrap().pix, want);
    assert!(dib_frame(&b[..50]).is_none() && dib_frame(&[]).is_none(), "nhận ảnh thiếu dữ liệu");
}

// Mỗi kiểu hỏng thật trên đường tới máy đích phải ra đúng lời hướng dẫn.
#[test]
fn why() {
    use rustls::pki_types::PrivatePkcs8KeyDer;
    let run = |at: SocketAddr, wait: Duration| {
        let mut c = Client::to("127.0.0.1");
        c.handshake = ms(200);
        let r = c.get(&Ctx::new().with_timeout(wait), &format!("https://pc.tail1.ts.net:{}/", at.port()));
        why_not(r.err().as_ref()).0
    };
    let (_mute, mute) = listen(); // nhận kết nối nhưng không bắt tay TLS
    let closed = listen().1;
    assert_eq!(run(closed, secs(1)), "Chưa bật kết nối");
    assert_eq!(run(mute, secs(1)), "Chưa có chứng chỉ HTTPS");
    assert_eq!(run(mute, ms(50)), "Không trả lời");

    // Chứng chỉ tự ký, không ai xác nhận.
    let me = rcgen::generate_simple_self_signed(vec![HOST.to_string()]).unwrap();
    let conf = rustls::ServerConfig::builder_with_provider(ring())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![me.cert.der().clone()], PrivatePkcs8KeyDer::from(me.signing_key.serialize_der()).into())
        .unwrap();
    let (ln, at) = listen();
    std::thread::spawn(move || {
        while let Ok((mut s, _)) = ln.accept() {
            let mut c = rustls::ServerConnection::new(Arc::new(conf.clone())).unwrap();
            let _ = c.complete_io(&mut s);
        }
    });
    assert_eq!(run(at, secs(2)), "Chứng chỉ không hợp lệ");
}

/// Địa chỉ đầu đứng im như ::1 trên Windows thì vẫn phải nối được ngay qua địa chỉ sau.
#[test]
fn slow_address_does_not_block() {
    let at = |s: &str| s.parse::<std::net::SocketAddr>().unwrap();
    let (slow, good, shut) = (at("[::1]:1"), at("127.0.0.1:1"), at("127.0.0.2:1"));
    let connect = move |a: std::net::SocketAddr| {
        if a == slow {
            sleep(2000);
        }
        if a == good { Ok(a) } else { Err(err("đóng")) }
    };
    let race = |l: &[_]| crate::net::race(l.to_vec(), &Ctx::new(), connect);
    let from = Instant::now();
    assert_eq!(race(&[slow, good]).unwrap().unwrap(), good);
    assert_eq!(race(&[shut, good]).unwrap().unwrap(), good);
    assert_eq!(race(&[shut, slow, good]).unwrap().unwrap(), good);
    assert!(from.elapsed() < ms(1500), "chờ địa chỉ hỏng quá lâu");
    assert!(race(&[shut, slow]).unwrap().is_err() && race(&[]).is_none());
}
