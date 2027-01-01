//! Điều khiển từ iPhone, iPad thì máy đích về 1920 × 1080; điều khiển xong thì về cỡ lớn
//! nhất của màn hình đó. Trang chỉ báo là đang xem (size trong /api/screen); đổi cỡ mất
//! cả giây nên làm ở vòng tick, không giữ chân lần xin hình nào.

use crate::apps::APP_LINGER;
use crate::base::*;
use crate::desktop::Desktop;
use crate::display::{mode, ModeTrials, ScreenMode};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const PHONE: ScreenMode = mode(1920, 1080);

/// Safari ngừng trang ngay khi người dùng sang ứng dụng khác, nên chờ một lúc rồi mới coi
/// là xong. Dài hơn APP_LINGER một chút để cửa sổ ứng dụng được trả về trước.
pub const SIZE_LINGER: Duration = Duration::from_secs(APP_LINGER.as_secs() + 5);
const LATE: Duration = Duration::from_millis(400);
const SIZE_RETRY: Duration = Duration::from_secs(15); // máy đang khóa hay màn đang tắt có thể chưa đổi được

pub struct SizeStage {
    desk: Arc<dyn Desktop>,
    trials: ModeTrials,
    file: PathBuf,
    busy: Box<dyn Fn() -> bool + Send + Sync>, // đang trình chiếu: không đụng vào màn hình nào
    turn: Mutex<()>,                           // giữ trong lúc đổi cỡ
    pub m: Mutex<Sizes>,
}

pub struct Sizes {
    on: bool, // có điện thoại đang xem và muốn tự đổi cỡ
    mon: i32,
    pub seen: Instant,
    left: Option<Instant>,      // trang báo đã rời đi: coi là xong từ lúc này
    pub told: Instant,          // lúc nhận tin báo rời gần nhất
    pub owed: Vec<i32>,         // màn phải trả về cỡ lớn nhất
    skip: HashSet<i32>,         // màn không nhận cỡ 1920 × 1080
    pub again: Option<Instant>, // lần thử kế tiếp sau khi hỏng
    said: String,
    over: bool, // HRemote đang thoát: trả rồi thì không đổi nữa
}

