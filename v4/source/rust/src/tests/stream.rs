use super::*;
use crate::stream::{nv12, record, run, Head, Packet, Seen, Video};

struct Echo(i32);

impl Video for Echo {
    fn encode(&mut self, nv12: &[u8], key: bool) -> Res<Vec<Packet>> {
        self.0 += 1;
        Ok(vec![Packet { key, data: nv12[..4].to_vec() }])
    }
    fn name(&self) -> String {
        "giả".into()
    }
}

pub fn echo() -> Box<dyn Video> {
    Box::new(Echo(0))
}

/// Tách gói như ứng dụng iPad làm.
fn split(b: &[u8]) -> (serde_json::Value, Vec<u8>) {
    let n = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(b.len(), 8 + n(0) + n(4));
    (serde_json::from_slice(&b[8..8 + n(0)]).unwrap(), b[8 + n(0)..].to_vec())
}

#[test]
fn colours() {
    for (bgr, want) in [([0, 0, 0], [16, 128, 128]), ([255, 255, 255], [235, 128, 128]), ([0, 0, 255], [63, 102, 240]), ([255, 0, 0], [32, 240, 118])] {
        let mut f = Frame::new(7, 5);
        f.pix.chunks_exact_mut(4).for_each(|p| p[..3].copy_from_slice(&bgr));
        let mut out = vec![];
        nv12(&f, &mut out);
        assert_eq!(out.len(), 6 * 4 * 3 / 2);
        let got = [out[0], out[24], out[25]];
        assert!((0..3).all(|i| (got[i] as i32 - want[i]).abs() <= 2), "{bgr:?}: {got:?}, cần {want:?}");
        assert!(out[..24].iter().all(|&y| y == got[0]) && out[24..].chunks(2).all(|c| c == &got[1..]));
    }
}

#[test]
fn stream_sends_changes_and_waits_for_the_viewer() {
    let pc = Pc::new(64, 48);
    pc.0.lock().video = true;
    let (ctx, seen) = (Ctx::new().with_cancel(), Arc::new(Seen::default()));
    let got: Arc<Mutex<Vec<(serde_json::Value, Vec<u8>)>>> = Arc::default();
    let films = || got.lock().iter().filter(|x| !x.1.is_empty()).count();
    std::thread::scope(|sc| {
        let (c, p, s, g) = (ctx.clone(), pc.clone(), seen.clone(), got.clone());
        let t = sc.spawn(move || {
            run(&c, &p, 0, &s, || {}, &mut |b| {
                g.lock().push(split(b));
                Ok(())
            })
        });
        sleep(400);
        let rest = films();
        assert!((1..=5).contains(&rest), "hình đứng yên mà gửi {rest} lần");
        {
            let g = got.lock();
            assert!(g[0].0["key"] == true && g[0].0["w"] == 64 && g[0].0["area"] == "0,0,64,48", "{:?}", g[0]);
            assert!(g[1..].iter().all(|x| x.0["key"] == false));
        }
        // Không ai báo nhận: dừng lại ở số hình cho phép.
        for i in 0..40 {
            pc.fill(rect(0, 0, 64, 48), [i * 5 + 1; 3]);
            sleep(16);
        }
        assert_eq!(films(), 12, "gửi quá số hình bên xem kịp nhận");
        seen.set(12);
        sleep(150);
        assert!(films() > 12, "báo nhận rồi mà không gửi tiếp");
        seen.set(1000);
        pc.0.lock().locked = true;
        sleep(300);
        assert_eq!(got.lock().last().unwrap().0["locked"], true);
        pc.0.lock().locked = false;
        sleep(300);
        assert!(got.lock().iter().filter(|x| x.0["key"] == true).count() == 2, "hết khóa phải có hình đủ");
        ctx.cancel();
        assert_eq!(t.join().unwrap().unwrap_err().kind, Kind::Cancelled);
    });
}

#[test]
fn record_without_video() {
    let (h, b) = split(&record(&Head { seq: 3, ..Head::default() }, &[]));
    assert!(h["seq"] == 3 && b.is_empty() && h.get("locked").is_none());
}
