use super::*;
use ratatui::backend::TestBackend;
fn part(cid: u64, title: &str) -> Part {
    Part {
        bv: "BV1aaaaaaaaa".into(),
        aid: 1,
        cid,
        n: cid,
        title: title.into(),
        seconds: 60,
        date: 1700000000,
    }
}
fn screen(app: &App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| app.render(f)).unwrap();
    let buffer = t.backend().buffer();
    let mut out = String::new();
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let text = buffer[(x, y)].symbol();
            out.push_str(text);
            x += ratatui::text::Span::raw(text).width().max(1) as u16;
        }
        out.push('\n');
    }
    out
}
#[test]
fn narrow_chinese_and_filtered_multi_use_stable_ids() {
    let mut app = App::new("中文名字".into(), ".".into());
    app.r.parts = vec![
        part(1, "甲：非常长的中文标题".repeat(8).as_str()),
        part(2, "乙：另外一条超长标题"),
        part(3, "乙：同稿另一分P"),
    ];
    let report = std::mem::take(&mut app.r);
    app.replace_report(report);
    app.b.mark(&app.r, ' ');
    app.edit_filter("乙");
    app.b.cursor = 1;
    app.b.mark(&app.r, ' ');
    assert_eq!(
        app.b.selected,
        HashSet::from([app.r.parts[0].key(), app.r.parts[2].key()])
    );
    let s = screen(&app, 32, 12);
    assert!(s.contains("另外一条") && s.contains("✓") && !s.contains("甲："));
    app.b.mark(&app.r, 'i');
    assert!(
        app.b.selected.contains(&app.r.parts[0].key())
            && app.b.selected.contains(&app.r.parts[1].key())
    );
    assert!(!app.b.selected.contains(&app.r.parts[2].key()));
    app.b.filter.clear();
    app.update_filter();
    app.b.cursor = 0;
    app.detail = Some(0);
    let s = screen(&app, 30, 16);
    assert!(s.contains("详情") && s.contains("非常长"));
}
#[test]
fn report_never_promises_all_even_without_errors() {
    let r = Report {
        ended: true,
        ..Report::default()
    };
    assert!(r.summary().contains("不是充电总目录"));
    assert!(r.summary().contains("结果可能不全"));
    let mut app = App::new("".into(), ".".into());
    app.scanning = false;
    assert!(screen(&app, 84, 12).contains("本次未发现"));
}

fn dummy() -> Api {
    Api::new(None, Some("http://127.0.0.1:9".parse().unwrap())).unwrap()
}
#[test]
fn large_selection_survives_filter_changes_reordering_and_tab_navigation() {
    let (tx, _rx) = transport();
    let api = dummy();
    let mut app = App::new("示例".into(), ".".into());
    let mut report = Report::default();
    for i in 1..=10_000 {
        report
            .parts
            .push(part(i, if i % 2 == 0 { "夜航" } else { "晨间" }));
    }
    app.replace_report(report);
    app.key(K::End, &api, &tx);
    app.key(K::Char(' '), &api, &tx);
    let key = app.r.parts.last().unwrap().key();
    app.key(K::Char('/'), &api, &tx);
    app.edit_filter("夜");
    app.key(K::Enter, &api, &tx);
    assert_eq!(app.index.len(), 5000);
    assert_eq!(app.b.cursor, 4999);
    app.key(K::Char('a'), &api, &tx);
    assert_eq!(app.b.selected.len(), 5000);
    app.key(K::Char('3'), &api, &tx);
    app.key(K::Char('1'), &api, &tx);
    assert_eq!(app.b.cursor, 4999);
    let mut report = app.r.clone();
    report.parts.reverse();
    app.replace_report(report);
    assert_eq!(app.index.row(app.b.cursor).unwrap().key, key);
    assert_eq!(app.b.selected.len(), 5000);
    app.key(K::Esc, &api, &tx);
    app.key(K::PageDown, &api, &tx);
    assert_eq!(app.b.cursor, app.page);
    assert!(app.b.selected.contains(&key));
    assert!(screen(&app, 40, 14).contains("夜航"));
}
#[test]
fn stale_plan_and_duplicate_queued_ids_are_rejected() {
    let mut app = App::new("测试".into(), ".".into());
    let (tx, _rx) = transport();
    let api = dummy();
    let part = part(1, "本地合成");
    let k = part.key();
    app.replace_report(Report {
        parts: vec![part],
        ..Report::default()
    });
    let a = Track {
        q: crate::Quality {
            id: 30280,
            codec: "mp4a.40.2".into(),
        },
        rate: 128000,
        desc: "128 kb/s".into(),
        url: String::new(),
    };
    let tracks = Tracks {
        video: vec![],
        audio: vec![a],
    };
    let mut c = Choice::first(&tracks).unwrap();
    c.mode = Mode::Audio;
    app.tracks.insert(k.clone(), tracks);
    app.choices.insert(k.clone(), c);
    app.pre.push(k.clone());
    app.enqueue();
    assert!(app.queue.is_empty() && app.note.contains("变更"));
    app.b.selected.insert(k);
    app.enqueue();
    app.enqueue();
    assert_eq!(app.queue.len(), 1);
    assert_eq!(app.stats.waiting, 1);
    app.key(K::Char('x'), &api, &tx);
    assert_eq!(app.stats.waiting, 0);
    assert_eq!(app.stats.cancelled, 1);
    app.key(K::Char('r'), &api, &tx);
    app.key(K::Char('r'), &api, &tx);
    assert_eq!(app.stats.waiting, 1);
    assert_eq!(app.stats.cancelled, 0);
}

