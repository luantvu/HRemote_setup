use super::*;
use crate::apps::{app_low, app_size, join_rects, AppStage};
use crate::borrow::SizeStage;
use crate::client::unpack;
use crate::display::ModeTrials;
use crate::screen::{Ask, FrameHead, Viewer};

#[test]
fn stage() {
    let x = start();
    let k = with_key(&x.pair("iPhone"));
    let run = |b: &str, code: u16, want: &str| {
        let w = x.call("POST", "/api/apps", b, &k);
        assert_eq!(w.code, code, "{b}: {}", w.text());
        assert_eq!(x.pc.take(), want, "{b}");
    };
    assert_eq!(x.call("GET", "/api/apps", "", &remote()).code, 401);
    let open = |id: i32| format!(r#"{{"do":"open","id":{id},"w":400,"h":700,"wide":1.2}}"#);
    run(&open(7), 204, "fit7:400x700*1.2");
    run(&open(7), 204, "fit7:400x700*1.2"); // mở bàn phím: chỉ đổi cỡ, không quên chỗ cũ
    run(&open(9), 204, "restore7 fit9:400x700*1.2");
    run(r#"{"do":"open","id":9,"w":0,"h":700,"wide":1.2}"#, 400, "");

    // Dừng đột ngột: lần chạy sau vẫn nhớ, và trả lại khi không ai dùng tiếp.
    let file = x.dir.join("d/app.json");
    let again = AppStage::new(Arc::new(x.pc.clone()), file.clone());
    let now = again.m.lock().now.clone().unwrap();
    assert!(again.holds(9) && now.set == rect(5, 6, 7, 8) && now.frame == rect(1, 2, 3, 4), "{now:?}");
    again.expire(secs(3600));
    assert_eq!(x.pc.take(), "", "trả cửa sổ quá sớm");
    again.expire(secs(0));
    assert_eq!(x.pc.take(), "restore9");
    assert!(!file.exists(), "còn tệp nhớ sau khi đã trả");

    run(r#"{"do":"close"}"#, 204, "restore9");
    run(r#"{"do":"close"}"#, 204, "");
    x.pc.0.lock().fit_err = Some(err("treo"));
    run(&open(5), 409, "fit5:400x700*1.2 restore5");

    x.pc.0.lock().zoom = ZOOM_SHIFT;
    run(r#"{"do":"bigger","id":7}"#, 204, "k11true k10true kbbtrue kbbfalse k10false k11false");
    run(r#"{"do":"smaller","id":7}"#, 204, "k11true kbdtrue kbdfalse k11false");
    x.pc.0.lock().zoom = ZOOM_WHEEL;
    run(r#"{"do":"bigger","id":7}"#, 204, "m150,150 k11true w0,120 k11false");
}

#[test]
fn picture() {
    let pc = Pc::new(300, 200);
    pc.0.lock().area = rect(40, 10, 100, 80);
    let v = Viewer::default();
    let get = |seq: i64, app: u64| -> FrameHead {
        let held = |id| id == 7;
        unpack(&v.poll(&Ctx::new(), &pc, &Ask { seq, app, held: Some(&held), ..Ask::default() }).unwrap()).unwrap().0
    };
    let h = get(0, 7);
    assert!((h.w, h.h, h.app, h.held, h.dark) == (100, 80, 7, true, false) && h.area == "40,10,100,80", "{h:?}");
    pc.0.lock().front = Some(AppWindow { id: 8, app: "Edge".into(), ..AppWindow::default() });
    let h = get(h.seq, 7);
    assert_eq!(h.front.as_ref().unwrap().id, 8);
    pc.0.lock().area = Rect::default();
    let h = get(h.seq, 7);
    assert!(h.gone && h.app == 0 && h.w == 300, "cửa sổ đóng phải về cả màn hình: {h:?}");
    let h = get(h.seq, 0);
    assert!(!h.gone && h.area == "0,0,300,200", "{h:?}");
}

#[test]
fn input() {
    let x = start();
    let k = with_key(&x.pair("iPhone"));
    let body = |a: &str| format!(r#"{{"mon":0,"area":"{a}","events":[{{"t":"move","x":0.5,"y":0.5}}]}}"#);
    for (a, want) in [("40,10,100,80", "m90,50"), ("-200,0,100,80", "m-150,40")] {
        assert_eq!(x.call("POST", "/api/input", body(a), &k).code, 204);
        assert_eq!(x.pc.take(), want);
    }
    for a in ["1,2,3", "0,0,0,5", "0,0,99999999,5", "x"] {
        assert_eq!(x.call("POST", "/api/input", body(a), &k).code, 409, "{a}");
        assert_eq!(x.pc.take(), "");
    }
}

#[test]
fn size() {
    let work = rect(0, 0, 1920, 1040);
    for (w, h, dpi, want) in [
        (400.0, 700.0, 96.0, (480, 840)),
        (400.0, 700.0, 144.0, (594, 1040)), // cao quá thì thu cả hai chiều
        (800.0, 330.0, 96.0, (960, 396)),
    ] {
        assert_eq!(app_size(work, w, h, 1.2, dpi), want);
    }
    assert_eq!(app_low(work, 400.0, 640.0, 600), 960);
    let got = join_rects(rect(100, 0, 400, 800), work, &[rect(50, 20, 100, 100), rect(450, 700, 200, 900)]);
    assert_eq!(got, rect(50, 0, 600, 1040));
}

/// Máy đích có màn hình gốc best, đang ở cỡ now, đã lưu cỡ saved.
#[derive(Clone)]
struct Sizer(Arc<Mutex<Sized_>>);
struct Sized_ {
    now: ScreenMode,
    saved: ScreenMode,
    all: Vec<ScreenMode>,
    deny: bool,
    sets: i32,
}
const FULL: ScreenMode = mode(2560, 1440);
const SMALL: ScreenMode = mode(1280, 720);
const PHONE: ScreenMode = mode(1920, 1080);

macro_rules! through {
    ($($f:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => { $(fn $f(&self, $($a: $t),*) -> $r { Pc::new(1, 1).$f($($a),*) })* };
}

impl Desktop for Sizer {
    fn modes(&self, mon: i32) -> Res<ScreenModes> {
        let m = self.0.lock();
        if mon == 0 { Ok(pick_modes(&m.all, m.now, FULL)) } else { Err(err("không có màn")) }
    }
    fn set_mode(&self, _: i32, m: ScreenMode) -> Res<ModeChange> {
        let mut d = self.0.lock();
        if d.deny {
            return Err(err("đang khóa"));
        }
        let old = std::mem::replace(&mut d.now, m);
        d.sets += 1;
        let (a, b) = (self.clone(), self.clone());
        Ok(ModeChange {
            keep: Box::new(move || {
                a.0.lock().saved = m;
                Ok(())
            }),
            undo: Box::new(move || {
                b.0.lock().now = old;
                Ok(())
            }),
        })
    }
    through! {
        monitors() -> Vec<Rect>; locked() -> bool; lock_state() -> LockState; unlock(r: bool) -> Res<()>; lock_screen() -> ();
        idle() -> Duration; capture(r: Rect, f: &mut Frame) -> Res<()>; changed() -> Option<Arc<Signal>>; cursor() -> (i32, i32);
        caret() -> Option<Rect>; focus() -> &'static str; scroll_at(x: i32, y: i32) -> &'static str; apps() -> Vec<AppWindow>;
        app_area(i: u64) -> Option<(Rect, Option<AppWindow>)>; app_place(i: u64) -> Res<AppPlace>;
        fit_app(i: u64, w: f64, h: f64, z: f64) -> Res<Rect>; restore_app(p: &AppPlace) -> Res<()>; app_zoom(i: u64) -> Res<(&'static str, Rect)>;
        move_to(x: i32, y: i32) -> Res<()>; button(b: i32, d: bool) -> Res<()>; wheel(x: i32, y: i32) -> Res<()>; key(k: u16, d: bool) -> Res<()>;
        type_text(t: &str) -> Res<()>; copy_text(t: &str) -> Res<()>; copy_image(f: &Frame) -> Res<()>; copy_files(p: &[PathBuf]) -> Res<()>;
        clear_clip() -> Res<()>; wake(f: bool) -> (); clip_seq() -> u32; read_clip() -> Res<Clip>;
    }
}

#[test]
fn phone_size() {
    use std::sync::atomic::AtomicBool;
    let dir = Dir::new();
    let file = dir.join("size.json");
    let d = Sizer(Arc::new(Mutex::new(Sized_ { now: FULL, saved: FULL, all: vec![mode(3840, 2160), FULL, PHONE, SMALL], deny: false, sets: 0 })));
    let busy = Arc::new(AtomicBool::new(false));
    let open = || {
        let b = busy.clone();
        SizeStage::new(Arc::new(d.clone()), ModeTrials::default(), file.clone(), move || b.load(Ordering::SeqCst))
    };
    let check = |what: &str, now: ScreenMode, saved: ScreenMode| {
        let m = d.0.lock();
        assert!(m.now.same(&now) && m.saved.same(&saved), "{what}: đang {}, đã lưu {}", m.now, m.saved);
    };
    let min = secs(60);
    let late = |z: &SizeStage| {
        {
            let mut m = z.m.lock();
            m.seen = ago(3600);
            m.again = None;
        }
        z.tick(min);
    };

    let z = open();
    z.touch(0, "1");
    z.tick(min);
    z.leave(secs(60));
    z.tick(min);
    check("vừa rời trang", PHONE, FULL);
    z.leave(secs(0));
    z.m.lock().told = ago(1);
    z.touch(0, "1"); // quay lại kịp
    z.tick(min);
    check("quay lại trang", PHONE, FULL);
    z.leave(secs(0));
    z.touch(0, "1"); // lần xin hình gửi trước lúc rời, tới muộn
    assert!(z.gone());
    z.tick(min);
    check("rời hẳn, không chờ cả phút", FULL, FULL);

    let z = open();
    z.touch(0, "");
    z.tick(min);
    check("máy Windows khác xem", FULL, FULL);
    z.touch(0, "1");
    z.tick(min);
    check("điện thoại vào", PHONE, FULL);
    {
        let mut m = d.0.lock(); // tự chọn cỡ khác giữa chừng
        (m.now, m.saved) = (SMALL, SMALL);
    }
    z.touch(0, "1");
    z.tick(min);
    check("giữ cỡ tự chọn", SMALL, SMALL);

    let z = open(); // HRemote dừng đột ngột rồi mở lại
    z.tick(min);
    check("vừa mở lại", SMALL, SMALL);
    d.0.lock().deny = true;
    late(&z);
    check("chưa trả được", SMALL, SMALL);
    d.0.lock().deny = false;
    z.tick(min);
    check("chưa tới lúc thử lại", SMALL, SMALL);
    late(&z);
    check("điều khiển xong", FULL, FULL); // cỡ gốc, không phải 3840 × 2160
    assert!(!file.exists(), "trả rồi mà còn nhớ");
    let n = d.0.lock().sets;
    late(&z);
    assert_eq!(d.0.lock().sets, n, "trả hai lần");

    busy.store(true, Ordering::SeqCst);
    z.touch(0, "1");
    z.tick(min);
    check("đang trình chiếu", FULL, FULL);
    busy.store(false, Ordering::SeqCst);
    z.tick(min);
    check("chiếu xong", PHONE, FULL);
    z.close(min);
    check("thoát HRemote", FULL, FULL);
    z.touch(0, "1"); // điện thoại còn xin hình trong lúc đang thoát
    z.tick(min);
    check("đang thoát", FULL, FULL);

    let z = open();
    z.touch(0, "1");
    z.tick(min);
    z.touch(0, "0");
    late(&z);
    check("tắt tự đổi cỡ", PHONE, FULL);
    {
        let mut m = d.0.lock();
        m.now = SMALL;
        m.all = vec![SMALL];
    }
    z.touch(0, "1");
    z.tick(min);
    late(&z);
    check("màn không nhận 1080", SMALL, FULL);
}
