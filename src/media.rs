mod commit;
use crate::{
    api::{matches_duration, Api, REF, UA},
    Cancel, Choice, Mode, Part,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use commit::{output_error, Destination, Staged};
use reqwest::{header::REFERER, redirect::Policy};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
pub fn filename(p: &Part) -> String {
    let mut s = String::new();
    for c in p.title.chars() {
        if s.len() + c.len_utf8() > 125 {
            break;
        }
        if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '·' | '（' | '）') {
            s.push(c)
        } else {
            s.push('_')
        }
    }
    format!("{}-P{:02}-{}", p.bv, p.n, s.trim())
}
struct Expired;
impl std::fmt::Debug for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "媒体地址失效")
    }
}
impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "媒体地址失效或被 CDN 拒绝")
    }
}
impl std::error::Error for Expired {}
struct Transfer<'a> {
    api: &'a Api,
    client: reqwest::Client,
    stop: &'a Cancel,
}
fn content_range(s: &str) -> Result<(u64, u64, u64)> {
    let (span, total) = s
        .strip_prefix("bytes ")
        .and_then(|v| v.split_once('/'))
        .context("CDN 返回无效 Content-Range")?;
    let (a, b) = span.split_once('-').context("无法解析媒体范围")?;
    let (a, b, t) = (a.parse::<u64>()?, b.parse::<u64>()?, total.parse::<u64>()?);
    ensure!(a <= b && b < t, "CDN 媒体范围越界");
    Ok((a, b, t))
}
impl Transfer<'_> {
    async fn fetch(&self, s: &str, path: &Path, progress: &mut impl FnMut(String)) -> Result<()> {
        let mut u = self.api.validate_media(s)?;
        let mut redirects = 0;
        let mut f = File::create(path)?;
        let mut received = 0u64;
        let mut known_total = None;
        let mut last = None;
        let start = Instant::now();
        for _ in 0..4096 {
            self.api.check_http(0)?;
            let mut r = self
                .stop
                .guard(
                    self.client
                        .get(u.clone())
                        .header(REFERER, REF)
                        .header(reqwest::header::RANGE, format!("bytes={received}-"))
                        .send(),
                )
                .await?
                .map_err(|_| anyhow!("CDN 连接失败或超时"))?;
            let status = r.status();
            self.api.check_http(status.as_u16())?;
            if [401, 403, 410].contains(&status.as_u16()) {
                return Err(Expired.into());
            }
            if status.is_redirection() {
                redirects += 1;
                ensure!(redirects <= 4, "媒体跳转次数过多");
                let loc = r
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .context("无效媒体跳转")?;
                u = self.api.validate_media(u.join(loc)?.as_str())?;
                continue;
            }
            let len = r.content_length();
            let (range_end, total) = match status.as_u16() {
                206 => {
                    let (a, b, t) = content_range(
                        r.headers()
                            .get(reqwest::header::CONTENT_RANGE)
                            .and_then(|x| x.to_str().ok())
                            .context("206 缺少 Content-Range")?,
                    )?;
                    ensure!(
                        a == received
                            && known_total.is_none_or(|old| old == t)
                            && len.is_none_or(|n| n == b - a + 1),
                        "媒体分段不连续或总长改变"
                    );
                    (Some(b + 1), Some(t))
                }
                200 if received == 0 => (len, len),
                _ => bail!("媒体 HTTP {}，未取得可核验的连续数据", status.as_u16()),
            };
            if received == 0 {
                if let Some(n) = total {
                    commit::space(&f, n)?;
                }
            }
            known_total = total;
            while let Some(buf) = self
                .stop
                .guard(r.chunk())
                .await?
                .map_err(|_| anyhow!("媒体传输中断"))?
            {
                received = received.checked_add(buf.len() as u64).context("媒体过大")?;
                ensure!(
                    range_end.is_none_or(|e| received <= e),
                    "媒体响应超出声明范围"
                );
                self.api.check_http(0)?;
                f.write_all(&buf).map_err(output_error)?;
                if last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(180)) {
                    let speed = received as f64 / start.elapsed().as_secs_f64().max(0.001) / 1024.;
                    progress(format!(
                        "{} {:.0} KiB/s · {} KiB",
                        total
                            .filter(|t| *t > 0)
                            .map_or("传输中".into(), |t| format!(
                                "{}%",
                                received.saturating_mul(100) / t
                            )),
                        speed,
                        received / 1024
                    ));
                    last = Some(Instant::now())
                }
            }
            ensure!(
                received > 0 && range_end.is_none_or(|e| received == e),
                "媒体分段传输中断"
            );
            if total.is_none_or(|t| t == received) {
                f.sync_all().map_err(output_error)?;
                return Ok(());
            }
        }
        bail!("DASH 分段超过安全上限")
    }
}
fn run<I, S>(exe: &str, args: I, stdout: Stdio, stop: &Cancel) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    stop.check()?;
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("不能启动 {exe}，请安装 FFmpeg"))?;
    loop {
        if let Err(e) = stop.check() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        match child.try_wait() {
            Ok(Some(s)) => {
                ensure!(
                    s.success(),
                    "{exe} 处理失败（退出码 {:?}），请检查媒体、编码支持及磁盘空间",
                    s.code()
                );
                return Ok(());
            }
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.into());
            }
        }
        thread::sleep(Duration::from_millis(35))
    }
}
const FORMATS: &str = "mov,matroska,webm,mp3,flac,aac";
fn probe(path: &Path, expected: u64, kind: &str, codec: Option<&str>, stop: &Cancel) -> Result<()> {
    let f = tempfile::tempfile()?;
    let args = [
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        FORMATS,
        "-show_entries",
        "stream=codec_type,codec_name,duration:format=duration",
        "-of",
        "json",
    ]
    .map(OsStr::new);
    run(
        "ffprobe",
        args.into_iter().chain([path.as_os_str()]),
        Stdio::from(f.try_clone()?),
        stop,
    )?;
    use std::io::Seek;
    let mut file = f;
    file.rewind()?;
    let d: Value = serde_json::from_reader(file).context("媒体校验失败")?;
    let ss = d["streams"].as_array().context("媒体没有轨道")?;
    let has = |k: &str| ss.iter().any(|s| s["codec_type"] == k);
    ensure!(
        match kind {
            "audio" => ss.len() == 1 && has("audio"),
            "video" => ss.len() == 1 && has("video"),
            "video_only" => ss.len() == 1 && has("video") && !has("audio"),
            "mux" => ss.len() == 2 && has("audio") && has("video"),
            "mp3" => ss.len() == 1 && ss[0]["codec_name"] == "mp3" && has("audio"),
            _ => false,
        },
        "落盘前校验失败：轨道不匹配"
    );
    if let Some(c) = codec {
        let c = c.to_ascii_lowercase();
        let expected = match c.split('.').next().unwrap_or("") {
            "avc1" | "avc3" | "h264" => "h264",
            "hev1" | "hvc1" | "dvhe" | "dvh1" | "hevc" => "hevc",
            "av01" | "av1" => "av1",
            "vp09" | "vp9" => "vp9",
            "mp4a" | "aac" => "aac",
            "ec-3" | "eac3" => "eac3",
            "ac-3" | "ac3" => "ac3",
            "flac" => "flac",
            "opus" => "opus",
            _ => bail!("无法核验所选编码 {c}，未落盘"),
        };
        ensure!(
            ss.iter().any(|s| s["codec_type"]
                == (if kind == "video_only" { "video" } else { kind })
                && s["codec_name"] == expected),
            "媒体实际编码与所选轨道不符"
        );
    }
    for stream in ss {
        if let Some(s) = stream["duration"].as_str().filter(|s| *s != "N/A") {
            ensure!(
                s.parse()
                    .is_ok_and(|duration| matches_duration(duration, expected)),
                "落盘前校验失败：单轨时长不符"
            );
        }
    }
    let s = d["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.);
    ensure!(matches_duration(s, expected), "落盘前校验失败：时长不符");
    Ok(())
}
pub fn download(
    api: &Api,
    p: &Part,
    choice: &Choice,
    root: &Path,
    stop: &Cancel,
    mut update: impl FnMut(String),
) -> Result<Vec<PathBuf>> {
    ensure!(crate::api::bv(&p.bv), "非法稿件编号");
    stop.check()?;
    ensure!(!root.as_os_str().is_empty(), "输出目录不可为空");
    fs::create_dir_all(root).map_err(output_error)?;
    ensure!(
        fs::symlink_metadata(root)?.is_dir(),
        "拒绝使用符号链接或非目录输出位置"
    );
    let mut staging = tempfile::Builder::new();
    staging.prefix(".bili-part-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staging.permissions(fs::Permissions::from_mode(0o700));
    }
    // Absolute paths keep output directory names beginning with "-" or ":"
    // from being interpreted as FFmpeg options or protocols.
    let tmp = staging
        .tempdir_in(fs::canonicalize(root)?)
        .map_err(output_error)?;
    let a = tmp.path().join("audio.bin");
    let v = tmp.path().join("video.bin");
    let api = api.with_cancel(stop).nav()?;
    stop.check()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut builder = reqwest::Client::builder()
        .user_agent(UA)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(35));
    if api.is_fixture() {
        builder = builder.no_proxy();
    }
    let transfer = Transfer {
        api: &api,
        client: builder
            .build()
            .map_err(|_| anyhow!("无法初始化媒体请求，请检查网络配置"))?,
        stop,
    };
    for attempt in 0..=1 {
        stop.check()?;
        update("正在重新核验权限与所选品质".into());
        let t = api.tracks(p)?;
        let (video, audio) = choice.select(&t)?;
        let res: Result<()> = rt.block_on(async {
            if let Some(t) = audio {
                transfer
                    .fetch(&t.url, &a, &mut |m| update(format!("音轨 {m}")))
                    .await?;
            }
            if let Some(t) = video {
                transfer
                    .fetch(&t.url, &v, &mut |m| update(format!("视频轨 {m}")))
                    .await?
            }
            Ok(())
        });
        match res {
            Err(e) if e.is::<Expired>() && attempt == 0 => {
                update("地址失效，重新获取一次".into());
                continue;
            }
            x => {
                x?;
                break;
            }
        }
    }
    update("正在校验媒体".into());
    if choice.mode != Mode::Video {
        probe(
            &a,
            p.seconds,
            "audio",
            choice.audio.as_ref().map(|q| q.codec.as_str()),
            stop,
        )?;
    }
    if choice.mode != Mode::Audio {
        probe(
            &v,
            p.seconds,
            "video",
            choice.video.as_ref().map(|q| q.codec.as_str()),
            stop,
        )?
    }
    let av = tmp.path().join("film.mkv");
    let mp = tmp.path().join("sound.mp3");
    let mut staged: Vec<Staged<'_>> = vec![];
    let args = [
        "-nostdin",
        "-loglevel",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        FORMATS,
        "-i",
    ]
    .map(OsStr::new);
    if choice.mode != Mode::Video {
        update("FFmpeg 转 MP3".into());
        run(
            "ffmpeg",
            args.into_iter()
                .chain([a.as_os_str()])
                .chain(["-map", "0:a:0", "-vn", "-c:a", "libmp3lame", "-q:a", "2"].map(OsStr::new))
                .chain(["-map_metadata", "-1", "-map_chapters", "-1"].map(OsStr::new))
                .chain([mp.as_os_str()]),
            Stdio::null(),
            stop,
        )?;
        probe(&mp, p.seconds, "mp3", None, stop)?;
        staged.push((&mp, Destination::open(root, "Audio")?, "mp3"))
    }
    if choice.mode == Mode::Video {
        update("FFmpeg 仅封装视频（无音轨）".into());
        run(
            "ffmpeg",
            args.into_iter()
                .chain([v.as_os_str()])
                .chain(["-map", "0:v:0", "-an", "-sn", "-dn", "-c:v", "copy"].map(OsStr::new))
                .chain(["-map_metadata", "-1", "-map_chapters", "-1"].map(OsStr::new))
                .chain([av.as_os_str()]),
            Stdio::null(),
            stop,
        )?;
        probe(
            &av,
            p.seconds,
            "video_only",
            choice.video.as_ref().map(|q| q.codec.as_str()),
            stop,
        )?;
        staged.push((&av, Destination::open(root, "Video")?, "mkv"));
    } else if choice.mode == Mode::Both {
        update("FFmpeg 无损合并音视频".into());
        run(
            "ffmpeg",
            args.into_iter()
                .chain([v.as_os_str()])
                .chain(
                    [
                        "-protocol_whitelist",
                        "file",
                        "-format_whitelist",
                        FORMATS,
                        "-i",
                    ]
                    .map(OsStr::new),
                )
                .chain([a.as_os_str()])
                .chain(["-map", "0:v:0", "-map", "1:a:0", "-c", "copy"].map(OsStr::new))
                .chain(["-map_metadata", "-1", "-map_chapters", "-1"].map(OsStr::new))
                .chain([av.as_os_str()]),
            Stdio::null(),
            stop,
        )?;
        probe(&av, p.seconds, "mux", None, stop)?;
        staged.push((&av, Destination::open(root, "Video")?, "mkv"))
    }
    let name = if choice.mode == Mode::Video {
        format!("{}-无音轨", filename(p))
    } else {
        filename(p)
    };
    update("正在安全写入成品".into());
    commit::publish(&staged, &name, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelling_an_active_ffmpeg_process_reaps_it_promptly() {
        let stop = Cancel::default();
        let token = stop.clone();
        let cancel = thread::spawn(move || {
            thread::sleep(Duration::from_millis(180));
            token.stop();
        });
        let start = Instant::now();
        let result = run(
            "ffmpeg",
            [
                "-nostdin",
                "-v",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=20",
                "-f",
                "null",
                "-",
            ],
            Stdio::null(),
            &stop,
        );
        cancel.join().unwrap();
        assert!(result.unwrap_err().to_string().contains("取消"));
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
