use super::*;
use crate::present::area::*;
use crate::present::art::*;
use crate::present::seat::*;
use crate::present::*;
use image::{ImageFormat, Rgba, RgbaImage};
use std::io::{BufRead, BufReader, Cursor};
use std::sync::mpsc::{channel, Receiver, Sender};

fn outlet(key: &str, at: Rect, primary: bool) -> Outlet {
    Outlet { key: key.into(), name: key.to_uppercase(), at, primary }
}
fn laptop() -> Outlet {
    outlet("lap", rect(0, 0, 1920, 1080), true)
}
fn projector() -> Outlet {
    outlet("epson", rect(1920, 0, 1280, 800), false)
}
fn spare() -> Outlet {
    outlet("dell", rect(-1920, 0, 1920, 1080), false)
}

/// Một laptop có thể cắm thêm màn hình.
#[derive(Default)]
struct Plugs {
    now: String,
    extra: Vec<Outlet>,
    stuck: bool,
    sets: Vec<String>,
}
#[derive(Clone)]
struct Scr(Arc<Mutex<Plugs>>);

impl Scr {
    fn new(now: &str, extra: &[Outlet]) -> Scr {
        Scr(Arc::new(Mutex::new(Plugs { now: now.into(), extra: extra.to_vec(), ..Plugs::default() })))
    }
    fn plug(&self, l: &[Outlet]) {
        self.0.lock().extra = l.to_vec();
    }
}

impl Screens for Scr {
    fn outlets(&self) -> Vec<Outlet> {
        let f = self.0.lock();
        let mut l = vec![laptop()];
        if f.now == MODE_EXTEND {
            l.extend(f.extra.iter().cloned());
        }
        l
    }
    fn plugged(&self) -> Vec<String> {
        std::iter::once("lap".to_string()).chain(self.0.lock().extra.iter().map(|o| o.key.clone())).collect()
    }
    fn mode(&self) -> String {
        self.0.lock().now.clone()
    }
    fn set_mode(&self, m: &str) -> Res<()> {
        let mut f = self.0.lock();
        f.sets.push(m.into());
        if !f.stuck {
            f.now = m.into();
        }
        Ok(())
    }
}

/// Thay tiến trình con: nhận lệnh thật qua ống dẫn, báo sự kiện khi được bảo.
struct Child {
    say: Arc<Mutex<Option<Say>>>,
    orders: Receiver<StageOrder>,
}

fn die(s: &Mutex<Option<Say>>) {
    if let Some(say) = s.lock().take() {
        say(None);
    }
}

impl Child {
    fn tell(&self, e: StageEvent) {
        if let Some(say) = &*self.say.lock() {
            say(Some(e));
        }
    }
    fn die(&self) {
        die(&self.say);
    }
    fn order(&self) -> StageOrder {
        self.orders.recv_timeout(secs(5)).expect("tiến trình con không nhận được lệnh")
    }
}

