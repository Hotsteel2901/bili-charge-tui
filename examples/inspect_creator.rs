//! Explicit bounded, read-only probe. No playurl, access changes, or media downloads.
use anyhow::{ensure, Context, Result};
use bili_charge_tui::{
    api::Api,
    auth,
    discovery::{discover_limited, identify, parse, Limits},
    Cancel,
};
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let target = args
        .next()
        .context("用法：inspect_creator <视频或空间链接> [--full]")?;
    let lim = match args.next().as_deref() {
        None => Limits {
            archive_pages: 1,
            feed_pages: 1,
            detail_checks_per_source: 3,
        },
        Some("--full") => Limits::default(),
        _ => anyhow::bail!("未知模式"),
    };
    ensure!(args.next().is_none(), "未知参数");
    let api = Api::new(auth::load()?, None)?.nav()?;
    let source = identify(&api, parse(&target, &api)?)?;
    println!("UID {} · 正在核验只读索引", source.owner.uid);
    let r = discover_limited(&api, source, &Cancel::default(), lim, |_| {})?;
    println!("{}", r.summary());
    let mut rows = std::collections::BTreeMap::new();
    for p in &r.parts {
        rows.entry(p.bv.clone())
            .and_modify(|n| *n += 1)
            .or_insert(1);
    }
    for (b, n) in rows {
        println!("{b} · {n}个 P · {}", r.source_text(&b))
    }
    for m in r.warnings {
        println!("未核实：{m}")
    }
    Ok(())
}
