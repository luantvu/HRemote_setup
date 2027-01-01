use super::*;
use crate::account::Options;
use crate::guard::*;
use crate::ready::{may_stay_awake, Reviver};
use crate::tailscale::{TailState, TAIL_DOWN};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::channel;

fn ward(code: Option<u32>) -> (Ward, Arc<AtomicU32>) {
    let (tx, done) = channel();
    let killed = Arc::new(AtomicU32::new(0));
    match code {
        Some(c) => tx.send(c).unwrap(),
        None => std::mem::forget(tx),
    }
    let k = killed.clone();
    (Ward { done, kill: Box::new(move || {
        k.fetch_add(1, Ordering::SeqCst);
    }) }, killed)
}

#[test]
fn restarts() {
    let (first, _) = ward(Some(2));
    let (second, killed) = ward(None);
    let (last, _) = ward(Some(EXIT_ASKED));
    let next = RefCell::new(vec![last, second]);
    let (opens, told, asked) = (RefCell::new(vec![]), RefCell::new(Vec::<String>::new()), Cell::new(0));
    let g = Guardian {
        every: ms(1),
        // Hỏng năm lần rồi lại sống thì chưa phải treo; sau đó mới treo hẳn.
        alive: Box::new(|| {
            asked.set(asked.get() + 1);
            if asked.get() == 6 { Ok(true) } else { Err(err("không trả lời")) }
        }),
        taken: Box::new(|| false),
        pause: Box::new(|_| ()),
        tell: Box::new(|why| told.borrow_mut().push(why.into())),
        start: Box::new(|open| {
            opens.borrow_mut().push(open);
            Ok(next.borrow_mut().pop().unwrap())
        }),
    };
    g.run(first).unwrap();
    drop(g);
    let told = told.into_inner();
    assert!(told.len() == 2 && told[0].contains("mã 2") && told[1].contains("treo"), "{told:?}");
    assert_eq!((killed.load(Ordering::SeqCst), asked.get()), (1, 6 + GUARD_MISSES));
    assert_eq!(opens.into_inner(), [false, true], "không giữ trạng thái cửa sổ");
}

#[test]
fn leaves() {
    let quiet = |taken: bool| Guardian {
        every: secs(3600),
        alive: Box::new(|| Ok(false)),
        taken: Box::new(move || taken),
        pause: Box::new(|_| ()),
        tell: Box::new(|_| ()),
        start: Box::new(|_| panic!("mở thêm bản nữa")),
    };
    for code in [EXIT_ASKED, EXIT_LOGOFF] {
        quiet(false).run(ward(Some(code)).0).unwrap();
    }
    quiet(true).run(ward(Some(1)).0).unwrap(); // người dùng đã tự mở lại
}

#[test]
fn alive() {
    let x = start();
    let ask = || {
        let v: serde_json::Value = serde_json::from_slice(&x.call("GET", "/api/alive", "", &local()).body).unwrap();
        v["stuck"].as_str().unwrap_or("").to_string()
    };
    assert_eq!(ask(), "");
    let hold = x.pc.0.lock(); // phần chụp màn hình không trả lời
    let got = x.s.stuck(ms(20));
    drop(hold);
    assert!(got.unwrap().contains("chụp"));
    let hold = x.s.m.lock();
    let got = x.s.stuck(ms(20));
    drop(hold);
    assert!(got.unwrap().contains("kết nối"));
    assert_eq!(ask(), "");
    assert_eq!(x.call("GET", "/api/alive", "", &remote()).code, 403);
}

#[test]
fn revive() {
    let st = RefCell::new(TailState { url: "https://x".into(), ..TailState::default() });
    let (serves, launches, gone) = (Cell::new(0), Cell::new(0), Cell::new(false));
    let mut v = Reviver {
        state: Box::new(|| st.borrow().clone()),
        serve: Box::new(|| {
            serves.set(serves.get() + 1);
            Ok(None)
        }),
        gone: Box::new(|| gone.get()),
        launch: Box::new(|| {
            launches.set(launches.get() + 1);
            Ok(())
        }),
        misses: 0,
        last: None,
    };
    let mut now = Instant::now();
    let mut step = |o: Options| {
        now += secs(60);
        v.step(o, now)
    };
    for _ in 0..5 {
        assert!(!step(Options::default()) && serves.get() == 0, "tự bật khi người dùng chưa từng bật");
    }
    st.borrow_mut().serving = true;
    assert!(step(Options::default()), "không nhớ là đã dùng");
    let on = Options { served: true, ..Options::default() };
    st.borrow_mut().serving = false;
    step(on);
    assert_eq!(serves.get(), 0, "một lần hỏi hỏng chưa đủ");
    for _ in 0..4 {
        step(on);
    }
    assert_eq!(serves.get(), 1);
    *st.borrow_mut() = TailState { problem: TAIL_DOWN.into(), ..TailState::default() };
    for _ in 0..6 {
        step(on);
    }
    assert_eq!(launches.get(), 0, "chương trình vẫn đang chạy");
    gone.set(true);
    step(on);
    assert_eq!((launches.get(), serves.get()), (1, 1));
    let sleepy = Options { may_sleep: true, ..on };
    assert!(may_stay_awake(on, true) && !may_stay_awake(on, false) && !may_stay_awake(Options::default(), true) && !may_stay_awake(sleepy, true));
}
