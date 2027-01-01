//! Bộ công cụ vẽ khi trình chiếu.

use crate::desktop::{rect, Rect};
use crate::present::area::{tool_spot, Pt};
use crate::present::draw::*;

fn board(t: Tool) -> Board {
    let bounds = |m: &Mark| rect(m.pts[0].0, m.pts[0].1, 20 + 10 * m.text.len() as i32, 40);
    let mut b = Board::new(800, 600, 1.0, bounds, Memory::new());
    b.pick(t);
    b
}

fn stroke(b: &mut Board, shift: bool, pts: &[Pt]) {
    b.press(pts[0], false);
    for &p in &pts[1..] {
        b.moved(p, shift);
    }
    b.release(pts[pts.len() - 1]);
}

fn key(b: &mut Board, k: u32) -> Act {
    b.key(k, false, false)
}

#[test]
fn shapes() {
    for (tool, shift, to, want) in [
        (Tool::Rect, false, (200, 150), (200, 150)),
        (Tool::Rect, true, (200, 150), (200, 200)),
        (Tool::Ellipse, true, (50, 90), (50, 50)),
        (Tool::Line, true, (200, 108), (200, 100)),
        (Tool::Arrow, false, (900, 700), (799, 599)), // không ra ngoài vùng
        (Tool::Marker, true, (300, 140), (300, 100)),
    ] {
        let mut b = board(tool);
        stroke(&mut b, shift, &[(100, 100), (120, 130), to]);
        assert_eq!(b.marks.len(), 1);
        assert_eq!(b.marks[0].pts[1], want, "{tool:?}");
    }
    let mut b = board(Tool::Rect);
    stroke(&mut b, false, &[(100, 100), (101, 101)]);
    assert!(b.marks.is_empty(), "chỉ bấm mà không kéo thì không được để lại hình");
}

#[test]
fn undo_and_steps() {
    let mut b = board(Tool::Step);
    for i in 0..3 {
        stroke(&mut b, false, &[(100 + 100 * i, 100)]);
    }
    b.pick(Tool::Select);
    stroke(&mut b, false, &[(200, 100)]);
    key(&mut b, KEY_DELETE);
    assert_eq!((b.marks.len(), b.marks[1].number), (2, 2), "số bước phải lùi lại sau khi xóa");
    b.key('Z' as u32, true, false);
    assert_eq!((b.marks.len(), b.marks[2].number), (3, 3), "hoàn tác phải trả lại đủ ba số");
    // Kéo một hình là một bước hoàn tác, dù chuột đi qua nhiều điểm.
    let n = b.undo.len();
    stroke(&mut b, false, &[(100, 100), (110, 100), (140, 160)]);
    assert_eq!((b.marks[0].pts[0], b.undo.len()), ((140, 160), n + 1));
    b.back();
    assert_eq!(b.marks[0].pts[0], (100, 100));
}

#[test]
fn polygon() {
    let mut b = board(Tool::Pen);
    let corners = [(100, 100), (200, 100), (200, 200)];
    for p in corners {
        b.press(p, true); // giữ Ctrl ở công cụ nào cũng được
        b.release(p);
    }
    b.press((104, 103), true);
    assert!(b.poly.is_none() && b.marks.len() == 1 && b.marks[0].closed, "bấm lại gần điểm đầu phải khép kín");
    assert!(b.marks[0].covers((180, 130)) && !b.marks[0].covers((110, 190)));
    b.release((104, 103));
    b.pick(Tool::Polygon);
    for p in corners {
        b.press((p.0 + 300, p.1), false);
    }
    key(&mut b, KEY_BACK);
    key(&mut b, KEY_ENTER);
    assert!(b.marks.len() == 2 && !b.marks[1].closed && b.marks[1].pts.len() == 2, "{:?}", b.marks);
}

#[test]
fn text() {
    let mut b = board(Tool::Text);
    b.press((300, 300), false);
    "vie\u{8}\u{8}i1".chars().for_each(|c| b.typed(c));
    key(&mut b, '5' as u32); // đang gõ thì số là chữ, không đổi công cụ
    b.key(KEY_ENTER, false, true);
    "ệx\u{8}".chars().for_each(|c| b.typed(c));
    key(&mut b, KEY_ENTER);
    assert_eq!((b.marks.len(), b.marks[0].text.as_str(), b.mem.tool), (1, "vi1\nệ", Tool::Text));
    b.pick(Tool::Select);
    b.double((310, 310));
    b.typed('!');
    key(&mut b, KEY_ESC);
    assert_eq!(b.marks[0].text, "vi1\nệ", "Esc phải trả lại chữ cũ");
    b.double((310, 310));
    b.typed('!');
    key(&mut b, KEY_ENTER);
    assert_eq!((b.marks.len(), b.marks[0].text.as_str()), (1, "vi1\nệ!"));
    b.pick(Tool::Text);
    b.press((600, 500), false);
    key(&mut b, KEY_ENTER);
    assert_eq!(b.marks.len(), 1, "ô chữ trống không được để lại gì");
}

