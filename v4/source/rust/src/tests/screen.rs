use super::*;
use crate::client::unpack;
use crate::picture;
use crate::scale::{all_black, scale};
use crate::screen::{Ask, FrameHead, Viewer};
use image::GenericImageView;

/// Dựng lại màn hình từ các gói nhận được, như trang web làm.
#[derive(Default)]
struct View {
    head: FrameHead,
    img: image::RgbaImage,
}

impl View {
    fn apply(&mut self, b: &[u8]) {
        let (head, parts) = unpack(b).unwrap();
        self.head = head;
        if self.img.width() as i32 != self.head.w {
            self.img = image::RgbaImage::new(self.head.w as u32, self.head.h as u32);
        }
        for (r, p) in self.head.rects.iter().zip(parts) {
            let p = picture::open(p).unwrap();
            assert_eq!(p.dimensions(), (r[2] as u32, r[3] as u32));
            image::imageops::replace(&mut self.img, &p.to_rgba8(), r[0] as i64, r[1] as i64);
        }
    }
    fn near(&self, x: i32, y: i32, rgb: [i32; 3]) {
        let p = self.img.get_pixel(x as u32, y as u32).0;
        assert!((0..3).all(|i| (p[i] as i32 - rgb[i]).abs() < 12), "điểm {x},{y}: {p:?}, cần {rgb:?}");
    }
}

fn area(h: &FrameHead) -> i32 {
    h.rects.iter().map(|r| r[2] * r[3]).sum()
}

#[test]
fn updates() {
    for fast in [false, true] {
        let pc = Pc::new(1000, 700);
        let v = Viewer::default();
        let mut out = View::default();
        let next = |out: &mut View, seq: i64| {
            out.apply(&v.poll(&Ctx::new(), &pc, &Ask { seq, fast, caret: true, ..Ask::default() }).unwrap());
        };
        let step = if fast { 2 } else { 1 };
        next(&mut out, 0);
        assert!(out.head.caret.is_none());
        pc.0.lock().caret = Some(rect(500, 340, 2, 20));
        pc.fill(rect(640, 384, 300, 128), [200, 30, 10]);
        let seq = out.head.seq;
        next(&mut out, seq);
        out.near(800 / step, 450 / step, [10, 30, 200]);
        out.near(100 / step, 100 / step, [0, 0, 0]);
        let c = out.head.caret.unwrap();
        assert_eq!((c.x, c.y), (0.5, 0.5));
        assert!(out.head.rects.len() == 1 && out.head.rects[0][2] * step <= 384, "gửi thừa {:?}", out.head.rects);
        pc.fill(rect(999, 699, 1, 1), [255, 255, 255]);
        let seq = out.head.seq;
        next(&mut out, seq);
        assert_eq!(out.head.rects.len(), 1, "ô ở mép");
        next(&mut out, 12345); // gói trước bị rơi
        assert_eq!(area(&out.head), out.head.w * out.head.h, "mất gói mà không gửi đủ ảnh");
        pc.0.lock().locked = true;
        let seq = out.head.seq;
        next(&mut out, seq);
        assert!(out.head.locked && out.head.seq == 0);
    }
}

// Trang xin trước nhiều hình: các lần xin tới lộn xộn vẫn được trả lời đúng thứ tự và chỉ
// gửi phần thay đổi; xin sau một hình bị mất thì nhận đủ ảnh.
#[test]
fn ahead() {
    let pc = Pc::new(640, 640);
    let v = Viewer::default();
    let poll = |ctx: &Ctx, seq: i64| v.poll(ctx, &pc, &Ask { seq, ..Ask::default() }).map(|b| unpack(&b).unwrap().0);
    let first = poll(&Ctx::new(), 0).unwrap().seq;
    let mut got = vec![];
    std::thread::scope(|sc| {
        let mut l = vec![];
        for i in [2, 1, 0] {
            l.push(sc.spawn(move || poll(&Ctx::new(), first + i).unwrap()));
            sleep(20);
        }
        for i in 1..=3 {
            pc.fill(rect(0, 0, 64, 1), [50 * i; 3]);
            sleep(120);
        }
        got = l.into_iter().rev().map(|x| x.join().unwrap()).collect::<Vec<_>>();
    });
    for (i, h) in got.iter().enumerate() {
        assert!(h.seq == first + i as i64 + 1 && h.rects.len() == 1 && h.rects[0][2] == 64, "hình {i}: {h:?}");
    }
    let gone = Ctx::new().with_cancel();
    gone.cancel();
    assert!(poll(&gone, got[2].seq).is_err(), "lần xin đã bỏ vẫn được trả lời");
    let from = Instant::now();
    let h = poll(&Ctx::new(), got[2].seq + 1).unwrap(); // hình ngay trước không bao giờ được xin
    assert!(h.rects[0][2] == 640 && from.elapsed() < secs(2), "mất một hình mà không nhận đủ ảnh");
}

