//! Trang Trình chiếu trong cửa sổ HRemote.

use super::backdrop::BackdropArt;
use super::bar::scene_text;
use super::os::*;
use super::panel::*;
use super::skin::*;
use crate::base::*;
use crate::desktop::rect;
use crate::present::art::{keep_art, HIGH_IMAGE, LOGO_SIDE, WIDE_IMAGE};
use crate::present::*;
use chrono::Local;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Hai thẻ và khung xem trước, tính ở tỉ lệ 100%.
const SHOW_TOP: i32 = 160;
const LOOK_TOP: i32 = 272;
const PREVIEW_LEFT: i32 = 256;
const PREVIEW_W: i32 = 304;
const PREVIEW_H: i32 = 171;
const FORM_LEFT: i32 = 584;

/// Chỉ dùng ở luồng cửa sổ.
#[derive(Default)]
pub struct PresentPage {
    loaded: bool,
    name: String, // tên máy chiếu và trạng thái đang vẽ
    state: String,
    preview: Option<Surface>,
    look: String,                     // mẫu đang tô màu
    drawn: Option<(Backdrop, String)>, // hình xem trước đang ứng với nội dung nào
    art: BackdropArt,
}

const LOOKS: [(i32, &str); 4] =
    [(id::PRESENT_WAIT, LOOK_WAIT), (id::PRESENT_BREAK, LOOK_BREAK), (id::PRESENT_THANKS, LOOK_THANKS), (id::PRESENT_PLAIN, LOOK_PLAIN)];

fn look_of(id: i32) -> Option<&'static str> {
    LOOKS.iter().find(|l| l.0 == id).map(|l| l.1)
}

impl Panel {
    #[allow(clippy::type_complexity)]
    pub fn create_present(&self, add: &dyn Fn(i32, &str, &str, u32, i32, i32, i32, i32)) {
        let button = |id, text: &str, x, y, w, h| add(id, "BUTTON", text, BS_OWNERDRAW as u32 | WS_TABSTOP, x, y, w, h);
        let edit = |id, y| add(id, "EDIT", "", ES_AUTOHSCROLL as u32 | WS_TABSTOP, FORM_LEFT + 12, y, 252, 20);
        button(id::PRESENT, "Phân hệ trình chiếu", PAGE_LEFT, 64, PAGE_WIDE, 56);
        button(id::PRESENT_PICK, "Đổi", 516, SHOW_TOP + 14, 72, 40);
        button(id::PRESENT_AREA, "Chọn vùng", 600, SHOW_TOP + 14, 108, 40);
        button(id::PRESENT_GO, "Bắt đầu chiếu", 720, SHOW_TOP + 14, 140, 40);
        for (i, ((id, _), name)) in (0..).zip(LOOKS.iter().zip(["Chờ họp", "Giải lao", "Cảm ơn", "Chỉ ảnh"])) {
            button(*id, name, PREVIEW_LEFT + i * 77, LOOK_TOP + 199, 73, 36);
        }
        button(id::PRESENT_CLOCK, "Đồng hồ và ngày", PREVIEW_LEFT - 12, LOOK_TOP + 240, 328, 44);
        edit(id::PRESENT_ORG, LOOK_TOP + 46);
        edit(id::PRESENT_MEETING, LOOK_TOP + 118);
        button(id::PRESENT_IMAGE, "Chọn ảnh", FORM_LEFT, LOOK_TOP + 172, 92, 40);
        button(id::PRESENT_SHOT, "Chụp vùng", FORM_LEFT + 100, LOOK_TOP + 172, 96, 40);
        button(id::PRESENT_NO_IMAGE, "Bỏ", FORM_LEFT + 204, LOOK_TOP + 172, 72, 40);
        button(id::PRESENT_LOGO, "Chọn logo", FORM_LEFT, LOOK_TOP + 224, 192, 40);
        button(id::PRESENT_NO_LOGO, "Bỏ", FORM_LEFT + 204, LOOK_TOP + 224, 72, 40);
        const LIMIT_TEXT: u32 = 0x00C5;
        for id in [id::PRESENT_ORG, id::PRESENT_MEETING] {
            unsafe { SendMessageW(hw(self.ctl(id)), LIMIT_TEXT, 120, 0) };
        }
    }

    /// Hỏi các màn hình; chỉ khi phân hệ đang bật và trang đang mở.
    pub fn find_screens(&self) {
        let pr = &self.s.present;
        if !pr.get().on || !self.visible.load(Ordering::SeqCst) {
            return;
        }
        let (list, plugged) = (pr.scr.outlets(), pr.scr.plugged().len());
        let mut m = self.m.lock();
        (m.outlets, m.plugged) = (list, plugged);
    }

