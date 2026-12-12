use bili_charge_tui::{
    api::Api,
    discovery::{parse, Input},
    media::filename,
    Part,
};
use url::Url;
#[test]
fn input_hosts_and_id_are_strict() {
    let a = Api::new(None, None).unwrap();
    assert_eq!(
        parse("https://space.bilibili.com/42/upload/video", &a).unwrap(),
        Input::Space(42)
    );
    assert_eq!(
        parse("https://m.bilibili.com/video/av12?p=2", &a).unwrap(),
        Input::Av(12)
    );
    assert!(matches!(
        parse("https://www.bilibili.com/video/BV1aaaaaaaaa/?p=2", &a),
        Ok(Input::Bv(_))
    ));
    for s in [
        "https://space.bilibili.com.evil/42",
        "file:///etc/passwd",
        "https://test@space.bilibili.com/42",
        "https://b23.tv:123/x",
        "https://www.bilibili.com/video/BV1a",
        "https://space.bilibili.com/0",
        "https://m.bilibili.com/space/18446744073709551616",
        "https://m.bilibili.com/space/0",
        "https://m.bilibili.com/space/4%32",
        "https://m.bilibili.com/space/42abc",
        "https://space.bilibili.com/42 https://www.bilibili.com/video/av1",
        "https://foreign.example/share?url=https://m.bilibili.com/space/42",
        "https://space.bilibili.com@foreign.example/42",
        "https://foreign.example@space.bilibili.com/42",
        "https://m.bilibili.com.example/space/42",
        "http://m.bilibili.com:8000/space/42",
        "https://m.bilibili.com/space/＋42",
    ] {
        assert!(parse(s, &a).is_err(), "{s}");
    }
}
#[test]
fn fixture_never_accepts_real_credentials_or_non_loopback() {
    for u in [
        "https://api.bilibili.com",
        "http://0.0.0.0:8080",
        "http://127.0.0.1:9/path",
    ] {
        assert!(Api::new(None, Some(Url::parse(u).unwrap())).is_err())
    }
    let f = Url::parse("http://127.0.0.1:9999/").unwrap();
    assert!(Api::new(Some("irrelevant".into()), Some(f.clone())).is_err());
    let a = Api::new(None, Some(f)).unwrap();
    assert!(a.validate_media("https://example.org/a").is_err());
    assert!(a.validate_media("http://127.0.0.1:9998/a").is_err());
}
#[test]
fn filenames_are_single_bounded_components() {
    let p = Part {
        bv: "BV1aaaaaaaaa".into(),
        aid: 3,
        cid: 4,
        n: 1,
        title: "../CON/..\\NUL:\u{0000}/中文🎵".repeat(100),
        seconds: 5,
        date: 0,
    };
    let n = filename(&p);
    assert_eq!(std::path::Path::new(&n).components().count(), 1);
    assert!(n.len() < 160 && !n.contains("..") && !n.contains('/') && !n.contains('\\'));
    assert!(n.is_char_boundary(n.len()));
}

#[test]
fn desktop_mobile_and_share_text_agree_without_trusting_the_caption() {
    let a = Api::new(None, None).unwrap();
    for s in [
        "【不是实际用户的昵称】\nm.bilibili.com/space/3546814607264216?share_medium=android",
        "https://m.bilibili.com/space/3546814607264216?mid=1#x",
        "space.bilibili.com/3546814607264216/upload/video",
        "【UID:1】https://m.bilibili.com/space/3546814607264216",
    ] {
        assert_eq!(parse(s, &a).unwrap(), Input::Space(3546814607264216));
    }
}

