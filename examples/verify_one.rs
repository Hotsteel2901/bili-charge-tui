//! Explicit single-part acceptance tool; never enumerates or prints signed media URLs.
use anyhow::{ensure, Context, Result};
use bili_charge_tui::{
    api::Api,
    auth,
    discovery::{parse, view},
    media::download,
    Cancel, Choice, Mode,
};
use std::{env, path::PathBuf};
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let video = args
        .next()
        .context("用法：verify_one <BV或视频链接> <分P序号> <输出目录>")?;
    let n = args.next().context("缺少分P序号")?.parse::<u64>()?;
    let out = PathBuf::from(args.next().context("缺少输出目录")?);
    ensure!(args.next().is_none(), "参数过多");
    let cookie = auth::load()?.context("请先用本工具扫码登录")?;
    let api = Api::new(Some(cookie), None)?.nav()?;
    ensure!(api.logged, "官方 nav 未确认登录");
    println!("官方 nav 已确认登录");
    let v = view(&api, &parse(&video, &api)?).context("单稿详情")?;
    let p = v.parts.iter().find(|p| p.n == n).context("没有这个分P")?;
    println!(
        "{} P{}；作者UID {}；详情时长 {} 秒",
        p.bv, p.n, v.owner.uid, p.seconds
    );
    let t = api.tracks(p).context("完整播放权和轨道")?;
    let mut c = Choice::first(&t)?;
    c.mode = Mode::Audio;
    let a = c.audio.as_ref().context("该分 P 没有可验证的音轨")?;
    println!("正片音轨：{} {}，只取这一个分P的音频", a.id, a.codec);
    let mut stage = String::new();
    let files = download(&api, p, &c, &out, &Cancel::default(), |msg| {
        let kind = msg.split_whitespace().next().unwrap_or("").to_string();
        if stage != kind {
            println!("{kind}");
            stage = kind;
        }
    })?;
    ensure!(files.len() == 1, "产物数异常");
    println!(
        "单稿校验通过，音频文件字节数 {}",
        files[0].metadata()?.len()
    );
    Ok(())
}