    /// Chạy mỗi giây và sau mỗi lần bấm.
    pub fn refresh_present(&self) {
        let pr = &self.s.present;
        let mut opt = pr.get();
        for id in id::PRESENT_PICK..=id::PRESENT_SHOT {
            if !opt.on || !matches!(id, id::PRESENT_PICK | id::PRESENT_NO_IMAGE | id::PRESENT_NO_LOGO) {
                self.hide(id, !opt.on);
            }
        }
        if !opt.on {
            return;
        }
        let (org, meeting) = (self.ctl(id::PRESENT_ORG), self.ctl(id::PRESENT_MEETING));
        if !self.ui.with(|u| std::mem::replace(&mut u.present.loaded, true)) {
            set_text(org, &opt.look.org);
            set_text(meeting, &opt.look.meeting);
        }
        let (org, meeting) = (edit_text(org), edit_text(meeting));
        if (&org, &meeting) != (&opt.look.org, &opt.look.meeting) {
            self.save_present(|o| (o.look.org, o.look.meeting) = (org, meeting));
            opt = pr.get();
        }
        let (list, plugged, busy) = {
            let m = self.m.lock();
            (m.outlets.clone(), m.plugged, m.present_busy)
        };
        let at = pick_outlet(&list, &opt.screen);
        let (show, note) = pr.status();
        let mut name = at.as_ref().map(|o| o.name.clone()).unwrap_or_default();
        let mut able = true;
        let state = if busy {
            able = false;
            "Đang chuyển màn hình".into()
        } else if show == ShowState::Starting {
            "Đang mở hình nền".into()
        } else if show == ShowState::On {
            scene_text(&pr.scene().unwrap_or_default())
        } else if show == ShowState::Away {
            name = "Máy chiếu đang bị rút".into();
            "Cắm lại là hình tự hiện lại".into()
        } else if !note.is_empty() {
            note
        } else if let Some(o) = &at {
            format!("Sẵn sàng, {} × {}", o.at.w, o.at.h)
        } else if plugged > 1 {
            name = "Đã cắm máy chiếu".into();
            "Khi chiếu sẽ chuyển sang chế độ mở rộng".into()
        } else {
            name = "Chưa thấy máy chiếu".into();
            able = false;
            "Cắm dây rồi bật máy chiếu, HRemote tự nhận".into()
        };
        self.set(id::PRESENT_GO, if show == ShowState::Off { "Bắt đầu chiếu" } else { "Dừng chiếu" });
        self.enable(id::PRESENT_GO, able);
        self.enable(id::PRESENT_AREA, able);
        self.hide(id::PRESENT_PICK, list.len() < 3 || show != ShowState::Off || busy);
        self.hide(id::PRESENT_NO_IMAGE, opt.look.image.is_empty());
        self.hide(id::PRESENT_NO_LOGO, opt.look.logo.is_empty());
        let (looks, stale) = self.ui.with(|u| {
            let shown = u.page() == PAGE_PRESENT;
            let v = &mut u.present;
            let looks = v.look != opt.look.template;
            let mut stale = (&name, &state) != (&v.name, &v.state);
            v.look = opt.look.template.clone();
            (v.name, v.state) = (name, state);
            stale |= shown && v.draw_preview(&self.k, opt.look);
            (looks, stale)
        });
        if looks {
            LOOKS.iter().for_each(|l| self.redraw_one(l.0));
        }
        if stale {
            self.refresh_all();
        }
    }