// Đang cuộn thì hình giảm nét, vị trí vẫn theo cỡ đủ; đứng yên thì có lại bản nét.
#[test]
fn soft_while_moving() {
    let pc = Pc::new(1024, 768);
    let v = Viewer::default();
    let mut seq = 0;
    let mut poll = || {
        let b = v.poll(&Ctx::new(), &pc, &Ask { seq, soft: true, ..Ask::default() }).unwrap();
        let (h, parts) = unpack(&b).unwrap();
        seq = h.seq;
        let half: i32 =
            h.rects.iter().zip(parts).filter(|(r, p)| (picture::look(p).unwrap().1 as i32) < r[2]).map(|(r, _)| r[2] * r[3]).sum();
        (h, half)
    };
    poll();
    for i in 0..3u8 {
        pc.fill(rect(0, 0, 1024, 640), [60 * i + 50, 0, 0]);
        let (h, half) = poll();
        assert!(h.w == 1024 && (half > 0) == (i > 0), "lần {i}: {half}");
    }
    let (h, half) = poll(); // không có gì đổi: bản nét của đúng vùng đó
    assert_eq!((half, area(&h)), (0, 1024 * 640), "không trả bản nét");
}

// Windows báo có hình mới thì gửi ngay, không đợi tới nhịp dò kế tiếp.
#[test]
fn wakes_on_new_frame() {
    let pc = Pc::new(300, 200);
    let v = Viewer::default();
    let mut best = secs(3600);
    let mut seq = 0;
    for n in 0..4u8 {
        let sig = Signal::new();
        pc.0.lock().changed = Some(sig.clone());
        if seq == 0 {
            seq = unpack(&v.poll(&Ctx::new(), &pc, &Ask::default()).unwrap()).unwrap().0.seq;
        }
        sleep(1010); // đã yên lâu: đang dò thưa, 40 ms một lần
        let other = pc.clone();
        let t = std::thread::spawn(move || {
            sleep(50); // ngay sau một nhịp dò
            other.fill(rect(0, 0, 64, 64), [n * 40 + 9, 9, 9]);
            let at = Instant::now();
            sig.set();
            at
        });
        let b = v.poll(&Ctx::new(), &pc, &Ask { seq, ..Ask::default() }).unwrap();
        let now = Instant::now();
        let h = unpack(&b).unwrap().0;
        assert!(h.cost[2] == 1 && !h.rects.is_empty());
        seq = h.seq;
        best = best.min(now.saturating_duration_since(t.join().unwrap()));
    }
    assert!(best < ms(15), "gửi trễ {best:?}");
}

// Màn hình đang tắt cho hình đen: máy đích phải thử bật lại và báo cho máy xem.
#[test]
fn dark_screen_wakes() {
    let pc = Pc::new(64, 64);
    let v = Viewer::default();
    let ask = |seq| unpack(&v.poll(&Ctx::new(), &pc, &Ask { seq, ..Ask::default() }).unwrap()).unwrap().0;
    assert!(ask(0).dark && pc.0.lock().woken);
    pc.fill(rect(0, 0, 64, 64), [90; 3]);
    assert!(!ask(1).dark, "vẫn báo đen khi đã có hình");
}

#[test]
fn scales() {
    let mut f = Frame::new(256, 108);
    for (i, p) in f.pix.chunks_exact_mut(4).enumerate() {
        p[..3].copy_from_slice(if i % 256 >= 128 { &[0, 200, 255] } else { &[255, 200, 0] });
    }
    for (w, h) in [(256, 108), (126, 53), (400, 169), (31, 13), (1, 1)] {
        let mut all = vec![0u32; (w * h) as usize];
        scale(&mut all, rect(0, 0, w, h), &f, w, h);
        assert!(w <= 8 || all[0] == 0x00C8FF && all[all.len() - 1] == 0xFFC800, "{w}x{h}: {:06x}", all[0]);
        // Vẽ lại một phần phải ra đúng như vẽ cả hình.
        let c = rect(w / 3, h / 3, (w / 3).max(1), (h / 3).max(1));
        let mut part = vec![0u32; (c.w * c.h) as usize];
        scale(&mut part, c, &f, w, h);
        for (i, got) in part.iter().enumerate() {
            let i = i as i32;
            assert_eq!(*got, all[((c.y + i / c.w) * w + c.x + i % c.w) as usize], "{w}x{h} điểm {i}");
        }
    }
}

#[test]
fn black() {
    let mut f = Frame { w: 2, h: 1, pix: vec![0, 3, 0, 255, 0, 0, 0, 255] };
    assert!(all_black(&f) && !all_black(&Frame::default()));
    f.pix[5] = 40;
    assert!(!all_black(&f), "ảnh có màu bị coi là đen");
}