struct Lines(Sender<Vec<u8>>);
impl Write for Lines {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.send(b.to_vec()).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn rig(scr: &Scr) -> (Arc<Presenter>, Receiver<Child>, Dir) {
    let dir = Dir::new();
    let (opened, list) = channel();
    let mut p = Presenter::new(
        &dir,
        Box::new(scr.clone()),
        Box::new(move |_, _, say| {
            let say = Arc::new(Mutex::new(Some(say)));
            let (tx, rx) = channel::<Vec<u8>>();
            let (to, orders) = channel();
            let me = say.clone();
            std::thread::spawn(move || {
                for b in rx {
                    for l in BufReader::new(&b[..]).lines() {
                        let o: StageOrder = serde_json::from_str(&l.unwrap()).unwrap();
                        let quit = o.quit;
                        let _ = to.send(o);
                        if quit {
                            die(&me);
                        }
                    }
                }
            });
            let k = say.clone();
            let _ = opened.send(Child { say, orders });
            Ok(Stage { orders: Some(Box::new(Lines(tx))), kill: Box::new(move || die(&k)) })
        }),
    );
    p.patience = ms(60);
    p.wait = ms(200);
    p.change(|o| o.on = true).unwrap();
    (Arc::new(p), list, dir)
}

fn ready(now: &str) -> (Scr, Arc<Presenter>, Receiver<Child>, Dir) {
    let scr = Scr::new(now, &[projector()]);
    let (p, l, d) = rig(&scr);
    (scr, p, l, d)
}

/// Giữ cho tiến trình con giả luôn báo sống.
fn beat(c: &Child) -> Arc<Signal> {
    let (say, off) = (c.say.clone(), Signal::new());
    let stop = off.clone();
    std::thread::spawn(move || {
        while !stop.wait(ms(20)) {
            if let Some(s) = &*say.lock() {
                s(Some(StageEvent::default()));
            }
        }
    });
    off
}

#[test]
fn off_does_nothing() {
    let x = start();
    let p = &x.s.present;
    assert!(!p.get().on && !p.active(), "phân hệ phải tắt sẵn");
    p.start().unwrap();
    assert!(!p.active());
    p.recall(true);
    p.stop();
    let n = std::fs::read_dir(x.dir.join("d")).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("present")).count();
    assert_eq!(n, 0, "đang tắt mà ghi tệp");
}

#[test]
fn picks_outlet() {
    assert!(pick_outlet(&[laptop()], "lap").is_none(), "không được chiếu lên màn hình chính");
    let all = [spare(), laptop(), projector()];
    assert_eq!(pick_outlet(&all, "epson"), Some(projector()));
    assert_eq!(pick_outlet(&all, "đã bỏ đi"), Some(spare()));
}

#[test]
fn restores_mode() {
    for before in ["clone", "internal", MODE_EXTEND] {
        let (scr, p, opened, dir) = ready(before);
        p.start().unwrap();
        let c = opened.recv().unwrap();
        assert_eq!(c.order().look, p.get().look);
        c.tell(StageEvent::default());
        eventually("đang chiếu", || p.status().0 == ShowState::On);
        assert!(scr.mode() == MODE_EXTEND && p.active());
        p.stop();
        assert!(scr.mode() == before && !p.active(), "trước là {before}, sau là {}", scr.mode());
        assert!(before != MODE_EXTEND || scr.0.lock().sets.is_empty(), "đổi chế độ thừa");
        assert!(read_record(&dir).is_none(), "còn sót dấu lần chiếu");
    }
}

#[test]
fn refuses() {
    let scr = Scr::new("internal", &[]);
    let (p, _, dir) = rig(&scr);
    assert_eq!(p.start().unwrap_err().text, no_projector().text);
    scr.plug(&[projector()]);
    scr.0.lock().stuck = true;
    assert_eq!(p.start().unwrap_err().text, no_extend().text);
    assert!(!p.active() && read_record(&dir).is_none());
    assert_eq!(scr.0.lock().sets, [MODE_EXTEND, "internal"], "chưa trả lại chế độ cũ");
}

#[test]
fn unplugged() {
    let (scr, p, opened, dir) = ready("clone");
    p.start().unwrap();
    let c = opened.recv().unwrap();
    c.tell(StageEvent { away: true, ..StageEvent::default() });
    eventually("báo bị rút", || p.status().0 == ShowState::Away);
    c.tell(StageEvent::default());
    eventually("hiện lại", || p.status().0 == ShowState::On);

    // Dừng lúc đang rút dây: cắm màn hình khác thì để yên, cắm lại đúng máy chiếu mới trả.
    scr.plug(&[]);
    p.stop();
    scr.plug(&[spare()]);
    std::thread::sleep(3 * p.patience);
    assert_eq!(scr.mode(), MODE_EXTEND, "đổi chế độ của màn hình khác");
    scr.plug(&[projector()]);
    eventually("trả chế độ cũ", || scr.mode() == "clone");
    eventually("xóa dấu", || read_record(&dir).is_none());
}