    pub fn present_scenery(&self, u: &Ui, s: &mut Surface, ox: i32, oy: i32) {
        let (k, v) = (self.k, &u.present);
        let px = |n| k.px(n);
        let card = |s: &mut Surface, y: i32, h: i32| {
            let (x, w) = (px(PAGE_LEFT) - ox, px(PAGE_WIDE));
            s.round(x, px(y) - oy, w, px(h), px(16), EDGE);
            s.round(x + 1, px(y) - oy + 1, w - 2, px(h) - 2, px(16) - 1, CARD);
        };
        let text = |s: &mut Surface, t: &str, x: i32, y: i32, w: i32, font, c| {
            s.text(t, rect(px(x) - ox, px(y) - oy, px(w), px(20)), font, c, LEFT);
        };
        card(s, 64, 56);
        if !self.s.present.get().on {
            text(s, "Khi tắt, HRemote chạy như trước và không đụng tới màn hình.", PAGE_LEFT, 132, PAGE_WIDE, k.small, SOFT);
            return;
        }
        text(s, "Máy chiếu", PAGE_LEFT, SHOW_TOP - 26, 300, k.small, SOFT);
        card(s, SHOW_TOP, 68);
        s.sign("project", px(PAGE_LEFT + 16) - ox, px(SHOW_TOP + 24) - oy, px(20), INK);
        let wide = if u.is_away(id::PRESENT_PICK) { 600 } else { 516 } - 290 - 12;
        text(s, &v.name, 290, SHOW_TOP + 14, wide, k.bold, INK);
        text(s, &v.state, 290, SHOW_TOP + 34, wide, k.small, SOFT);

        text(s, "Hình nền", PAGE_LEFT, LOOK_TOP - 26, 300, k.small, SOFT);
        card(s, LOOK_TOP, 292);
        let (x, y) = (px(PREVIEW_LEFT) - ox, px(LOOK_TOP + 16) - oy);
        s.round(x - 1, y - 1, px(PREVIEW_W) + 2, px(PREVIEW_H) + 2, 0, EDGE);
        if let Some(p) = &v.preview {
            p.show(s.dc, x, y);
            unsafe { windows_sys::Win32::Graphics::Gdi::GdiFlush() };
        }
        for (name, y) in [("Tên cơ quan", LOOK_TOP + 14), ("Tên cuộc họp", LOOK_TOP + 86)] {
            text(s, name, FORM_LEFT, y, 276, k.small, SOFT);
            s.round(px(FORM_LEFT) - ox, px(y + 22) - oy, px(276), px(40), px(12), KEY);
        }
    }

    /// (tên, giải thích, đang bật) của hai công tắc trên trang.
    pub fn present_switch(&self, id: i32) -> (&'static str, &'static str, bool) {
        let o = self.s.present.get();
        if id == id::PRESENT_CLOCK {
            return ("Đồng hồ và ngày", "", !o.look.no_clock);
        }
        ("Phân hệ trình chiếu", "Phủ hình nền lên máy chiếu, không để lộ màn hình làm việc", o.on)
    }

    /// Nút này là mẫu hình nền đang chọn.
    pub fn present_chosen(&self, id: i32) -> bool {
        let Some(t) = look_of(id) else { return false };
        let now = self.s.present.get().look.template;
        t == now || t == LOOK_WAIT && ![LOOK_BREAK, LOOK_THANKS, LOOK_PLAIN].contains(&now.as_str())
    }

    fn save_present(&self, f: impl FnOnce(&mut PresentOptions)) {
        if let Err(e) = self.s.present.change(f) {
            log!("trình chiếu: lưu cài đặt: {e}");
            self.say(format!("Không lưu được cài đặt trình chiếu: {e}"));
        }
    }

    pub fn present_command(self: &Arc<Self>, id: i32) {
        match id {
            id::PRESENT => {
                let on = !self.s.present.get().on;
                self.say("");
                self.save_present(|o| o.on = on);
                self.back("bật tắt trình chiếu", move |p| if on { p.find_screens() } else { p.s.present.stop() });
                self.refresh_all();
            }
            id::PRESENT_CLOCK => self.save_present(|o| o.look.no_clock = !o.look.no_clock),
            id::PRESENT_GO => self.toggle_present(),
            id::PRESENT_PICK => self.pick_screen(),
            id::PRESENT_AREA | id::PRESENT_SHOT => self.back("chọn vùng", move |p| p.choose_area(id == id::PRESENT_SHOT)),
            id::PRESENT_IMAGE => self.pick_art("nền", "present-image", (WIDE_IMAGE, HIGH_IMAGE), false, |b| &mut b.image),
            id::PRESENT_LOGO => self.pick_art("logo", "present-logo", (LOGO_SIDE, LOGO_SIDE), true, |b| &mut b.logo),
            id::PRESENT_NO_IMAGE => self.set_art("", |b| {
                if b.template == LOOK_PLAIN {
                    b.template = LOOK_WAIT.into();
                }
                &mut b.image
            }),
            id::PRESENT_NO_LOGO => self.set_art("", |b| &mut b.logo),
            id::PRESENT_PLAIN if self.s.present.get().look.image.is_empty() => {
                self.say("Chọn ảnh hoặc chụp một vùng màn hình trước, rồi mới dùng được mẫu Chỉ ảnh.");
            }
            _ => match look_of(id) {
                Some(t) => self.save_present(|o| o.look.template = t.into()),
                None => return,
            },
        }
        self.redraw_one(id);
    }

    pub fn toggle_present(self: &Arc<Self>) {
        if std::mem::replace(&mut self.m.lock().present_busy, true) {
            return;
        }
        self.say("");
        self.back("bắt đầu hoặc dừng chiếu", |p| {
            let pr = &p.s.present;
            if pr.active() {
                pr.stop();
            } else if let Err(e) = pr.start() {
                log!("trình chiếu: {e}");
                p.say(e.text);
            }
            p.find_screens();
            p.m.lock().present_busy = false;
        });
    }

