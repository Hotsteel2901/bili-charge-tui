use anyhow::{bail, ensure, Context, Result};
use bili_charge_tui::{api::Api, auth, discovery, ui};
use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
};
fn line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut s = String::new();
    ensure!(io::stdin().read_line(&mut s)? > 0, "输入结束，未确认");
    Ok(s.trim().to_string())
}
fn main() {
    if let Err(e) = start() {
        eprintln!("错误：{e:#}");
        std::process::exit(1)
    }
}
fn start() -> Result<()> {
    let mut url = None;
    let mut out = PathBuf::from(".");
    let mut fixture = None;
    let mut extra = vec![];
    let argv: Vec<_> = env::args().skip(1).collect();
    if argv.iter().any(|x| x == "login" || x == "logout") {
        ensure!(argv.len() == 1, "登录与退出登录须作为单独命令执行")
    }
    let mut args = argv.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("bili-charge-tui [空间/视频链接或 App 分享文本] [--output 目录] [--include 同一作者的视频链接]…\nbili-charge-tui login | logout\n投稿页 / 搜索，空格选择，Enter 核验，x 取消，r 重试，? 显示详情。\n品质页 m 切换：视频+音频（MKV + MP3）/ 仅下载音频（MP3）/ 仅下载视频（无音轨 MKV）。\n--fixture http://127.0.0.1:端口 仅用于本地模拟；完全隔离真实凭据。");
                return Ok(());
            }
            "login" => return auth::login(),
            "logout" => {
                auth::forget()?;
                println!("已清除本工具的本机会话。");
                return Ok(());
            }
            "--include" => {
                ensure!(extra.len() < 20, "最多可补充 20 个视频链接");
                extra.push(args.next().context("--include 缺少视频链接")?);
            }
            "--output" => out = args.next().context("--output 缺少目录")?.into(),
            "--fixture" => {
                fixture = Some(url::Url::parse(
                    &args.next().context("--fixture 缺少地址")?,
                )?)
            }
            s if !s.starts_with('-') && url.is_none() => url = Some(a),
            _ => bail!("未知参数；使用 --help"),
        }
    }
    let input = match url {
        Some(s) => s,
        None if io::stdin().is_terminal() && io::stdout().is_terminal() => {
            let Some(s) = ui::input()? else {
                println!("已取消，未扫描、未下载。");
                return Ok(());
            };
            s
        }
        None => {
            let mut s = line("输入 UP 主空间、视频链接或 App 分享文本：")?;
            if s.starts_with('【') && s.ends_with('】') && !s.contains("://") {
                s.push(' ');
                s.push_str(&line("分享文本的下一行链接：")?)
            }
            s
        }
    };
    let cookie = if fixture.is_some() {
        None
    } else {
        auth::load()?
    };
    let api = Api::new(cookie, fixture)?;
    let resolved = discovery::parse(&input, &api)?;
    if let discovery::Input::Space(uid) = resolved {
        println!("已识别空间 https://space.bilibili.com/{uid}");
    }
    println!("正在核验账号状态和投稿者身份…");
    let api = api
        .nav()
        .context("已解析输入，但读取登录状态和站点签名信息失败")?;
    if !api.logged {
        println!("未登录：可以发现投稿，下载前请运行 bili-charge-tui login 并重新打开。")
    }
    let mut src =
        discovery::identify(&api, resolved).context("读取投稿者身份失败；这与链接格式不同")?;
    println!(
        "投稿者：{} (UID {})\n输出根目录：{}",
        src.owner.name,
        src.owner.uid,
        bili_charge_tui::clean(&out.to_string_lossy())
    );
    if !extra.is_empty() {
        println!("确认后核验 {} 个补充视频的归属及充电标记。", extra.len());
    }
    src.include_videos(extra)?;
    let yes = line("按 Enter 确认发现；输入 n 取消：")?;
    if yes.eq_ignore_ascii_case("n") {
        println!("已取消，未扫描、未下载。");
        return Ok(());
    }
    ensure!(
        yes.is_empty() || yes.eq_ignore_ascii_case("y"),
        "未确认，已取消"
    );
    ui::run(api, src, out)
}