#[test]
fn stage_falls() {
    let (scr, p, opened, _dir) = ready("clone");
    p.start().unwrap();
    opened.recv().unwrap().die(); // hỏng
    opened.recv().unwrap(); // treo: không báo gì nữa
    let c = opened.recv().unwrap();
    let off = beat(&c);
    p.change(|o| o.look.meeting = "Họp giao ban".into()).unwrap();
    eventually("nhận hình nền mới", || c.order().look.meeting == "Họp giao ban");
    off.set();
    c.die();
    while let Ok(c) = opened.recv_timeout(ms(300)) {
        c.die();
    }
    eventually("bỏ cuộc", || !p.active());
    assert!(!p.status().1.is_empty() && scr.mode() == "clone");
    p.stop();
}

#[test]
fn after_crash() {
    for crashed in [true, false] {
        // hỏng rồi được mở lại, hoặc cả máy tắt
        let (scr, p, opened, dir) = ready(MODE_EXTEND);
        let old = ShowRecord { token: "cũ".into(), key: "epson".into(), back: "clone".into(), at: chrono::Local::now() };
        write_record(&dir, &old).unwrap();
        p.recall(crashed);
        assert_eq!(p.active(), crashed);
        if crashed {
            let _c = opened.recv().unwrap();
            let r = read_record(&dir).unwrap();
            assert!(r.token != "cũ" && r.back == "clone", "{r:?}");
            p.stop();
        }
        assert_eq!(scr.mode(), "clone", "chưa trả chế độ cũ khi hỏng = {crashed}");
    }
}

#[test]
fn holds_update_and_lock() {
    let (_scr, p, opened, _dir) = ready(MODE_EXTEND);
    let x = start_with(Pc::new(300, 200), |s| s.present = p.clone());
    {
        let mut f = x.pc.0.lock();
        f.lock = LockState { installed: true, saved: true, failed: false, old: false };
        f.asleep = true;
    }
    x.s.unlock("thử", false).unwrap();
    x.pc.take();
    x.s.settings.change(|o| o.no_relock = true).unwrap(); // để chỉ còn việc chiếu giữ cập nhật
    assert!(x.s.good_moment(), "chưa chiếu mà đã chờ");
    p.start().unwrap();
    let off = beat(&opened.recv().unwrap());
    assert!(!x.s.good_moment(), "tự cập nhật giữa lúc chiếu");
    x.s.settings.change(|o| o.no_relock = false).unwrap();
    x.s.m.lock().last_seen = ago(3600);
    x.pc.0.lock().idle = secs(3600);
    x.s.relock();
    assert_eq!(x.pc.take(), "", "khóa máy giữa lúc chiếu");
    off.set();
    p.stop();
    x.s.relock();
    assert_eq!(x.pc.take(), "lock", "hết chiếu phải khóa lại như trước");
}

#[test]
fn settings() {
    let scr = Scr::new("", &[]);
    let (p, _, dir) = rig(&scr);
    p.change(|o| {
        o.screen = "epson".into();
        o.look = Backdrop { template: LOOK_BREAK.into(), org: "Sở".into(), ..Backdrop::default() };
    })
    .unwrap();
    let again = || Presenter::new(&dir, Box::new(scr.clone()), Box::new(|_, _, _| Err(err("")))).get();
    assert!(again() == p.get() && again().look.title() == "Đang giải lao");
    std::fs::write(dir.join("present.json"), "{hỏng").unwrap();
    assert_eq!(again(), PresentOptions::default(), "tệp hỏng phải về mặc định, tắt");
}

