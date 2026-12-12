//! Trust boundary: only signed metadata calls receive the session header. Media and short
//! links use separate no-redirect clients. No URL containing a signature is logged.
use crate::{clean, Cancel, Part, Quality, Track, Tracks};
use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::{
    blocking::Client,
    header::{COOKIE, REFERER},
    redirect::Policy,
};
use serde_json::Value as V;
use std::{
    collections::BTreeMap,
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;
pub const UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36";
pub const API: &str = "https://api.bilibili.com";
pub const PASSPORT: &str = "https://passport.bilibili.com";
pub const REF: &str = "https://www.bilibili.com/";
/// Roster hints come from the player's signed metadata, not its index or a share caption.
/// They never replace the independent checks at quality selection and transfer time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessHint {
    NeedsLogin,
    Denied,
    Preview,
    GrantedPendingTracks,
    Unconfirmed,
}
impl AccessHint {
    pub fn text(self) -> &'static str {
        match self {
            Self::NeedsLogin => "需登录",
            Self::Denied => "无完整播放权",
            Self::Preview => "仅能试看",
            Self::GrantedPendingTracks => "已获播放权·待验轨",
            Self::Unconfirmed => "权限未确认",
        }
    }
    fn from_player(d: &V, logged: bool) -> Self {
        if !logged {
            return Self::NeedsLogin;
        }
        for p in [d.get("is_ugc_pay_preview"), d.get("is_preview")]
            .into_iter()
            .flatten()
        {
            match flag(p) {
                Some(true) => return Self::Preview,
                None => return Self::Unconfirmed,
                Some(false) => {}
            }
        }
        match flag(&d["is_upower_play"]) {
            Some(true) => Self::GrantedPendingTracks,
            Some(false) => Self::Denied,
            None => Self::Unconfirmed,
        }
    }
}
#[derive(Clone)]
pub struct Api {
    client: reqwest::Client,
    runtime: Arc<tokio::runtime::Runtime>,
    cancel: Cancel,
    blocked: Arc<AtomicBool>,
    fixture: Option<Url>,
    cookie: Option<reqwest::header::HeaderValue>,
    key: String,
    pub logged: bool,
}
pub fn http() -> Result<Client> {
    Client::builder()
        .user_agent(UA)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| anyhow!("无法初始化登录请求，请检查系统证书与网络设置"))
}
#[derive(Debug)]
pub struct Risk(String);
impl std::fmt::Display for Risk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for Risk {}
pub fn check_risk(d: &V) -> Result<()> {
    if flag(&d["is_risk"]) == Some(true)
        || num(&d["gaia_res_type"]).unwrap_or(0) != 0
        || d["v_voucher"].as_str().is_some_and(|v| !v.is_empty())
    {
        return Err(Risk("平台要求验证；保留现有结果，停止所有来源".into()).into());
    }
    Ok(())
}
pub fn json(r: reqwest::blocking::Response) -> Result<V> {
    let s = r.status();
    if matches!(s.as_u16(), 412 | 429) {
        return Err(Risk(format!("站点 HTTP {}，停止请求", s.as_u16())).into());
    }
    ensure!(s.is_success(), "站点 HTTP {}", s.as_u16());
    let mut bytes = vec![];
    r.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!("响应读取失败"))?;
    ensure!(bytes.len() <= 4 * 1024 * 1024, "响应过大");
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("站点未返回有效 JSON"))
}
pub fn data(v: &V) -> Result<&V> {
    match v["code"].as_i64() {
        Some(0) => v
            .get("data")
            .filter(|x| x.is_object())
            .context("响应缺少 data"),
        Some(-10403) | Some(-403) => bail!("服务端拒绝访问（权限或限制）"),
        Some(x @ (-352 | -412 | -509)) => Err(Risk(format!("站点 API 代码 {x}，停止请求")).into()),
        Some(x) => bail!("站点 API 代码 {x}"),
        None => bail!("响应缺少状态码"),
    }
}
pub fn num(v: &V) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
pub fn flag(v: &V) -> Option<bool> {
    match v {
        V::Bool(b) => Some(*b),
        v => match num(v) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
    }
}
pub fn bv(s: &str) -> bool {
    s.len() == 12 && s.starts_with("BV") && s.bytes().all(|b| b.is_ascii_alphanumeric())
}
pub fn params(v: &[(&str, String)]) -> BTreeMap<String, String> {
    v.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
fn mix(d: &V) -> Result<String> {
    let mut raw = String::new();
    for k in ["img_url", "sub_url"] {
        let u = Url::parse(d["wbi_img"][k].as_str().context("缺少 WBI 索引")?)?;
        let s = u
            .path()
            .rsplit('/')
            .next()
            .and_then(|s| s.split('.').next())
            .context("WBI 索引无效")?;
        ensure!(
            s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()),
            "WBI 格式已变化"
        );
        raw.push_str(s)
    }
    Ok([
        46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19,
        29, 28, 14, 39, 12, 38, 41, 13,
    ]
    .iter()
    .map(|i| raw.as_bytes()[*i] as char)
    .collect())
}
fn sign(mut p: BTreeMap<String, String>, key: &str) -> String {
    p.insert(
        "wts".into(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string(),
    );
    // Canonical encoding for new protocol constants and opaque server cursors.
    fn enc(s: &str) -> String {
        let mut out = String::new();
        for b in s.bytes() {
            if matches!(b, b'!' | b'\'' | b'(' | b')' | b'*') {
                continue;
            }
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                out.push(b as char)
            } else {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
        out
    }
    let query = p
        .into_iter()
        .map(|(k, v)| format!("{}={}", enc(&k), enc(&v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{query}&w_rid={:x}", md5::compute(format!("{query}{key}")))
}
impl Api {
    pub fn new(cookie: Option<String>, fixture: Option<Url>) -> Result<Self> {
        if let Some(u) = &fixture {
            ensure!(
                cookie.is_none()
                    && u.scheme() == "http"
                    && u.host_str() == Some("127.0.0.1")
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.path() == "/"
                    && u.query().is_none()
                    && u.fragment().is_none(),
                "模拟模式只允许无凭据的本机 HTTP 根地址"
            )
        }
        let mut builder = reqwest::Client::builder()
            .user_agent(UA)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(15));
        if fixture.is_some() {
            // Loopback tests must never inherit HTTP(S)_PROXY.
            builder = builder.no_proxy();
        }
        let cookie = cookie
            .map(|value| {
                let mut h = reqwest::header::HeaderValue::from_str(&value)
                    .map_err(|_| anyhow!("无效会话字段"))?;
                h.set_sensitive(true);
                Ok::<_, anyhow::Error>(h)
            })
            .transpose()?;
        Ok(Self {
            client: builder
                .build()
                .map_err(|_| anyhow!("无法初始化元数据请求，请检查网络配置"))?,
            runtime: Arc::new(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?,
            ),
            cancel: Cancel::default(),
            blocked: Arc::default(),
            fixture,
            cookie,
            key: String::new(),
            logged: false,
        })
    }
    pub(crate) fn with_cancel(&self, stop: &Cancel) -> Self {
        Self {
            cancel: stop.clone(),
            ..self.clone()
        }
    }
    pub(crate) fn blocked(&self) -> bool {
        self.blocked.load(Ordering::Acquire)
    }
    pub(crate) fn check_http(&self, code: u16) -> Result<()> {
        if matches!(code, 412 | 429) {
            self.blocked.store(true, Ordering::Release);
            return Err(Risk(format!("站点 HTTP {code}，已停止本次会话的后续请求")).into());
        }
        if self.blocked() {
            return Err(Risk("站点要求暂停，本次会话不再请求".into()).into());
        }
        self.cancel.check()
    }
    fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        self.check_http(0)?;
        let response = self
            .runtime
            .block_on(async { self.cancel.guard(request.send()).await })?
            .map_err(|_| anyhow!("元数据请求失败（连接或超时）"))?;
        self.check_http(response.status().as_u16())?;
        Ok(response)
    }
    pub fn nav(mut self) -> Result<Self> {
        let v = self.get("/x/web-interface/nav", None)?;
        ensure!(
            matches!(v["code"].as_i64(), Some(0 | -101)),
            "获取账号状态失败"
        );
        let d = &v["data"];
        self.key = mix(d)?;
        self.logged = v["code"] == 0
            && d["isLogin"] == true
            && (self.fixture.is_some() || self.cookie.is_some());
        Ok(self)
    }
    pub fn is_fixture(&self) -> bool {
        self.fixture.is_some()
    }
    pub fn get(&self, path: &str, q: Option<BTreeMap<String, String>>) -> Result<V> {
        ensure!(
            path.starts_with("/x/") && !path.contains(['?', '#', '\\']) && !path.contains(".."),
            "内部路径错误"
        );
        let mut u = Url::parse(API)?.join(path)?;
        if let Some(base) = &self.fixture {
            u = base.join(path)?
        }
        if let Some(p) = q {
            ensure!(!self.key.is_empty(), "缺少签名信息");
            u.set_query(Some(&sign(p, &self.key)))
        }
        let mut r = self.client.get(u).header(REFERER, REF);
        if let Some(c) = &self.cookie {
            r = r.header(COOKIE, c)
        }
        let mut response = self.send(r)?;
        ensure!(
            response.status().is_success(),
            "站点 HTTP {}",
            response.status().as_u16()
        );
        const LIMIT: usize = 4 * 1024 * 1024;
        let mut bytes = Vec::new();
        self.runtime.block_on(async {
            while let Some(chunk) = self
                .cancel
                .guard(response.chunk())
                .await?
                .map_err(|_| anyhow!("响应读取失败"))?
            {
                ensure!(chunk.len() <= LIMIT - bytes.len(), "响应过大");
                bytes.extend_from_slice(&chunk);
            }
            Ok::<_, anyhow::Error>(())
        })?;
        let v: V = serde_json::from_slice(&bytes).map_err(|_| anyhow!("站点未返回有效 JSON"))?;
        check_risk(&v)?;
        check_risk(&v["data"])?;
        Ok(v)
    }
    pub fn short_target(&self, u: &Url) -> Result<Url> {
        let mut u = u.clone();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..5 {
            u.set_fragment(None);
            crate::discovery::url_ok(&u)?;
            ensure!(
                crate::discovery::short(&u) && u.scheme() == "https",
                "拒绝非官方短链跳转"
            );
            ensure!(seen.insert(u.as_str().to_owned()), "短链跳转循环");
            let mut x = u.clone();
            if let Some(b) = &self.fixture {
                x = b.join(&format!("/short{}", u.path()))?
            }
            let r = self.send(self.client.get(x)).context("短链请求失败")?;
            ensure!(
                matches!(r.status().as_u16(), 301 | 302 | 303 | 307 | 308),
                "短链未返回受支持的 HTTP 跳转（{}）",
                r.status().as_u16()
            );
            u = u.join(
                r.headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .context("短链缺少目标")?,
            )?;
            crate::discovery::url_ok(&u)?;
            ensure!(u.scheme() == "https", "短链未使用 HTTPS");
            if !crate::discovery::short(&u) {
                return Ok(u);
            }
        }
        bail!("短链跳转次数过多")
    }
    pub fn validate_media(&self, s: &str) -> Result<Url> {
        let u = Url::parse(s).context("无效媒体地址")?;
        if let Some(f) = &self.fixture {
            ensure!(u.origin() == f.origin(), "禁止模拟服务跨站");
        } else {
            ensure!(
                u.scheme() == "https"
                    && u.port().is_none()
                    && u.host_str().is_some_and(|h| [
                        "bilivideo.com",
                        "bilivideo.cn",
                        "biliapi.net",
                        "akamaized.net",
                        "hdslb.com",
                        "bili.com"
                    ]
                    .iter()
                    .any(|x| h == *x || h.ends_with(&format!(".{x}")))),
                "媒体主机未在已知 CDN 范围内"
            );
        }
        ensure!(
            u.username().is_empty() && u.password().is_none(),
            "拒绝嵌入凭据的地址"
        );
        Ok(u)
    }
    fn player(&self, p: &Part) -> Result<V> {
        let v = self.get(
            "/x/player/wbi/v2",
            Some(params(&[
                ("aid", p.aid.to_string()),
                ("cid", p.cid.to_string()),
            ])),
        )?;
        let d = data(&v)?;
        verify_identity(d, p)?;
        Ok(d.clone())
    }
    pub fn classify(&self, p: &Part) -> Result<(bool, AccessHint)> {
        let d = self.player(p)?;
        Ok((
            flag(&d["is_upower_exclusive"]).context("服务端未明确返回充电标记")?,
            AccessHint::from_player(&d, self.logged),
        ))
    }
    pub fn tracks(&self, p: &Part) -> Result<Tracks> {
        ensure!(self.logged, "未登录或登录已失效，不能确认完整播放权限");
        let player = self.player(p)?;
        ensure!(
            flag(&player["is_upower_exclusive"]) == Some(true),
            "未确认是充电专属分 P"
        );
        match flag(&player["is_upower_play"]) {
            Some(true) => {}
            Some(false) => bail!("可见但账号无权完整播放"),
            None => bail!("平台未明确确认充电播放权限"),
        }
        reject_preview(&player)?;
        self.cancel.check()?;
        let v = self.get(
            "/x/player/wbi/playurl",
            Some(params(&[
                ("avid", p.aid.to_string()),
                ("cid", p.cid.to_string()),
                ("qn", "127".into()),
                ("fnval", "4048".into()),
                ("fnver", "0".into()),
                ("fourk", "1".into()),
                ("from_client", "BROWSER".into()),
                ("otype", "json".into()),
            ])),
        )?;
        let d = data(&v)?;
        verify_identity(d, p)?;
        reject_preview(d)?;
        let dash = &d["dash"];
        reject_preview(dash)?;
        let mut durations = Vec::new();
        if let Some(n) = d.get("timelength") {
            durations.push(n.as_f64().context("播放时长无效")? / 1000.)
        }
        if let Some(n) = dash.get("duration") {
            durations.push(n.as_f64().context("DASH 时长无效")?)
        }
        ensure!(
            !durations.is_empty() && durations.iter().all(|s| matches_duration(*s, p.seconds)),
            "仅有试看或完整时长无法核实，拒绝下载"
        );
        let mut t = Tracks::default();
        for (nodes, audio) in [
            (&dash["video"], false),
            (&dash["audio"], true),
            (&dash["dolby"]["audio"], true),
            (&dash["flac"]["audio"], true),
        ] {
            let items: Vec<&V> = match nodes {
                V::Array(a) => a.iter().collect(),
                V::Object(_) => vec![nodes],
                _ => vec![],
            };
            for n in items {
                let Some(id) = num(&n["id"]) else { continue };
                let Some(codec) = n["codecs"].as_str().filter(|c| {
                    !c.is_empty()
                        && c.len() <= 96
                        && c.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
                }) else {
                    continue;
                };
                let Some(s) = n["baseUrl"].as_str().or_else(|| n["base_url"].as_str()) else {
                    continue;
                };
                let rate = num(&n["bandwidth"]).unwrap_or(0);
                let desc = if audio {
                    format!("{} kb/s", rate / 1000)
                } else {
                    format!(
                        "{}×{} {}fps",
                        num(&n["width"]).unwrap_or(0),
                        num(&n["height"]).unwrap_or(0),
                        n["frameRate"]
                            .as_str()
                            .or(n["frame_rate"].as_str())
                            .unwrap_or("?")
                    )
                };
                let list = if audio { &mut t.audio } else { &mut t.video };
                list.push(Track {
                    q: Quality {
                        id,
                        codec: clean(codec),
                    },
                    url: s.into(),
                    rate,
                    desc: clean(&desc),
                });
            }
        }
        for list in [&mut t.audio, &mut t.video] {
            list.sort_by_key(|x| std::cmp::Reverse((x.q.id, x.rate)));
            let mut seen = std::collections::HashSet::new();
            list.retain(|x| seen.insert((x.q.id, x.q.codec.clone())))
        }
        ensure!(
            !t.audio.is_empty() || !t.video.is_empty(),
            "没有可用 DASH 音视频轨道"
        );
        Ok(t)
    }
}
fn verify_identity(d: &V, p: &Part) -> Result<()> {
    ensure!(
        d.get("cid").is_none_or(|v| num(v) == Some(p.cid))
            && d.get("aid").is_none_or(|v| num(v) == Some(p.aid))
            && d.get("bvid")
                .is_none_or(|v| v.as_str() == Some(p.bv.as_str())),
        "播放器返回的稿件或分 P 编号不匹配"
    );
    Ok(())
}
fn reject_preview(d: &V) -> Result<()> {
    for key in ["is_preview", "is_ugc_pay_preview"] {
        if let Some(p) = d.get(key) {
            ensure!(flag(p) == Some(false), "仅有试看或权限标记异常，拒绝下载")
        }
    }
    Ok(())
}
pub fn matches_duration(s: f64, expected: u64) -> bool {
    let tolerance = (expected as f64 * 0.1 + 0.06).min(1.05);
    expected > 0 && s > 0. && s.is_finite() && (s - expected as f64).abs() <= tolerance
}
