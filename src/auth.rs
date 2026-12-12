//! Never import other downloaders' sessions. The private session is opt-in and Unix only.
use crate::api::{data, http, json, PASSPORT, REF};
use anyhow::{anyhow, bail, ensure, Context, Result};
use qrcode::{Color, QrCode};
use reqwest::header::{REFERER, SET_COOKIE};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use url::Url;
fn path() -> Result<PathBuf> {
    let home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|s| PathBuf::from(s).join(".config")))
        .context("找不到用户配置目录")?;
    Ok(home.join("bili-charge-tui/session"))
}
#[cfg(unix)]
fn private_dir() -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let p = path()?;
    let d = p.parent().unwrap();
    fs::create_dir_all(d.parent().unwrap())?;
    if !d.exists() {
        let _ = fs::DirBuilder::new().mode(0o700).create(d);
    }
    let m = fs::symlink_metadata(d)?;
    ensure!(
        m.is_dir()
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.permissions().mode() & 0o077 == 0,
        "配置目录必须是私有实体目录（0700）"
    );
    Ok(p)
}
const KEYS: [&str; 4] = ["DedeUserID", "DedeUserID__ckMd5", "SESSDATA", "bili_jct"];
fn parse_cookie(raw: &str) -> Result<String> {
    let mut vals = BTreeMap::new();
    for p in raw.trim().split(';') {
        if let Some((k, v)) = p.trim().split_once('=') {
            if KEYS.contains(&k)
                && !v.is_empty()
                && v.bytes()
                    .all(|c| c.is_ascii_graphic() && !matches!(c, b';' | b',' | b'"' | b'\\'))
            {
                vals.insert(k, v);
            }
        }
    }
    ensure!(vals.contains_key("SESSDATA"), "登录响应中缺少有效的会话");
    Ok(vals
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; "))
}
#[cfg(unix)]
pub fn load() -> Result<Option<String>> {
    use rustix::fs::{open, Mode, OFlags};
    use std::{
        io::Read,
        os::unix::fs::{MetadataExt, PermissionsExt},
    };
    let p = path()?;
    if !p.try_exists()? {
        return Ok(None);
    }
    let p = private_dir()?;
    let file = fs::File::from(
        open(
            &p,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(|_| anyhow!("无法安全读取本工具的会话"))?,
    );
    let m = file.metadata()?;
    ensure!(
        m.is_file()
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.nlink() == 1
            && m.permissions().mode() & 0o077 == 0
            && m.len() < 8192,
        "会话文件权限或类型不安全"
    );
    let mut value = String::new();
    file.take(8192).read_to_string(&mut value)?;
    ensure!(value.len() < 8192, "会话文件过大");
    Ok(Some(parse_cookie(&value)?))
}
#[cfg(not(unix))]
pub fn load() -> Result<Option<String>> {
    Ok(None)
}
#[cfg(unix)]
pub fn save(s: &str) -> Result<()> {
    let p = private_dir()?;
    let mut f = tempfile::NamedTempFile::new_in(p.parent().unwrap())?;
    f.write_all(parse_cookie(s)?.as_bytes())?;
    f.as_file().sync_all()?;
    f.persist(p)?;
    Ok(())
}
#[cfg(not(unix))]
pub fn save(_: &str) -> Result<()> {
    bail!("此版本尚不持久化 Windows 登录信息；请在 Linux/Termux 运行")
}
pub fn forget() -> Result<()> {
    let p = path()?;
    if p.exists() {
        #[cfg(unix)]
        private_dir()?;
        fs::remove_file(p)?;
    }
    Ok(())
}
fn draw(s: &str) -> Result<()> {
    let code = QrCode::new(s.as_bytes()).context("无法生成二维码")?;
    let size = code.width() as i32;
    let dark = |x: i32, y: i32| {
        x >= 0 && y >= 0 && x < size && y < size && code[(x as usize, y as usize)] == Color::Dark
    };
    for y in (-4..size + 4).step_by(2) {
        print!("\x1b[30;47m");
        for x in -4..size + 4 {
            print!(
                "{}",
                match (dark(x, y), dark(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    _ => ' ',
                }
            )
        }
        println!("\x1b[0m")
    }
    Ok(())
}
fn validate_scan_url(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && match url.host_str() {
                Some("account.bilibili.com") => url.path() == "/h5/account-h5/auth/scan-web",
                Some("passport.bilibili.com" | "www.bilibili.com") => true,
                _ => false,
            },
        "拒绝非官方登录地址"
    );
    Ok(())
}
pub fn login() -> Result<()> {
    use std::io::IsTerminal;
    ensure!(
        std::io::stdout().is_terminal(),
        "仅在本机交互终端显示登录二维码"
    );
    let c = http()?;
    let r = c
        .get(format!("{PASSPORT}/x/passport-login/web/qrcode/generate"))
        .query(&[("source", "main-fe-header")])
        .header(REFERER, REF)
        .send()
        .map_err(|_| anyhow!("无法获取登录二维码"))?;
    let v = json(r)?;
    let d = data(&v)?;
    let text = d["url"].as_str().context("缺少二维码")?;
    let url = Url::parse(text)?;
    validate_scan_url(&url)?;
    let key = d["qrcode_key"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            url.query_pairs()
                .find(|(k, _)| k == "qrcode_key")
                .map(|(_, v)| v.into_owned())
        })
        .context("缺少扫码标识")?;
    println!("用哔哩哔哩 App 扫码并确认（Ctrl+C 取消）。请勿分享屏幕或二维码。");
    draw(text)?;
    let start = Instant::now();
    let mut waiting = false;
    while start.elapsed() < Duration::from_secs(180) {
        thread::sleep(Duration::from_secs(2));
        let r = c
            .get(format!("{PASSPORT}/x/passport-login/web/qrcode/poll"))
            .query(&[("qrcode_key", key.as_str()), ("source", "main-fe-header")])
            .header(REFERER, REF)
            .send()
            .map_err(|_| anyhow!("登录轮询失败"))?;
        let mut pairs: Vec<String> = r
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|h| h.to_str().ok()?.split(';').next().map(String::from))
            .collect();
        let v = json(r)?;
        let d = data(&v)?;
        match d["code"].as_i64() {
            Some(86101) => {}
            Some(86090) => {
                if !waiting {
                    println!("已扫码，请在 App 确认。");
                    waiting = true
                }
            }
            Some(86038) => bail!("二维码过期，请再次登录"),
            Some(0) => {
                if let Some(u) = d["url"].as_str().and_then(|s| Url::parse(s).ok()) {
                    // Preserve percent escapes exactly; never fetch or log this callback.
                    if let Some(q) = u.query() {
                        pairs.extend(
                            q.split('&')
                                .filter(|s| {
                                    s.split_once('=').is_some_and(|(k, _)| KEYS.contains(&k))
                                })
                                .map(str::to_owned),
                        );
                    }
                }
                let s = parse_cookie(&pairs.join(";"))?;
                ensure!(
                    crate::api::Api::new(Some(s.clone()), None)?.nav()?.logged,
                    "平台未确认登录，不保存"
                );
                save(&s)?;
                println!("登录已确认，会话仅保存在本机。");
                return Ok(());
            }
            _ => bail!("平台返回了未知的扫码状态"),
        }
    }
    bail!("扫码超时")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_whitelist_preserves_escaped_session() {
        let c = parse_cookie("SESSDATA=stub%2Cvalue%3D; unrelated=drop; bili_jct=stub").unwrap();
        assert!(c.contains("SESSDATA=stub%2Cvalue%3D") && !c.contains("unrelated"));
        assert!(parse_cookie("SESSDATA=bad\r\nX-Foo:test").is_err());
        assert!(parse_cookie("unrelated=data").is_err())
    }
}
#[cfg(test)]
mod scan_url_tests {
    use super::*;
    #[test]
    fn validates_current_official_scan_path_not_lookalikes() {
        for (url, wanted) in [
            (
                "https://account.bilibili.com/h5/account-h5/auth/scan-web?qrcode_key=example",
                true,
            ),
            ("https://account.bilibili.com/redirect", false),
            (
                "https://account.bilibili.com.evil.example/h5/account-h5/auth/scan-web",
                false,
            ),
            (
                "http://account.bilibili.com/h5/account-h5/auth/scan-web",
                false,
            ),
            (
                "https://evil@account.bilibili.com/h5/account-h5/auth/scan-web",
                false,
            ),
            (
                "https://account.bilibili.com:123/h5/account-h5/auth/scan-web",
                false,
            ),
        ] {
            assert_eq!(validate_scan_url(&Url::parse(url).unwrap()).is_ok(), wanted);
        }
    }
}