#[test]
fn keeps_art() {
    let dir = Dir::new();
    let mut im = image::RgbImage::from_pixel(400, 200, image::Rgb([255; 3]));
    for (x, _, p) in im.enumerate_pixels_mut() {
        if x < 200 {
            *p = image::Rgb([200, 0, 0]); // nửa trái màu đỏ
        }
    }
    let mut b = vec![];
    im.write_to(&mut Cursor::new(&mut b), ImageFormat::Jpeg).unwrap();
    // Chèn EXIF nói ảnh phải xoay 90 độ theo chiều kim đồng hồ.
    let exif = b"\xff\xe1\x00\x22Exif\x00\x00MM\x00\x2a\x00\x00\x00\x08\x00\x01\x01\x12\x00\x03\x00\x00\x00\x01\x00\x06\x00\x00\x00\x00\x00\x00";
    let from = dir.join("a.jpg");
    std::fs::write(&from, [&b[..2], exif, &b[2..]].concat()).unwrap();
    let got = load_art(&keep_art(&from, &dir, "nen", 100, 100, false).unwrap()).unwrap();
    assert_eq!((got.w, got.h), (50, 100));
    let at = |x: usize, y: usize| &got.pix[(y * 50 + x) * 4..][..4];
    assert!(at(25, 10)[1] <= 60 && at(25, 90)[1] >= 200, "xoay sai chiều {:?} {:?}", at(25, 10), at(25, 90));
    RgbaImage::new(40, 40).save_with_format(&from, ImageFormat::Png).unwrap();
    let got = load_art(&keep_art(&from, &dir, "logo", LOGO_SIDE, LOGO_SIDE, true).unwrap()).unwrap();
    assert_eq!(got.pix[3], 0, "logo mất phần trong suốt");
    std::fs::write(&from, "không phải ảnh").unwrap();
    assert!(keep_art(&from, &dir, "x", 9, 9, false).is_err());
}

#[test]
fn cover_and_resize() {
    assert_eq!(cover_of(400, 200, 100, 100), rect(100, 0, 200, 200));
    assert_eq!(cover_of(100, 400, 200, 100), rect(0, 175, 100, 50));
    let im = Frame { w: 7, h: 5, pix: vec![90; 7 * 5 * 4] };
    for (w, h) in [(3, 2), (7, 5), (31, 40)] {
        assert!(resize(&im, rect(0, 0, 7, 5), w, h).pix.iter().all(|&v| v == 90), "màu đều phải giữ nguyên {w}x{h}");
    }
}

#[test]
fn projects_area() {
    let (_scr, p, opened, _dir) = ready(MODE_EXTEND);
    let area = rect(100, 50, 640, 480);
    p.project(area, Pane::default()); // chưa chiếu thì không làm gì
    p.start().unwrap();
    let c = opened.recv().unwrap();
    let off = beat(&c);
    assert_eq!(c.order().area.w, 0, "chưa chọn vùng mà đã chiếu màn hình làm việc");
    p.hold(Hold::Still);
    assert_eq!(p.scene().unwrap().hold, Hold::None);
    p.project(area, Pane::default());
    let o = c.order();
    assert!(o.area == area && !o.still);
    p.hold(Hold::Still);
    let o = c.order();
    assert!(o.area == area && o.still);
    p.hold(Hold::Back);
    assert_eq!(c.order().area.w, 0, "nền chờ mà vẫn chiếu vùng");
    p.hold(Hold::None);
    let o = c.order();
    assert!(o.area == area && !o.still);
    p.hold(Hold::Still);
    c.order();
    off.set();
    c.die(); // cửa sổ chiếu hỏng khi đang tạm dừng: bản mới vẫn phải đang tạm dừng
    let c = opened.recv().unwrap();
    assert!(c.order().still, "mở lại cửa sổ chiếu thì tự chiếu tiếp");
    c.tell(StageEvent { blind: true, ..StageEvent::default() });
    eventually("báo không lấy được hình", || p.scene().unwrap().blind);
    p.stop();
    p.start().unwrap();
    assert_eq!(p.scene().unwrap().area.w, 0, "lần chiếu mới phải bắt đầu bằng hình nền");
    p.stop();
}

// Rút máy chiếu mà quên bấm dừng thì không được giữ máy mở khóa mãi.
#[test]
fn forgotten() {
    let (_scr, p, opened, _dir) = ready(MODE_EXTEND);
    p.start().unwrap();
    let c = opened.recv().unwrap();
    c.tell(StageEvent { away: true, ..StageEvent::default() });
    assert!(p.holding(), "vừa rút dây đã coi như dừng");
    p.m.lock().live.as_mut().unwrap().seen = ago(15 * 60);
    assert!(!p.holding() && p.active());
    c.tell(StageEvent::default());
    eventually("cắm lại thì giữ tiếp", || p.holding());
    p.stop();
}

