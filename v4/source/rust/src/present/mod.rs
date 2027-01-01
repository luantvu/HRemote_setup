//! Phân hệ trình chiếu: phủ máy chiếu bằng một cửa sổ của HRemote thay vì để lộ màn
//! hình làm việc. Cửa sổ đó nằm trong một tiến trình con (-present-stage), để phần chiếu
//! có lỗi thì việc điều khiển từ xa vẫn chạy. Hai bên nói chuyện qua stdin và stdout,
//! không mở cổng nào.
//!
//! Tắt phân hệ (mặc định) thì không phần nào ở đây chạy. Cài đặt nằm riêng trong
//! present.json, vì bản HRemote cũ lưu settings.json sẽ bỏ các mục nó không biết.

pub mod area;
pub mod art;
pub mod draw;
pub mod seat;

use crate::base::*;
use crate::desktop::Rect;
use area::Pane;
use chrono::{DateTime, Local};
use parking_lot::Mutex;
use seat::SeatOrder;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const LOOK_WAIT: &str = "wait";
pub const LOOK_BREAK: &str = "break";
pub const LOOK_THANKS: &str = "thanks";
pub const LOOK_PLAIN: &str = "plain"; // chỉ có ảnh, không chữ, không làm tối

/// Hình nền mặc định của máy chiếu. image và logo là đường dẫn tới bản sao HRemote giữ,
/// nên rút USB chứa ảnh gốc cũng không mất hình.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Backdrop {
    pub template: String,
    pub org: String,
    pub meeting: String,
    pub image: String,
    pub logo: String,
    pub no_clock: bool,
}

impl Backdrop {
    /// Chỉ hiện ảnh. Chưa có ảnh thì hiện chữ như mẫu chờ họp.
    pub fn plain(&self) -> bool {
        self.template == LOOK_PLAIN && !self.image.is_empty()
    }
    pub fn title(&self) -> &'static str {
        match self.template.as_str() {
            LOOK_BREAK => "Đang giải lao",
            LOOK_THANKS => "Cảm ơn quý vị đã tham dự",
            _ => "Cuộc họp sắp bắt đầu",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresentOptions {
    pub on: bool,
    pub screen: String, // khóa của màn hình đã chọn
    pub look: Backdrop,
}

/// Một màn hình đang hiện hình.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outlet {
    pub key: String, // đường dẫn thiết bị, giữ nguyên qua các lần cắm lại
    pub name: String,
    pub at: Rect,
    pub primary: bool,
}

pub const MODE_EXTEND: &str = "extend";

/// Phần phụ thuộc Windows: các màn hình và chế độ chiếu (Win + P).
pub trait Screens: Send + Sync {
    fn outlets(&self) -> Vec<Outlet>;
    /// Khóa của mọi màn hình đang cắm, kể cả màn hình chưa dùng.
    fn plugged(&self) -> Vec<String>;
    fn mode(&self) -> String;
    fn set_mode(&self, mode: &str) -> Res<()>;
}

/// Chọn nơi chiếu: màn hình đã ghi nhớ, không thì màn hình phụ đầu tiên.
pub fn pick_outlet(list: &[Outlet], key: &str) -> Option<Outlet> {
    let mut spare = list.iter().filter(|o| !o.primary);
    spare.clone().find(|o| o.key == key).or_else(|| spare.next()).cloned()
}

/// Nằm trên đĩa trong lúc chiếu, để dù HRemote hay cả máy tắt đột ngột thì vẫn biết chế
/// độ màn hình cần trả lại.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowRecord {
    pub token: String, // lần chiếu đang giữ máy chiếu; rỗng là đã dừng, còn nợ chế độ cũ
    pub key: String,
    pub back: String, // chế độ phải trả lại; rỗng là không phải đổi gì
    pub at: DateTime<Local>,
}

pub fn record_path(dir: &Path) -> PathBuf {
    dir.join("present-live.json")
}

pub fn read_record(dir: &Path) -> Option<ShowRecord> {
    serde_json::from_slice(&std::fs::read(record_path(dir)).ok()?).ok()
}

pub fn write_record(dir: &Path, r: &ShowRecord) -> Res<()> {
    write_whole(&record_path(dir), &serde_json::to_vec_pretty(r)?)
}

fn owed(r: &ShowRecord) -> bool {
    Local::now() - r.at < chrono::Duration::hours(24)
}