#[test]
fn marquee() {
    let mut b = board(Tool::Rect);
    stroke(&mut b, false, &[(100, 100), (200, 200)]);
    stroke(&mut b, false, &[(300, 100), (400, 200)]);
    b.pick(Tool::Select);
    stroke(&mut b, false, &[(50, 50), (350, 250)]);
    assert_eq!(b.picked.len(), 1, "quét sang phải chỉ chọn hình lọt hẳn");
    stroke(&mut b, false, &[(350, 250), (50, 50)]);
    assert_eq!(b.picked.len(), 2, "quét sang trái chọn cả hình bị chạm");
    b.key(ARROW_RIGHT, false, true);
    assert_eq!((b.marks[0].pts[0].0, b.marks[1].pts[0].0), (110, 310));
}

#[test]
fn keys() {
    let mut b = board(Tool::Pen);
    for (k, t) in TOOL_KEYS.chars().zip(TOOLS) {
        key(&mut b, k as u32);
        assert_eq!(b.mem.tool, t, "phím {k}");
    }
    key(&mut b, KEY_PAD0 + 3);
    assert_eq!(b.mem.tool, Tool::Rect);
    for (k, ctrl, shift, want) in [
        (KEY_ENTER, false, false, Act::Copy),
        ('C' as u32, true, false, Act::Copy),
        ('S' as u32, true, false, Act::Save),
        ('S' as u32, true, true, Act::SaveAs),
        (KEY_ESC, false, false, Act::Close),
    ] {
        assert_eq!(b.key(k, ctrl, shift), want, "phím {k:x}");
    }
}

#[test]
fn esc() {
    let mut b = board(Tool::Rect);
    stroke(&mut b, false, &[(100, 100), (200, 200)]);
    assert_eq!(key(&mut b, KEY_ESC), Act::Close, "vừa vẽ xong, bấm Esc một lần phải thôi vẽ");
    b.pick(Tool::Select);
    assert_eq!(key(&mut b, KEY_ESC), Act::Nothing);
    assert!(b.picked.is_empty());
    assert_eq!(key(&mut b, KEY_ESC), Act::Close);
}

#[test]
fn colors() {
    let mut b = board(Tool::Pen);
    let red = b.mem.color;
    b.pick(Tool::Marker);
    assert_ne!(b.mem.color, red, "bút đánh dấu phải có màu riêng");
    b.tap(Button::Color(4), 0, false);
    b.pick(Tool::Pen);
    assert_eq!(b.mem.color, red, "màu của bút đánh dấu không được lây sang bút vẽ");
    b.pick(Tool::Marker);
    assert_eq!(b.mem.color, 4, "bút đánh dấu phải nhớ màu đã chọn");
}

#[test]
fn toolbar() {
    let mut b = board(Tool::Text);
    b.press((100, 100), false);
    b.typed('a');
    let bar = b.bar();
    for (i, c) in bar.spots.iter().enumerate() {
        assert!(rect(0, 0, bar.w, bar.h).holds(c.at), "nút {:?} nằm ngoài thanh", c.id);
        for o in &bar.spots[i + 1..] {
            assert!(!c.at.meets(o.at), "nút {:?} đè lên nút {:?}", c.id, o.id);
        }
    }
    for (id, x) in [(Button::Size, 199), (Button::Edge, 0)] {
        let r: Rect = b.bar().find(id);
        b.tap(id, r.x + x, false);
        b.drag = Drag::None;
    }
    let m = b.editing.as_ref().unwrap();
    assert_eq!((m.px, m.letters.edge), (60.0, 0));
    b.tap(Button::Font(1), 0, false);
    key(&mut b, KEY_ENTER);
    b.pick(Tool::Select);
    stroke(&mut b, false, &[(105, 105)]);
    let n = b.undo.len();
    b.tap(Button::Fill(Some(2)), 0, false);
    let m = &b.marks[0];
    assert!(m.letters.italic && m.letters.bold && m.fill == ALPHAS[2] && b.undo.len() == n + 1, "{m:?}");
    assert_eq!(b.mem.fill, None, "mức tô của chữ không được lây sang khung");
}

#[test]
fn tool_bar_spot() {
    let screen = rect(0, 0, 1920, 1080);
    let area = rect(100, 100, 900, 600);
    let taken = rect(200, 712, 700, 52);
    let at = tool_spot(area, screen, taken, 756, 124, 10);
    assert!(!at.meets(area) && !at.meets(taken) && screen.holds(at), "{at:?}");
    let taken = rect(600, 1016, 700, 52);
    let at = tool_spot(screen, screen, taken, 756, 124, 10);
    assert!(!at.meets(taken) && screen.holds(at), "{at:?}");
}