#[test]
fn shapes() {
    assert_eq!(span((50, 90), (10, 20)), rect(10, 20, 40, 70));
    assert_eq!(rect(-10, 5, 30, 200).within(100, 100), rect(0, 5, 20, 95));
    assert_eq!(rect(200, 0, 30, 30).within(100, 100).w, 0);
    assert_eq!(fitted(400, 400, 1280, 800), rect(240, 0, 800, 800));
    assert_eq!(fitted(1600, 100, 1280, 800), rect(0, 360, 1280, 80));
    let screen = rect(-1920, 0, 1920, 1080);
    for area in [rect(-1800, 100, 600, 400), rect(-1900, 300, 500, 780), rect(-1920, 0, 1000, 1080), rect(-1000, 0, 1000, 1080), rect(-1920, 1000, 1920, 80)] {
        let at = bar_spot(area, screen, 700, 52, 12);
        assert!(!at.meets(area) && at.cut(screen) == at, "thanh điều khiển che vùng chiếu hoặc ra ngoài: {area:?} {at:?}");
        let tools = tool_spot(area, screen, at, 500, 44, 12);
        assert!(!tools.meets(at) && tools.cut(screen) == tools, "{area:?} {tools:?}");
    }
    let at = bar_spot(screen, screen, 700, 52, 12);
    assert_eq!(at.cut(screen), at, "chiếu cả màn hình");
}

#[test]
fn plain_backdrop() {
    let mut b = Backdrop { template: LOOK_PLAIN.into(), ..Backdrop::default() };
    assert!(!b.plain());
    b.image = "a.png".into();
    assert!(b.plain());
    let dir = Dir::new();
    let mut im = RgbaImage::new(30, 20);
    im.put_pixel(3, 4, Rgba([200, 100, 50, 255]));
    let art = premultiplied(im.into());
    let got = load_art(&store_art(art.clone(), &dir, "nen", 100, 100, true).unwrap()).unwrap();
    assert_eq!(got, art, "ảnh vùng bị đổi");
}

#[test]
fn pane_follows() {
    let page = Pane { wnd: 1, w: 1200, h: 800, crop: rect(0, 90, 1190, 700), full: false }; // gần hết trang web
    let small = Pane { crop: rect(100, 100, 300, 200), ..page };
    for (p, w, h, want) in [
        (page, 1200, 800, page.crop),
        (page, 800, 600, rect(0, 90, 790, 500)), // co theo cửa sổ
        (page, 1600, 900, rect(0, 90, 1590, 800)),
        (small, 900, 700, small.crop), // còn đủ chỗ thì giữ nguyên
        (small, 300, 250, rect(100, 100, 200, 150)),
        (small, 50, 50, rect(34, 34, 16, 16)),
    ] {
        assert_eq!(p.at(w, h), want, "cửa sổ {w}x{h}");
    }
}

#[test]
fn covers() {
    let r = rect(100, 100, 200, 200);
    let (left, right) = (rect(0, 0, 200, 400), rect(200, 0, 400, 400));
    for (l, want) in [
        (vec![], false),
        (vec![left], false),
        (vec![left, right], true),
        (vec![right, left], true),
        (vec![left, rect(200, 0, 400, 299)], false),
        (vec![rect(0, 0, 9, 9), rect(100, 100, 200, 200)], true),
    ] {
        assert_eq!(covered(r, &l), want, "{l:?}");
    }
}