/// Trả chế độ màn hình cũ. Trả về false khi máy chiếu đang rút: Windows nhớ chế độ theo
/// bộ màn hình, nên phải chờ cắm lại mới trả được.
pub fn give_back(dir: &Path, scr: &dyn Screens, mut r: ShowRecord) -> bool {
    if !r.back.is_empty() && owed(&r) {
        if !scr.plugged().contains(&r.key) {
            r.token.clear();
            if let Err(e) = write_record(dir, &r) {
                log!("trình chiếu: {e}");
            }
            return false;
        }
        if scr.mode() == MODE_EXTEND {
            // người dùng tự đổi chế độ thì để yên
            let done = scr.set_mode(&r.back);
            log!("trình chiếu: trả màn hình về chế độ {}: {}", r.back, how(&done));
        }
    }
    let _ = std::fs::remove_file(record_path(dir));
    true
}

fn no(b: &bool) -> bool {
    !b
}

/// Điều tiến trình con báo về, khoảng hai giây một lần.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageEvent {
    pub away: bool, // không thấy máy chiếu
    #[serde(skip_serializing_if = "no")]
    pub blind: bool, // không lấy được hình của vùng cần chiếu
    #[serde(skip_serializing_if = "no")]
    pub dark: bool, // vùng cần chiếu chỉ toàn màu đen
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pane: String, // vì sao không có hình sống của cửa sổ, xem PANE_*
}

/// Vì sao máy chiếu đang giữ hình cuối của cửa sổ thay vì hình sống.
pub const PANE_SMALL: &str = "small"; // đang thu nhỏ hoặc bị Windows giấu
pub const PANE_HIDDEN: &str = "hidden"; // bị che kín, trình duyệt ngừng vẽ
pub const PANE_GONE: &str = "gone"; // đã đóng, máy chiếu hiện hình nền
pub const PANE_LEFT: &str = "left"; // ứng dụng nằm trên máy chiếu đã bị dời sang màn hình khác

/// Lệnh gửi cho tiến trình con. Đóng stdin mà không có quit nghĩa là HRemote đã mất.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageOrder {
    #[serde(skip_serializing_if = "no")]
    pub quit: bool,
    pub look: Backdrop,
    pub area: Rect, // vùng màn hình cần chiếu; w bằng 0 là hiện hình nền
    pub pane: Pane, // cửa sổ cần chiếu; có nó thì area chỉ là chỗ ban đầu
    #[serde(skip_serializing_if = "no")]
    pub still: bool, // giữ nguyên hình đang chiếu
    pub seat: SeatOrder,
}

/// Tiến trình con gọi hàm này với mỗi tin, và với None khi nó đã dừng.
pub type Say = Box<dyn Fn(Option<StageEvent>) + Send>;

/// Một tiến trình con.
pub struct Stage {
    pub orders: Option<Box<dyn Write + Send>>,
    pub kill: Box<dyn Fn() + Send>,
}

impl Stage {
    fn send(&mut self, o: &StageOrder) {
        if let (Some(w), Ok(mut b)) = (&mut self.orders, serde_json::to_vec(o)) {
            b.push(b'\n');
            let _ = w.write_all(&b).and_then(|_| w.flush()); // tiến trình con đã dừng thì cũng báo None
        }
    }
}

