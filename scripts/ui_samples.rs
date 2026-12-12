// Loaded only into a temporary test copy by bench.py; never part of the application.
use super::*;
use ratatui::backend::TestBackend;
use std::hint::black_box;
use std::time::Instant as Clock;

fn measure(mut f: impl FnMut()) -> Vec<u64> {
    for _ in 0..10 {
        f();
    }
    (0..101)
        .map(|_| {
            let t = Clock::now();
            f();
            t.elapsed().as_nanos() as u64
        })
        .collect()
}
#[test]
fn ui_perf_samples() {
    let api = Api::new(None, Some("http://127.0.0.1:9/".parse().unwrap())).unwrap();
    let mut result = serde_json::Map::new();
    let (tx, rx) = BENCH_CHANNEL();
    for n in [1000, 10_000] {
        let mut app = App::new("测试创作者".into(), ".".into());
        app.scanning = false;
        let mut report = Report::default();
        report.parts = (0..n)
            .map(|i| Part {
                bv: format!("BV1{i:09}"),
                aid: i + 1,
                cid: i + 1,
                n: i % 10 + 1,
                title: format!(
                    "录音室 Vol.{i} / {} · 窗外的雨声与一段很长的中文标题",
                    if i % 2 == 0 { "夜航" } else { "晨间" }
                ),
                seconds: 90 + i,
                date: 1_700_000_000 + i as i64,
            })
            .collect();
        BENCH_REPORT();
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        app.filtering = true;
        let values = measure(|| {
            let k = if app.b.filter.is_empty() {
                K::Char('夜')
            } else {
                K::Backspace
            };
            app.key(black_box(k), &api, &tx);
            term.draw(|f| app.render(f)).unwrap();
            black_box(term.backend().buffer());
        });
        result.insert(format!("filter_{n}"), values.into());
        app.key(K::Esc, &api, &tx);
        let values = measure(|| {
            app.key(black_box(K::Down), &api, &tx);
            term.draw(|f| app.render(f)).unwrap();
            black_box(term.backend().buffer());
        });
        assert_eq!(app.b.cursor, 111);
        result.insert(format!("scroll_{n}"), values.into());
        if n == 1000 {
            app.tab = Tab::Queue;
            for (i, p) in app.r.parts.iter().enumerate() {
                app.queue.push(Entry {
                    p: p.clone(),
                    c: Choice {
                        mode: crate::Mode::Both,
                        video: None,
                        audio: None,
                    },
                    state: if i == 0 {
                        State::Running
                    } else {
                        State::Waiting
                    },
                    msg: "等待".into(),
                    stop: Cancel::default(),
                });
            }
            BENCH_RUNNING();
            let mut round = 0;
            let values = measure(|| {
                round += 1;
                for i in 0..1000 {
                    let progress = format!("视频轨 {round} · {i} KiB");
                    BENCH_PROGRESS();
                }
                app.tick(&api, &tx, &rx);
                assert!(app.queue[0].msg.ends_with("999 KiB"));
                term.draw(|f| app.render(f)).unwrap();
                black_box(term.backend().buffer());
            });
            result.insert("queue_1000x1000".into(), values.into());
        }
    }
    println!("UI_BENCH_JSON={}", serde_json::Value::Object(result));
}
