use anyhow::{bail, ensure, Context, Result};
use bili_charge_tui::{api::Api, auth, discovery, ui};
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};
fn line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut s = String::new();
    io::stdin().read_line(&mut s)?;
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
    let argv: Vec<_> = env::args().skip(1).collect();
    if argv.iter().any(|x| x == "login" || x == "logout") {
        ensure!(argv.len() == 1, "登录与退出登录须作为单独命令执行")
    }
    let mut args = argv.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("bili-charge-tui [链接] [--output 目录]\nbili-charge-tui login | logout\n--fixture http://127.0.0.1:端口 仅用于本地模拟；完全隔离真实凭据。");
                return Ok(());
            }
            "login" => return auth::login(),
            "logout" => {
                auth::forget()?;
                println!("已清除本工具的本机会话。");
                return Ok(());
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
    let cookie = if fixture.is_some() {
        None
    } else {
        auth::load()?
    };
    let api = Api::new(cookie, fixture)?.nav()?;
    if !api.logged {
        println!("未登录：可以发现投稿，下载前请运行 bili-charge-tui login 并重新打开。")
    }
    let input = match url {
        Some(s) => s,
        None => line("输入 UP 主空间或视频链接：")?,
    };
    let src = discovery::identify(&api, discovery::parse(&input, &api)?)?;
    println!(
        "投稿者：{} (UID {})\n输出根目录：{}",
        src.owner.name,
        src.owner.uid,
        out.display()
    );
    let yes = line("按 Enter 确认发现；输入 n 取消：")?;
    ensure!(yes.is_empty() || yes.eq_ignore_ascii_case("y"), "已取消");
    ui::run(api, src, out)
}