impl SizeStage {
    pub fn new(desk: Arc<dyn Desktop>, trials: ModeTrials, file: PathBuf, busy: impl Fn() -> bool + Send + Sync + 'static) -> Arc<SizeStage> {
        let mut m = Sizes { on: false, mon: 0, seen: long_ago(), left: None, told: long_ago(), owed: vec![], skip: HashSet::new(), again: None, said: String::new(), over: false };
        // Lần chạy trước dừng khi chưa trả: điện thoại không quay lại thì trả sau.
        if let Some(owed) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            m.owed = owed;
            m.seen = Instant::now();
        }
        Arc::new(SizeStage { desk, trials, file, busy: Box::new(busy), turn: Mutex::new(()), m: Mutex::new(m) })
    }

    /// Điện thoại đang xem màn mon; want là "1" hoặc "0", trống thì không phải điện thoại.
    pub fn touch(&self, mon: i32, want: &str) {
        if want.is_empty() {
            return;
        }
        let mut m = self.m.lock();
        // Lần xin hình gửi trước lúc rời trang có thể tới sau tin báo rời.
        if m.left.is_some() && m.told.elapsed() < LATE {
            return;
        }
        m.on = want == "1";
        m.mon = mon;
        m.seen = Instant::now();
        m.left = None;
        if !m.on && !m.owed.is_empty() {
            m.owed.clear(); // người dùng tắt tự đổi cỡ: giữ nguyên cỡ đang có
            self.save(&m);
        }
    }

    /// Điện thoại vừa rời trang. Không quay lại trong khoảng after thì trả cỡ ngay, khỏi chờ
    /// hết SIZE_LINGER.
    pub fn leave(&self, after: Duration) {
        let mut m = self.m.lock();
        m.told = Instant::now();
        m.left = Some(m.told + after);
    }

    /// Trang đã báo rời đi và đã hết khoảng chờ quay lại.
    pub fn gone(&self) -> bool {
        self.m.lock().left.is_some_and(|t| Instant::now() >= t)
    }

    fn save(&self, m: &Sizes) {
        if m.owed.is_empty() {
            let _ = std::fs::remove_file(&self.file);
        } else if let Err(e) = std::fs::write(&self.file, serde_json::to_vec(&m.owed).unwrap_or_default()) {
            log!("nhớ màn hình phải trả cỡ: {e}");
        }
    }

    pub fn tick(&self, linger: Duration) {
        let _turn = self.turn.lock();
        let (begin, end, wait, mon) = {
            let mut m = self.m.lock();
            let (idle, mon) = (m.seen.elapsed() > linger || m.left.is_some_and(|t| Instant::now() >= t), m.mon);
            let begin = m.on && !idle && !m.owed.contains(&mon) && !m.skip.contains(&mon);
            if idle {
                m.on = false;
                m.skip.clear();
            }
            (begin, idle && !m.owed.is_empty(), m.over || m.again.is_some_and(|t| Instant::now() < t), mon)
        };
        if !begin && !end || wait || (self.busy)() {
            return;
        }
        if end {
            return self.give_back();
        }
        let r = self.shrink(mon);
        self.failed(&r);
    }

    fn shrink(&self, mon: i32) -> Res<()> {
        let have = self.desk.modes(mon)?;
        // Màn hình dựng đứng thì đổi chiều.
        let want = if have.now.h > have.now.w { mode(PHONE.h, PHONE.w) } else { PHONE };
        {
            let mut m = self.m.lock();
            if !have.list.iter().any(|x| x.same(&want)) {
                m.skip.insert(mon);
                log!("màn hình {mon} không nhận cỡ {want}, giữ nguyên {}", have.now);
                return Ok(());
            }
            if !m.on {
                return Ok(()); // vừa tắt tự đổi cỡ
            }
            m.owed.push(mon); // ghi trước khi đổi, để dừng giữa chừng vẫn trả lại được
            self.save(&m);
        }
        if have.now.same(&want) {
            return Ok(());
        }
        // Không lưu vào Windows: máy khởi động lại thì tự về cỡ cũ.
        if let Err(e) = self.desk.set_mode(mon, want) {
            self.paid(mon);
            return Err(e);
        }
        log!("điều khiển từ điện thoại: màn hình {mon} từ {} thành {want}", have.now);
        Ok(())
    }

    fn paid(&self, mon: i32) {
        let mut m = self.m.lock();
        m.owed.retain(|&n| n != mon);
        self.save(&m);
    }

    fn give_back(&self) {
        let _ = self.trials.finish(false);
        let owed = self.m.lock().owed.clone();
        for mon in owed {
            let r = self.grow(mon);
            self.failed(&r);
            if r.is_ok() {
                self.paid(mon);
            }
        }
    }

    fn grow(&self, mon: i32) -> Res<()> {
        let have = self.desk.modes(mon)?;
        // Lớn nhất đứng đầu; lớn hơn cỡ gốc chỉ là hình thu nhỏ lại, bị nhòe.
        let Some(most) = have.list.iter().find(|m| m.best).or(have.list.first()).copied() else { return Ok(()) };
        // Cỡ đang hiện có thể khác cỡ Windows đã lưu, nên đúng cỡ rồi vẫn lưu lại.
        let c = self.desk.set_mode(mon, most)?;
        log!("điều khiển từ điện thoại xong: màn hình {mon} về {most}");
        (c.keep)()
    }

    /// Hẹn thử lại, và chỉ ghi nhật ký khi lý do khác lần trước.
    fn failed(&self, r: &Res<()>) {
        let mut m = self.m.lock();
        let said = r.as_ref().err().map(|e| e.text.clone()).unwrap_or_default();
        if !said.is_empty() {
            m.again = Some(Instant::now() + SIZE_RETRY);
            if said != m.said {
                log!("tự đổi cỡ màn hình, sẽ thử lại: {said}");
            }
        }
        m.said = said;
    }

    /// Trả ngay, dùng khi HRemote thoát. Màn hình đổi quá lâu thì thôi chờ: bản mới chỉ
    /// đợi cổng vài giây khi cập nhật, và size.json vẫn còn để lần chạy sau trả tiếp.
    pub fn close(self: &Arc<Self>, wait: Duration) {
        self.m.lock().over = true;
        let done = Signal::new();
        let (me, say) = (self.clone(), done.clone());
        go("trả cỡ màn hình", move || {
            let _turn = me.turn.lock();
            if !(me.busy)() {
                me.give_back();
            }
            say.set();
        });
        if !done.wait(wait) {
            log!("màn hình chưa về cỡ gốc kịp, lần chạy sau sẽ trả");
        }
    }
}
