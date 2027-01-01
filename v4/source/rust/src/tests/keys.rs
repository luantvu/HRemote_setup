use super::*;
use crate::keygrab::*;
use crate::progress::{percent_of, progress_text, Pace};
use std::collections::HashSet;

const E: u32 = 'E' as u32;
const Q: u32 = 'Q' as u32;
const S: u32 = 'S' as u32;
const TAB: u32 = 0x09;
const F4: u32 = 0x73;

#[test]
fn grab() {
    const D: bool = false; // nhấn
    const U: bool = true; // nhả
    let cases: &[(&str, bool, &[(u32, bool, bool)])] = &[
        ("Win+E", true, &[(LWIN, D, true), (E, D, true), (E, U, true), (LWIN, U, true)]),
        ("Ctrl+Q", true, &[(LCTRL, D, true), (Q, D, true), (Q, U, true), (LCTRL, U, true)]),
        ("nhả Ctrl trước", true, &[(RCTRL, D, true), (Q, D, true), (RCTRL, U, true), (Q, D, true), (Q, U, true), (Q, D, false)]),
        ("Alt+Tab, Alt+F4", true, &[(LALT, D, true), (TAB, D, true), (TAB, U, true), (F4, D, true), (F4, U, true), (LALT, U, true)]),
        ("Win+Shift+S", true, &[(LWIN, D, true), (LSHIFT, D, true), (S, D, true), (S, U, true), (LSHIFT, U, true), (LWIN, U, true)]),
        ("gõ chữ thường", true, &[(Q, D, false), (Q, U, false), (LSHIFT, D, false), (Q, D, false), (Q, U, false), (LSHIFT, U, false)]),
        ("chữ của bộ gõ", true, &[(LCTRL, D, true), (0xE7, D, false), (0xE7, U, false)]),
        ("phím âm lượng", true, &[(0xAF, D, false), (0xAF, U, false)]),
        ("Print Screen", true, &[(PRINT, D, true), (PRINT, U, true)]),
        ("đã tắt", false, &[(LWIN, D, false), (E, D, false), (E, U, false), (LWIN, U, false)]),
    ];
    for (name, on, steps) in cases {
        let mut g = KeyGrab::default();
        let mut here = HashSet::new();
        for (i, &(vk, up, want)) in steps.iter().enumerate() {
            let got = g.take(vk, up, *on, |vk| here.contains(&vk));
            assert_eq!(got, want, "{name}: bước {i}, phím {vk:#x}");
            if !got {
                if up { here.remove(&vk) } else { here.insert(vk) };
            }
        }
    }
}

// Ctrl nhấn trước khi vào cửa sổ điều khiển thì máy này phải thấy lúc nhả, còn phím bấm
// kèm vẫn sang máy đích.
#[test]
fn held_before() {
    let mut g = KeyGrab::default();
    let was = |vk| vk == LCTRL;
    assert!(!g.take(LCTRL, false, true, was), "chặn Ctrl đang giữ sẵn");
    assert!(g.take(Q, false, true, was) && g.take(Q, true, true, was), "Q không sang máy đích");
    assert!(!g.take(LCTRL, true, true, was), "Ctrl bị kẹt trên máy này");
}

// Mất kết nối giữa chừng: phím đã chặn vẫn chặn tới lúc nhả, phím mới thì không.
#[test]
fn lost() {
    let mut g = KeyGrab::default();
    g.take(LALT, false, true, |_| false);
    assert!(g.take(LALT, true, false, |_| false) && !g.take(LALT, false, false, |_| false));
}

#[test]
fn progress() {
    const MB: i64 = 1 << 20;
    for (done, size, speed, percent, text) in [
        (0, 100 * MB, 0, 0, "0 KB / 100 MB"),
        (25 * MB, 100 * MB, 5 * MB, 25, "25,0 MB / 100 MB, 5,0 MB/giây, còn 15 giây"),
        (100 * MB - 1, 100 * MB, 5 * MB, 99, "100,0 MB / 100 MB, 5,0 MB/giây, còn vài giây"),
        (100 * MB + 2048, 100 * MB, 5 * MB, 100, "100 MB, đang hoàn tất"),
        (0, 1200 * MB, 10 * MB, 0, "0 KB / 1,2 GB, 10,0 MB/giây, còn 2 phút"),
        (0, 7260 * MB, MB, 0, "0 KB / 7,1 GB, 1,0 MB/giây, còn 2 giờ 1 phút"),
        (0, 0, 0, 100, "0 KB, đang hoàn tất"),
    ] {
        assert_eq!(percent_of(done, size), percent, "{done}/{size}");
        assert_eq!(progress_text(done, size, speed as f64), text);
    }
}

#[test]
fn pace() {
    let mut p = Pace::default();
    let at = Instant::now();
    for i in 0..40 {
        p.sample(at + ms(i * 250), i as i64 * 250); // 10 giây ở 1000 byte mỗi giây
    }
    assert!((990.0..1010.0).contains(&p.speed), "{}", p.speed);
    for i in 0..40 {
        p.sample(at + secs(10) + ms(i * 250), 39 * 250); // rồi mạng đứng
    }
    assert!(p.speed < 100.0, "mạng đứng mà vẫn báo {}", p.speed);
}