#[test]
fn progress_bursts_do_not_overwrite_terminal_events_or_starve_control_messages() {
    let mut app = App::new("测试".into(), ".".into());
    let (tx, rx) = transport();
    let api = dummy();
    app.queue.push(Entry {
        p: part(1, "测试"),
        c: Choice {
            mode: Mode::Both,
            audio: None,
            video: None,
        },
        state: State::Running,
        msg: String::new(),
        stop: Cancel::default(),
    });
    app.running = Some(0);
    for i in 0..100_000 {
        tx.progress(0, i.to_string());
    }
    assert!(rx.try_recv().is_err());
    assert!(app.tick(&api, &tx, &rx));
    assert_eq!(app.queue[0].msg, "99999");
    tx.progress(0, "99%".into());
    tx.events
        .send(jobs::Job::End(0, Err(anyhow::anyhow!("拒绝示例"))))
        .unwrap();
    app.tick(&api, &tx, &rx);
    tx.progress(0, "stale".into());
    assert!(!app.tick(&api, &tx, &rx));
    assert!(app.queue[0].msg.contains("拒绝示例"));
    assert_eq!(app.stats.failed, 1);
    for _ in 0..32 {
        assert!(tx.events.try_send(jobs::Job::ProbeEnd(None)).is_ok());
    }
    assert!(matches!(
        tx.events.try_send(jobs::Job::ProbeEnd(None)),
        Err(std::sync::mpsc::TrySendError::Full(_))
    ));
}

#[test]
fn all_tabs_and_input_fit_tiny_cjk_and_wide_terminals() {
    let mut app = App::new("台风🌪️测试".into(), ".".into());
    app.replace_report(Report {
        parts: vec![part(9, &"组合字 e\u{301} 测试 / 山风🌱".repeat(24))],
        warnings: vec!["第 2 页：网络中断".into()],
        ..Report::default()
    });
    app.scanning = false;
    for (w, h) in [
        (5, 3),
        (18, 7),
        (32, 12),
        (40, 14),
        (64, 10),
        (80, 24),
        (109, 19),
        (110, 19),
        (132, 30),
        (160, 39),
    ] {
        for tab in Tab::ALL {
            app.switch(tab);
            let shown = screen(&app, w, h);
            assert!(!shown.trim().is_empty());
            app.detail = Some(0);
            let _ = screen(&app, w, h);
            app.detail = None;
        }
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| {
            view::input(
                f,
                &app.colors,
                "【链接】https://m.bilibili.com/space/42",
                "",
            )
        })
        .unwrap();
    }
}
#[test]
fn scrolling_past_the_end_of_long_details_can_immediately_reverse() {
    let mut app = App::new("示例".into(), ".".into());
    app.replace_report(Report {
        parts: vec![part(1, &"窄屏标题".repeat(80))],
        ..Report::default()
    });
    app.detail = Some(u16::MAX);
    let end = screen(&app, 32, 12);
    assert!(end.contains("返回"));
    let limit = app.detail_limit.get();
    assert!(limit > 0);
    let (tx, _) = transport();
    app.key(K::Up, &dummy(), &tx);
    assert_eq!(app.detail, Some(limit - 1));
}
