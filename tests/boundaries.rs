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