#[test]
fn projects_pane() {
    let (_scr, p, opened, _dir) = ready(MODE_EXTEND);
    p.start().unwrap();
    let c = opened.recv().unwrap();
    let off = beat(&c);
    c.order();
    let on = Pane { wnd: 7, w: 800, h: 600, crop: rect(1, 2, 300, 200), full: false };
    let ink = Pane { wnd: 9, w: 300, h: 200, crop: rect(0, 0, 300, 200), full: false };
    p.project(rect(10, 10, 300, 200), on);
    assert_eq!(c.order().pane, on);
    p.drawing(ink);
    assert_eq!(c.order().pane, ink, "đang vẽ thì chiếu lớp vẽ");
    p.drawing(Pane::default());
    assert_eq!(c.order().pane, on, "thôi vẽ thì chiếu lại cửa sổ");
    off.set();
    sleep(30);
    c.tell(StageEvent { pane: PANE_SMALL.into(), ..StageEvent::default() });
    eventually("báo cửa sổ thu nhỏ", || p.scene().unwrap().lost == PANE_SMALL);
    p.hold(Hold::Back);
    let o = c.order();
    assert!(o.pane.wnd == 0 && o.area.w == 0, "nền chờ mà vẫn chiếu cửa sổ");
    p.stop();
}

#[test]
fn portal() {
    let mut p = Portal::new(rect(100, 100, 640, 400), rect(1920, 0, 1280, 800));
    let mut at = p.enter((420, 300));
    assert!(p.inside && at == (2561, 401), "{at:?}");
    assert_eq!(p.moved((420, 300), false), at, "báo lại của lần đi vào phải bỏ qua");
    at = p.moved((at.0 + 10, at.1 - 5), false);
    assert_eq!(at, (2581, 391));
    at = p.moved((at.0 - 2000, at.1), true);
    assert!(p.inside && at.0 == 1920, "đang giữ nút chuột thì phải dừng ở mép {at:?}");
    at = p.moved((at.0 - 3, at.1), false);
    assert!(!p.inside && at == (97, 295) && !p.view.has(at.0, at.1), "{at:?}");
    // Màn hình nằm bên trái màn hình chính có tọa độ âm.
    p.view = rect(-800, -600, 320, 200);
    at = p.enter((-800, -600));
    at = p.moved((at.0 - 1, at.1 - 1), false);
    assert!(!p.inside && !p.view.has(at.0, at.1), "ra khỏi khung ở tọa độ âm {at:?}");
}

#[test]
fn seat_places() {
    // Cửa sổ Windows 10 có viền trong suốt 7 điểm ở ba phía.
    let show = projector().at;
    assert_eq!(grown(show, rect(93, 100, 814, 607), rect(100, 100, 800, 600)), rect(1913, 0, 1294, 807));
    let work = laptop().at;
    let f = frame_spot(work, show, (16, 39), 16, 100);
    assert!((1279..=1281).contains(&((f.w - 16) * 800 / (f.h - 39))), "khung sai tỉ lệ máy chiếu {f:?}");
    assert!(f.cut(work) == f && f.bottom() + 100 <= work.h, "khung tràn màn hình {f:?}");
    assert_eq!(canvas_spot(work, show), rect(320, 140, 1280, 800));
    let c = canvas_spot(rect(0, 0, 1366, 768), rect(1366, 0, 1920, 1080));
    assert!(c.w <= 1366 && c.h <= 768 && c.w >= 1360, "{c:?}");
}

#[test]
fn seats() {
    let (_scr, p, opened, _dir) = ready(MODE_EXTEND);
    p.start().unwrap();
    let c = opened.recv().unwrap();
    let off = beat(&c);
    assert_eq!(c.order().seat.wnd, 0);
    let home = rect(50, 60, 700, 500);
    let area = rect(900, 500, 600, 400);
    let ink = Pane { wnd: 9, w: 5, h: 5, ..Pane::default() };
    let on = |cover| StageOrder { seat: SeatOrder { wnd: 7, turn: 1, home, cover }, ..StageOrder::default() };
    p.project(area, Pane { wnd: 7, full: true, crop: home, ..Pane::default() });
    assert_eq!(c.order(), on(false));
    p.hold(Hold::Still);
    assert_eq!(c.order(), StageOrder { still: true, ..on(true) });
    p.hold(Hold::Back);
    assert_eq!(c.order(), on(true));
    p.hold(Hold::None);
    assert_eq!(c.order(), on(false));
    p.drawing(ink);
    assert_eq!(c.order(), StageOrder { area, pane: ink, ..on(true) });
    p.drawing(Pane::default());
    assert_eq!(c.order(), on(false));
    off.set();
    p.stop();
}