#[test]
fn short_chain_checks_every_location_stops_loops_and_never_sends_cookie() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };
    fn run(routes: &[(&'static str, &'static str)]) -> anyhow::Result<Input> {
        let routes = routes.to_vec();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let h = thread::spawn(move || {
            for (path, loc) in routes {
                let (mut sock, _) = server.accept().unwrap();
                let lines = BufReader::new(&sock)
                    .lines()
                    .map(|v| v.unwrap())
                    .take_while(|v| !v.is_empty())
                    .collect::<Vec<_>>();
                assert_eq!(lines[0], format!("GET /short/{path} HTTP/1.1"));
                assert!(lines
                    .iter()
                    .all(|l| !l.to_ascii_lowercase().starts_with("cookie:")));
                write!(sock,"HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            }
        });
        let a = Api::new(
            None,
            Some(Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()),
        )
        .unwrap();
        let result = parse("https://bili2233.cn/s", &a);
        h.join().unwrap();
        result
    }
    assert_eq!(
        run(&[
            ("s", "https://b23.tv/t"),
            ("t", "https://m.bilibili.com/space/42")
        ])
        .unwrap(),
        Input::Space(42)
    );
    assert!(run(&[("s", "/s#frag")])
        .unwrap_err()
        .to_string()
        .contains("循环"));
    for location in [
        "http://m.bilibili.com/space/42",
        "https://foreign.example/space/42",
        "https://user@b23.tv/x",
        "https://b23.tv:123/x",
    ] {
        assert!(run(&[("s", location)]).is_err());
    }
    assert!(run(&[
        ("s", "/1"),
        ("1", "/2"),
        ("2", "/3"),
        ("3", "/4"),
        ("4", "/5")
    ])
    .unwrap_err()
    .to_string()
    .contains("过多"));
}

#[test]
fn accepts_plain_av_and_full_width_punctuation_not_nested_or_ambiguous_urls() {
    let a = Api::new(None, Some(Url::parse("http://127.0.0.1:9/").unwrap())).unwrap();
    assert_eq!(parse("av42", &a).unwrap(), Input::Av(42));
    assert_eq!(
        parse(
            "复制链接：https://m.bilibili.com/video/av42，打开 App 查看。",
            &a
        )
        .unwrap(),
        Input::Av(42)
    );
    for bad in [
        "av0",
        "av+42",
        "av-1",
        "av11 av12",
        "https://space.bilibili.com/42，https://space.bilibili.com/43",
        "https://space.bilibili.com/42?next=https://foreign.example/",
    ] {
        assert!(parse(bad, &a).is_err(), "{bad}");
    }
    assert!(parse(&"测".repeat(6000), &a).is_err());
}
#[test]
fn duration_checks_are_relative_for_short_clips_and_absolute_for_long_parts() {
    use bili_charge_tui::api::matches_duration;
    assert!(!matches_duration(0.2, 1));
    assert!(!matches_duration(0.99, 2));
    assert!(matches_duration(2.038, 2));
    assert!(matches_duration(1115.328, 1116));
    assert!(!matches_duration(1100.0, 1116));
    assert!(!matches_duration(f64::NAN, 2));
}

#[cfg(unix)]
#[test]
fn private_session_rejects_symlinks_shared_modes_and_extra_links_without_logging_values() {
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        process::Command,
    };
    let t = tempfile::tempdir().unwrap();
    let config = t.path().join("bili-charge-tui");
    fs::create_dir(&config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o700)).unwrap();
    let target = t.path().join("fake");
    fs::write(&target, b"SESSDATA=not_a_real_session_303").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let session = config.join("session");
    let run = || {
        // Invalid target guarantees that no network request is made even on failure.
        let result = Command::new(env!("CARGO_BIN_EXE_bili-charge-tui"))
            .env("XDG_CONFIG_HOME", t.path())
            .arg("not_a_link")
            .output()
            .unwrap();
        assert!(!result.status.success());
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(
            err.contains("会话") && !err.contains("not_a_real_session_303"),
            "{err}"
        );
    };
    symlink(&target, &session).unwrap();
    run();
    fs::remove_file(&session).unwrap();
    fs::hard_link(&target, &session).unwrap();
    run();
    fs::remove_file(&target).unwrap();
    fs::set_permissions(&session, fs::Permissions::from_mode(0o644)).unwrap();
    run();
}
