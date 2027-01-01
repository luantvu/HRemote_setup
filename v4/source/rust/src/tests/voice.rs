use super::*;
use crate::voice::{Voice, MAX_VOICE, MODEL};
use base64::prelude::*;
use serde_json::{json, Value};

const SECRET: &str = "AIzaTest-key_1";

struct Google {
    reply: String,
    status: u16,
    asked: Value,
}

#[test]
fn voice() {
    let g = Arc::new(Mutex::new(Google {
        reply: r#"{"status":"completed","steps":[{"type":"user_input","content":[{"type":"text","text":"sai"}]},{"type":"model_output","content":[{"type":"text","text":" Chào anh Hùng. "}]}]}"#.into(),
        status: 200,
        asked: Value::Null,
    }));
    let me = g.clone();
    let (base, srv) = web(move |r, w| {
        if r.header("x-goog-api-key") != SECRET {
            w.status(400);
            return w.text(r#"[{"error":{"message":"API key not valid.","details":[{"reason":"API_KEY_INVALID"}]}}]"#);
        }
        if r.method == "GET" && r.path == format!("/models/{MODEL}") {
            return w.text(r#"{"name":"models/x"}"#);
        }
        assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/interactions"));
        let b = r.read_all(64 << 20).unwrap();
        let mut g = me.lock();
        g.asked = serde_json::from_slice(&b).unwrap();
        w.status(g.status);
        w.text(&g.reply);
    });
    let x = start_with(Pc::new(300, 200), |s| s.voice.base = format!("{base}/"));
    let mine = with_key(&x.pair("x"));
    let run = |want: u16, path: &str, body: &[u8], h: &Head| {
        let r = x.call(if body.is_empty() { "GET" } else { "POST" }, path, body, h);
        assert_eq!(r.code, want, "{path}: {}", r.text());
        r.text()
    };
    let say = |want: u16, mime: &str, audio: &[u8], source: &str| {
        let mut parts = vec![("audio", "a", mime, audio)];
        if !source.is_empty() {
            parts.push(("source", "", "", source.as_bytes()));
        }
        let (kind, b) = multipart(&parts);
        run(want, "/api/voice", &b, &with(mine.clone(), "Content-Type", &kind))
    };
    let setup = |want: u16, b: Value| run(want, "/api/voice/setup", b.to_string().as_bytes(), &mine);

    run(401, "/api/voice", b"", &remote());
    run(401, "/api/voice/setup", br#"{"key":"a"}"#, &remote());
    let got = run(200, "/api/voice", b"", &mine);
    assert!(got.contains(r#""ready":false"#) && got.contains(r#""words":[]"#), "{got}");
    assert!(say(409, "audio/wav", b"abc", "").contains("Chưa có khóa"));
    setup(409, json!({"key": "sai"}));
    setup(409, json!({"key": "a\nb"}));
    assert!(x.s.voice.get().key.is_empty(), "đã lưu khóa sai");
    let got = setup(200, json!({"key": format!(" {SECRET} "), "words": ["HRemote", " Hà  Nội ", "", "HRemote"]}));
    assert!(got.contains(r#""ready":true"#) && !got.contains(SECRET), "{got}");
    let file = String::from_utf8(read_file(&x.dir.join("d/voice.json"))).unwrap();
    assert!(!file.contains(SECRET), "khóa nằm nguyên trong tệp");

    assert_eq!(say(200, "audio/wav", b"abc", "").trim(), r#"{"text":"Chào anh Hùng."}"#);
    {
        let a = &g.lock().asked;
        let i = &a["input"][0];
        let conf = &a["generation_config"]["transcription_config"];
        assert!(a["model"] == MODEL && a["store"] == false && i["type"] == "audio" && i["mime_type"] == "audio/wav", "{a}");
        assert_eq!(i["data"], BASE64_STANDARD.encode("abc"));
        assert_eq!(conf["custom_vocabulary"], json!(["HRemote", "Hà Nội"]));
        assert!(conf["mode"]["type"] == "smart" && conf["mode"]["source_text"].is_null());
    }
    say(200, "audio/m4a", b"abc", "Câu cũ");
    assert_eq!(g.lock().asked["generation_config"]["transcription_config"]["mode"]["source_text"], "Câu cũ");
    say(400, "text/html", b"abc", "");
    say(400, "audio/wav", b"", "");
    say(413, "audio/wav", &vec![b'a'; MAX_VOICE + 1], "");
    say(413, "audio/wav", &vec![b'a'; MAX_VOICE + (3 << 20)], "");

    let reply = |r: &str, s: u16| {
        let mut g = g.lock();
        (g.reply, g.status) = (r.into(), s);
    };
    reply(r#"{"status":"completed","steps":[]}"#, 200);
    assert!(say(409, "audio/wav", b"abc", "").contains("không nghe ra"));
    say(200, "audio/wav", b"abc", "xóa hết"); // sửa thành rỗng là hợp lệ
    reply(r#"{"error":{"message":"quota"}}"#, 429);
    assert!(say(409, "audio/wav", b"abc", "").contains("hết lượt"));
    reply(r#"{"error":{"message":"Unknown name"}}"#, 400);
    assert!(say(409, "audio/wav", b"abc", "").contains("Unknown name"));

    // Mở lại chương trình thì khóa vẫn dùng được; sửa danh sách từ không mất khóa.
    setup(200, json!({"words": []}));
    assert_eq!(Voice::load(&x.dir.join("d")).key().unwrap(), SECRET);
    assert!(setup(200, json!({"forget": true})).contains(r#""ready":false"#));
    srv.stop();
    sleep(1300); // kết nối đang nghỉ được kiểm tra mỗi giây
    let got = setup(409, json!({ "key": SECRET }));
    assert!(got.contains("chưa kết nối được tới Google"), "{got}");
}