    /// Hiện danh sách màn hình phụ dưới nút Đổi.
    fn pick_screen(&self) {
        let list = self.m.lock().outlets.clone();
        let now = pick_outlet(&list, &self.s.present.get().screen).unwrap_or_default();
        let n = unsafe {
            let menu = CreatePopupMenu();
            for (i, o) in list.iter().enumerate().filter(|(_, o)| !o.primary) {
                let t = format!("{}, {} × {}", o.name, o.at.w, o.at.h);
                AppendMenuW(menu, if o.key == now.key { MF_CHECKED } else { 0 }, i + 1, wide(&t).as_ptr());
            }
            let (x, y) = cursor();
            let n = TrackPopupMenu(menu, TPM_RETURNCMD, x, y, 0, hw(self.wnd()), null());
            DestroyMenu(menu);
            n
        };
        if let Some(o) = usize::try_from(n - 1).ok().and_then(|i| list.get(i)) {
            self.save_present(|p| p.screen = o.key.clone());
        }
    }

    fn pick_art(self: &Arc<Self>, what: &str, name: &'static str, most: (i32, i32), clear: bool, field: fn(&mut Backdrop) -> &mut String) {
        let Some(from) = open_file(self.wnd(), &format!("Chọn ảnh {what}")) else { return };
        self.say("Đang đọc ảnh");
        self.back("đọc ảnh trình chiếu", move |p| match keep_art(&from, &p.s.data_dir, name, most.0, most.1, clear) {
            Err(e) => p.say(e.text),
            Ok(path) => {
                p.set_art(&path.to_string_lossy(), field);
                p.say("");
            }
        });
    }

    pub fn set_art(&self, path: &str, field: impl FnOnce(&mut Backdrop) -> &mut String) {
        let mut old = String::new();
        self.save_present(|o| old = std::mem::replace(field(&mut o.look), path.into()));
        if !old.is_empty() {
            go("dọn ảnh cũ", move || {
                std::thread::sleep(secs(10)); // cửa sổ chiếu có thể còn đang đọc tệp cũ
                let _ = std::fs::remove_file(old);
            });
        }
    }
}

impl PresentPage {
    /// Vẽ khung xem trước bằng đúng phần vẽ của máy chiếu; false là không có gì đổi.
    fn draw_preview(&mut self, k: &Skin, look: Backdrop) -> bool {
        let now = Local::now();
        let key = Some((look, now.format("%H:%M").to_string()));
        if self.drawn == key {
            return false;
        }
        let Some(mut s) = Surface::new(k.px(PREVIEW_W), k.px(PREVIEW_H), BACK) else { return false };
        if let Some((look, _)) = &key {
            self.art.draw(&mut s, look, now);
        }
        (self.drawn, self.preview) = (key, Some(s));
        true
    }
}

/* ---- hộp thoại chọn tệp ---- */

fn file_dialog(owner: Wnd, title: &str, kinds: &str, path: &Path, save: bool) -> Option<PathBuf> {
    // các mục trong kinds ngăn nhau bằng dấu |, Windows cần ký tự 0
    let filter: Vec<u16> = kinds.split('|').flat_map(wide).chain([0]).collect();
    let mut file = [0u16; 1024];
    put_text(&mut file, &path.to_string_lossy());
    let (title, ext) = (wide(title), wide("png"));
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = hw(owner);
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = file.as_mut_ptr();
        o.nMaxFile = file.len() as u32;
        o.lpstrTitle = title.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
        let ok = if save {
            o.lpstrDefExt = ext.as_ptr();
            o.Flags |= OFN_OVERWRITEPROMPT;
            GetSaveFileNameW(&mut o)
        } else {
            o.Flags |= OFN_FILEMUSTEXIST;
            GetOpenFileNameW(&mut o)
        };
        (ok != 0).then(|| narrow(&file).into())
    }
}

fn open_file(owner: Wnd, title: &str) -> Option<PathBuf> {
    file_dialog(owner, title, "Ảnh JPEG hoặc PNG|*.jpg;*.jpeg;*.png", Path::new(""), false)
}

/// Hỏi nơi lưu ảnh, path là tên gợi ý. None là người dùng thôi.
pub fn ask_save(owner: Wnd, title: &str, path: &Path) -> Option<PathBuf> {
    file_dialog(owner, title, "Ảnh PNG (*.png)|*.png|Ảnh JPG (*.jpg)|*.jpg", path, true)
}