pub fn read_events(r: impl Read, say: &dyn Fn(Option<StageEvent>)) {
    for line in BufReader::new(r).lines().map_while(Result::ok) {
        if let Ok(e) = serde_json::from_str(&line) {
            say(Some(e));
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ShowState {
    #[default]
    Off,
    Starting,
    On,
    Away,
}

/// Cách chiếu vùng đã chọn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Hold {
    #[default]
    None, // chiếu trực tiếp
    Still, // tạm dừng: máy chiếu giữ nguyên hình
    Back,  // hiện nền chờ, vùng đã chọn vẫn còn để chiếu tiếp
}

/// Thứ đang chiếu. area.w bằng 0 là chưa chọn vùng, chỉ có hình nền. Nó không được lưu
/// lại: HRemote chạy lại sau khi hỏng thì hiện hình nền, không tự chiếu màn hình làm
/// việc.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub area: Rect,
    pub pane: Pane, // cửa sổ mà vùng gắn vào
    pub ink: Pane,  // lớp vẽ đang mở trên cửa sổ đó
    pub hold: Hold,
    pub blind: bool,
    pub dark: bool,
    pub lost: String, // như StageEvent::pane
    pub turn: i32,    // số lần đã chọn thứ để chiếu
}

enum Note {
    Stop,
    Change,
    Said(u32, Option<StageEvent>), // từ tiến trình con thứ mấy
}

/// Một lần chiếu, từ lúc bấm bắt đầu tới lúc dừng.
pub struct Show {
    tell: Sender<Note>,
    done: Arc<Signal>,
    state: ShowState,
    scene: Scene,
    pub seen: Instant, // lần cuối còn thấy máy chiếu
}

#[derive(Default)]
pub struct Now {
    opt: PresentOptions,
    pub live: Option<Show>,
    note: String, // vì sao lần chiếu gần nhất tự dừng
}

impl Now {
    /// Bảo run gửi lệnh mới cho tiến trình con.
    fn nudge(&self) {
        if let Some(l) = &self.live {
            let _ = l.tell.send(Note::Change);
        }
    }
}

type Launch = Box<dyn Fn(&str, &str, Say) -> Res<Stage> + Send + Sync>;

pub struct Presenter {
    dir: PathBuf,
    pub scr: Box<dyn Screens>,
    launch: Launch,
    turn: Mutex<()>, // giữ trong lúc bắt đầu, dừng
    pub m: Mutex<Now>,
    pub patience: Duration, // thời gian chờ tiến trình con
    pub wait: Duration,     // và chờ Windows đổi chế độ
}

pub fn no_projector() -> Error {
    err("Chưa thấy máy chiếu. Cắm dây, bật máy chiếu rồi thử lại.")
}

pub fn no_extend() -> Error {
    err("Windows chưa chuyển sang chế độ mở rộng được. Bấm Windows + P, chọn Mở rộng (Extend) rồi thử lại.")
}

const AWAY_LIMIT: Duration = Duration::from_secs(15 * 60); // coi như đã rút máy chiếu mà quên bấm dừng
const MAX_FALLS: u32 = 5; // số lần tiến trình con hỏng liên tiếp trước khi bỏ cuộc

impl Presenter {
    pub fn new(dir: &Path, scr: Box<dyn Screens>, launch: Launch) -> Presenter {
        let mut now = Now::default();
        if let Ok(b) = std::fs::read(dir.join("present.json")) {
            match serde_json::from_slice(&b) {
                Ok(o) => now.opt = o,
                Err(_) => log!("trình chiếu: present.json bị hỏng, dùng cài đặt mặc định"),
            }
        }
        Presenter { dir: dir.into(), scr, launch, turn: Mutex::new(()), m: Mutex::new(now), patience: secs(5), wait: secs(10) }
    }

    pub fn get(&self) -> PresentOptions {
        self.m.lock().opt.clone()
    }

    /// Lưu cài đặt và báo cho cửa sổ đang chiếu vẽ lại.
    pub fn change(&self, f: impl FnOnce(&mut PresentOptions)) -> Res<()> {
        let mut m = self.m.lock();
        f(&mut m.opt);
        m.nudge();
        write_whole(&self.dir.join("present.json"), &serde_json::to_vec_pretty(&m.opt)?)
    }

    /// Đang chiếu gì; None khi không chiếu.
    pub fn scene(&self) -> Option<Scene> {
        self.m.lock().live.as_ref().map(|l| l.scene.clone())
    }

    /// Chiếu trực tiếp một vùng màn hình, hoặc cửa sổ của nó nếu có on.
    pub fn project(&self, area: Rect, on: Pane) {
        let mut m = self.m.lock();
        let Some(l) = &mut m.live else { return };
        log!("trình chiếu: chiếu vùng {}x{} tại {},{}, gắn với cửa sổ: {}", area.w, area.h, area.x, area.y, on.wnd != 0);
        l.scene = Scene { area, pane: on, turn: l.scene.turn + 1, ..Scene::default() };
        m.nudge();
    }

    /// Báo lớp vẽ vừa mở trên cửa sổ đang chiếu, hoặc vừa đóng nếu wnd bằng 0.
    pub fn drawing(&self, ink: Pane) {
        let mut m = self.m.lock();
        if let Some(l) = m.live.as_mut().filter(|l| l.scene.pane.wnd != 0) {
            l.scene.ink = ink;
            m.nudge();
        }
    }

    pub fn hold(&self, h: Hold) {
        let mut m = self.m.lock();
        if let Some(l) = m.live.as_mut().filter(|l| l.scene.area.w > 0) {
            l.scene.hold = h;
            m.nudge();
        }
    }

    pub fn order(&self) -> StageOrder {
        let m = self.m.lock();
        let mut o = StageOrder { look: m.opt.look.clone(), ..StageOrder::default() };
        let Some(now) = m.live.as_ref().map(|l| &l.scene) else { return o };
        if now.pane.full {
            o.seat = SeatOrder {
                wnd: now.pane.wnd,
                turn: now.turn,
                home: now.pane.crop,
                cover: now.hold != Hold::None || now.ink.wnd != 0,
            };
            o.still = now.hold == Hold::Still;
            if now.ink.wnd != 0 && now.hold != Hold::Back {
                (o.area, o.pane) = (now.area, now.ink);
            }
        } else if now.hold != Hold::Back {
            o.area = now.area;
            o.still = now.hold == Hold::Still;
            o.pane = if now.ink.wnd != 0 { now.ink } else { now.pane };
        }
        o
    }

    /// HRemote phải để yên máy: không tự cập nhật, không khóa lại.
    pub fn holding(&self) -> bool {
        self.m.lock().live.as_ref().is_some_and(|l| l.seen.elapsed() < AWAY_LIMIT)
    }

    /// Đang chiếu.
    pub fn active(&self) -> bool {
        self.m.lock().live.is_some()
    }

    pub fn status(&self) -> (ShowState, String) {
        let m = self.m.lock();
        match &m.live {
            Some(l) => (l.state, String::new()),
            None => (ShowState::Off, m.note.clone()),
        }
    }

    pub fn start(self: &Arc<Self>) -> Res<()> {
        let _turn = self.turn.lock();
        self.begin("")
    }

    /// Bắt đầu chiếu. back là chế độ còn phải trả từ lần trước, nếu có.
    fn begin(self: &Arc<Self>, back: &str) -> Res<()> {
        let opt = self.get();
        if !opt.on || self.active() {
            return Ok(());
        }
        let mut rec = ShowRecord { token: random_hex(8), back: back.into(), at: Local::now(), ..ShowRecord::default() };
        if let Some(r) = read_record(&self.dir).filter(|r| back.is_empty() && owed(r)) {
            rec.back = r.back;
        }
        let find = || pick_outlet(&self.scr.outlets(), &opt.screen);
        let at = match find() {
            Some(at) => at,
            None => {
                if self.scr.plugged().len() < 2 {
                    return Err(no_projector());
                }
                let was = self.scr.mode();
                if rec.back.is_empty() && was != MODE_EXTEND {
                    rec.back = was.clone();
                }
                write_record(&self.dir, &rec)?; // ghi trước khi đổi, phòng khi tắt máy đúng lúc này
                let done = self.scr.set_mode(MODE_EXTEND);
                log!("trình chiếu: chuyển màn hình từ chế độ {was} sang mở rộng: {}", how(&done));
                let end = Instant::now() + self.wait;
                let mut at = None;
                while done.is_ok() && at.is_none() && Instant::now() < end {
                    std::thread::sleep(self.wait / 40);
                    at = find();
                }
                let Some(at) = at else {
                    if !rec.back.is_empty() {
                        let _ = self.scr.set_mode(&rec.back);
                    }
                    let _ = std::fs::remove_file(record_path(&self.dir));
                    return Err(no_extend());
                };
                at
            }
        };
        rec.key = at.key;
        write_record(&self.dir, &rec)?;
        log!("trình chiếu: bắt đầu trên {}, {}x{}", at.name, at.at.w, at.at.h);
        let (tell, notes) = channel();
        let done = Signal::new();
        {
            let mut m = self.m.lock();
            m.note.clear();
            m.live = Some(Show {
                tell: tell.clone(),
                done: done.clone(),
                state: ShowState::Starting,
                scene: Scene::default(),
                seen: Instant::now(),
            });
        }
        let me = self.clone();
        go("trình chiếu", move || {
            let note = me.run(&rec, &tell, &notes);
            let settled = give_back(&me.dir, &*me.scr, rec);
            {
                let mut m = me.m.lock();
                m.live = None;
                m.note = note.into();
            }
            if !settled {
                me.pay_later();
            }
            done.set();
        });
        Ok(())
    }

    /// Giữ cho tiến trình con luôn sống trong lúc chiếu, rồi trả về lý do tự dừng.
    fn run(&self, rec: &ShowRecord, tell: &Sender<Note>, notes: &Receiver<Note>) -> &'static str {
        let mut falls = 0;
        let mut id = 0;
        while falls < MAX_FALLS {
            if falls > 0 {
                let end = Instant::now() + self.patience / 10;
                while let Ok(n) = notes.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    if matches!(n, Note::Stop) {
                        return "";
                    }
                }
            }
            falls += 1;
            id += 1;
            let to = tell.clone();
            let mut st = match (self.launch)(&rec.token, &rec.key, Box::new(move |e| drop(to.send(Note::Said(id, e))))) {
                Ok(st) => st,
                Err(e) => {
                    log!("trình chiếu: mở cửa sổ chiếu: {e}");
                    continue;
                }
            };
            st.send(&self.order());
            let since = Instant::now();
            if self.follow(&mut st, id, notes) {
                return "";
            }
            log!("trình chiếu: cửa sổ chiếu dừng đột ngột, đang mở lại");
            if since.elapsed() > 12 * self.patience {
                falls = 1;
            }
        }
        "Cửa sổ chiếu bị lỗi nhiều lần nên đã dừng. Xem hremote.log."
    }

    /// Trả về true khi người dùng cho dừng, false khi tiến trình con mất hoặc treo.
    fn follow(&self, st: &mut Stage, id: u32, notes: &Receiver<Note>) -> bool {
        let mut misses = 0;
        loop {
            match notes.recv_timeout(self.patience) {
                Ok(Note::Stop) => {
                    st.send(&StageOrder { quit: true, ..StageOrder::default() });
                    st.orders = None;
                    let end = Instant::now() + secs(3);
                    loop {
                        match notes.recv_timeout(end.saturating_duration_since(Instant::now())) {
                            Ok(Note::Said(n, None)) if n == id => break,
                            Ok(_) => {}
                            Err(_) => {
                                (st.kill)();
                                break;
                            }
                        }
                    }
                    return true;
                }
                Ok(Note::Change) => st.send(&self.order()),
                Ok(Note::Said(n, _)) if n != id => {}
                Ok(Note::Said(_, None)) => return false,
                Ok(Note::Said(_, Some(e))) => {
                    misses = 0;
                    let mut m = self.m.lock();
                    let Some(l) = &mut m.live else { continue };
                    let now = if e.away { ShowState::Away } else { ShowState::On };
                    if !e.away {
                        l.seen = Instant::now();
                    }
                    if l.state != now {
                        log!("trình chiếu: thấy máy chiếu {}", !e.away);
                    }
                    l.state = now;
                    (l.scene.blind, l.scene.dark, l.scene.lost) = (e.blind, e.dark, e.pane);
                }
                Err(_) => {
                    // Đếm lần chờ thay vì đo giờ, nên máy ngủ rồi thức không bị coi là treo.
                    misses += 1;
                    if misses >= 3 {
                        (st.kill)();
                        return false;
                    }
                }
            }
        }
    }

    /// Chờ máy chiếu được cắm lại để trả chế độ màn hình cũ.
    fn pay_later(self: &Arc<Self>) {
        let me = self.clone();
        go("trả chế độ màn hình", move || loop {
            std::thread::sleep(me.patience);
            let _turn = me.turn.lock();
            match read_record(&me.dir) {
                Some(r) if r.token.is_empty() => {
                    if give_back(&me.dir, &*me.scr, r) {
                        return;
                    }
                }
                _ => return, // lần chiếu mới đã nhận nợ này
            }
        });
    }

    pub fn stop(&self) {
        let _turn = self.turn.lock();
        let live = self.m.lock().live.as_ref().map(|l| (l.tell.clone(), l.done.clone()));
        if let Some((tell, done)) = live {
            let _ = tell.send(Note::Stop);
            done.wait_forever();
            log!("trình chiếu: đã dừng");
        }
    }

    /// Chạy khi HRemote khởi động mà lần trước đang chiếu dở. HRemote vừa hỏng và được mở
    /// lại thì chiếu tiếp; còn lại thì trả chế độ màn hình cũ.
    pub fn recall(self: &Arc<Self>, crashed: bool) {
        let Some(r) = read_record(&self.dir) else { return };
        let _turn = self.turn.lock();
        if crashed && !r.token.is_empty() && self.get().on && self.begin(&r.back).is_ok() {
            return;
        }
        if !give_back(&self.dir, &*self.scr, r) {
            self.pay_later();
        }
    }
}
