//! Ordinary space submissions are an index, not an authoritative charging catalogue.
use crate::{
    api::{bv, data, flag, num, params, Api},
    clean, Cancel, Owner, Part,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value as V;
use std::{collections::HashSet, thread, time::Duration};
use url::Url;
pub fn short(u: &Url) -> bool {
    matches!(u.host_str(), Some("b23.tv" | "bili2233.cn"))
}
pub fn url_ok(u: &Url) -> Result<()> {
    ensure!(
        matches!(u.scheme(), "https" | "http")
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && (short(u)
                || matches!(
                    u.host_str(),
                    Some(
                        "space.bilibili.com"
                            | "www.bilibili.com"
                            | "m.bilibili.com"
                            | "bilibili.com"
                    )
                )),
        "只接受 B 站空间、视频或官方短链"
    );
    Ok(())
}
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    Space(u64),
    Bv(String),
    Av(u64),
}
/// Parse the common clipboard forms without interpreting a share caption as an author
/// or following an arbitrary URL embedded inside another URL's query string.
fn share_target(text: &str) -> Result<String> {
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.len() <= 16_384,
        "分享内容为空或过长"
    );
    if bv(text)
        || text
            .strip_prefix("av")
            .is_some_and(|v| uid(Some(v)).is_ok())
    {
        return Ok(text.into());
    }
    let mut found = Vec::new();
    for word in text
        .split(|c: char| c.is_whitespace() || "【】《》〈〉（）「」『』“”<>，。；：".contains(c))
    {
        let token = word
            .trim_matches(|c: char| "。，；！？,;!()[]".contains(c))
            .trim_end_matches('.');
        let candidate = if token.starts_with("https://") || token.starts_with("http://") {
            Some(token.to_string())
        } else if token.split_once('/').is_some_and(|(host, _)| {
            matches!(
                host,
                "b23.tv"
                    | "bili2233.cn"
                    | "m.bilibili.com"
                    | "space.bilibili.com"
                    | "www.bilibili.com"
                    | "bilibili.com"
            )
        }) {
            Some(format!("https://{token}"))
        } else {
            None
        };
        if let Some(url) = candidate {
            ensure!(!url.contains('\\'), "链接包含不支持的分隔符");
            found.push(url);
        }
    }
    ensure!(
        found.len() == 1,
        if found.is_empty() {
            "未找到 B 站空间或视频链接；请粘贴完整链接或 App 分享文本"
        } else {
            "分享文本有多个链接，请只保留一个"
        }
    );
    Ok(found.pop().unwrap_or_default())
}
fn uid(s: Option<&str>) -> Result<u64> {
    s.filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok())
        .filter(|v| *v > 0)
        .context("无效 UID")
}
pub fn parse(s: &str, api: &Api) -> Result<Input> {
    let raw = share_target(s)?;
    if bv(&raw) {
        return Ok(Input::Bv(raw));
    }
    if let Some(s) = raw.strip_prefix("av") {
        return Ok(Input::Av(uid(Some(s)).context("无效 av 号")?));
    }
    ensure!(
        raw.matches("://").count() == 1,
        "多个或嵌套链接，请只保留一个目标"
    );
    let mut u = Url::parse(&raw).context("请输入完整的 B 站空间或视频链接")?;
    url_ok(&u)?;
    if u.scheme() == "http" {
        u.set_scheme("https")
            .map_err(|_| anyhow::anyhow!("无效协议"))?
    }
    if short(&u) {
        u = api.short_target(&u)?
    }
    let mut paths = u
        .path_segments()
        .context("无效地址")?
        .filter(|s| !s.is_empty());
    let first = paths.next();
    match (u.host_str(), first) {
        (Some("space.bilibili.com"), id) => return Ok(Input::Space(uid(id)?)),
        (Some("m.bilibili.com"), Some("space")) => return Ok(Input::Space(uid(paths.next())?)),
        (_, Some("video")) => {}
        _ => bail!("不支持此 B 站路径；请使用个人空间或投稿视频链接"),
    }
    let id = paths.next().context("缺少视频编号")?;
    if bv(id) {
        return Ok(Input::Bv(id.into()));
    }
    if let Some(s) = id.strip_prefix("av") {
        return Ok(Input::Av(uid(Some(s)).context("无效 av 号")?));
    }
    bail!("无效 BV/av 号")
}
#[derive(Clone)]
pub struct Video {
    pub owner: Owner,
    pub parts: Vec<Part>,
    bv: String,
}
pub fn view(api: &Api, id: &Input) -> Result<Video> {
    let kv = match id {
        Input::Bv(s) => ("bvid", s.clone()),
        Input::Av(n) => ("aid", n.to_string()),
        _ => bail!("无视频编号"),
    };
    let v = api.get("/x/web-interface/wbi/view", Some(params(&[kv])))?;
    let d = data(&v)?;
    let b = d["bvid"]
        .as_str()
        .filter(|x| bv(x))
        .context("详情缺少 BV")?;
    let aid = num(&d["aid"]).filter(|x| *x > 0).context("缺少 aid")?;
    ensure!(
        match id {
            Input::Bv(x) => x == b,
            Input::Av(x) => *x == aid,
            _ => false,
        },
        "详情稿件编号不匹配"
    );
    let owner = Owner {
        uid: num(&d["owner"]["mid"])
            .filter(|x| *x > 0)
            .context("缺少 UID")?,
        name: clean(d["owner"]["name"].as_str().context("缺少昵称")?),
    };
    ensure!(!owner.name.trim().is_empty(), "未取得有效昵称");
    let pages = d["pages"].as_array().context("详情缺少分 P")?;
    ensure!(pages.len() <= 10_000, "分 P 数量异常");
    let base = clean(d["title"].as_str().context("缺少标题")?);
    ensure!(base.len() <= 8192, "标题过长");
    let mut parts = vec![];
    for pp in pages {
        let n = num(&pp["page"])
            .filter(|x| *x > 0)
            .context("缺少分 P 序号")?;
        let title = base.clone();
        let title = if pages.len() > 1 {
            format!(
                "{title} · P{n} {}",
                clean(pp["part"].as_str().unwrap_or(""))
            )
        } else {
            title
        };
        parts.push(Part {
            bv: b.to_string(),
            aid,
            cid: num(&pp["cid"]).filter(|x| *x > 0).context("缺少 CID")?,
            n,
            title,
            seconds: num(&pp["duration"]).unwrap_or(0),
            date: d["pubdate"].as_i64().unwrap_or(0),
        });
    }
    ensure!(!parts.is_empty(), "详情没有分 P");
    Ok(Video {
        owner,
        parts,
        bv: b.to_owned(),
    })
}
fn list(api: &Api, uid: u64, pn: u64) -> Result<V> {
    let r = api.get(
        "/x/space/wbi/arc/search",
        Some(params(&[
            ("mid", uid.to_string()),
            ("pn", pn.to_string()),
            ("ps", "30".into()),
            ("order", "pubdate".into()),
            ("tid", "0".into()),
        ])),
    )?;
    let d = data(&r)?;
    crate::api::check_risk(d)?;
    ensure!(d["list"]["vlist"].is_array(), "响应缺少投稿列表");
    Ok(d.clone())
}
#[derive(Clone)]
pub struct Source {
    pub owner: Owner,
    seed: Option<Video>,
    first: Option<V>,
    extra: Vec<String>,
}
impl Source {
    pub(crate) fn fresh(&self) -> Self {
        Self {
            first: None,
            ..self.clone()
        }
    }
    /// User-supplied candidates only; they are not a third automatic catalogue.
    pub fn include_videos(&mut self, links: Vec<String>) -> Result<()> {
        ensure!(
            links.len() <= 20 && links.iter().all(|s| !s.is_empty() && s.len() <= 16384),
            "补充链接最多 20 个，且不可为空或过长"
        );
        self.extra = links;
        Ok(())
    }
}
pub fn identify(api: &Api, input: Input) -> Result<Source> {
    if let Input::Space(uid) = input {
        let page = list(api, uid, 1);
        if let Err(e) = &page {
            if e.is::<crate::api::Risk>() {
                return Err(page.unwrap_err());
            }
        }
        let name = page
            .as_ref()
            .ok()
            .and_then(|d| d["list"]["vlist"].as_array())
            .and_then(|a| a.iter().find(|v| num(&v["mid"]) == Some(uid)))
            .and_then(|v| v["author"].as_str())
            .filter(|s| !s.trim().is_empty())
            .map(clean);
        let name = match name {
            Some(n) => n,
            None => {
                let r = api.get(
                    "/x/web-interface/card",
                    Some(params(&[("mid", uid.to_string())])),
                )?;
                let c = &data(&r)?["card"];
                ensure!(num(&c["mid"]) == Some(uid), "空间身份未核实");
                clean(
                    c["name"]
                        .as_str()
                        .context("未取得昵称，试用该 UP 的视频链接")?,
                )
            }
        };
        ensure!(!name.trim().is_empty(), "未取得有效昵称");
        return Ok(Source {
            owner: Owner { uid, name },
            seed: None,
            first: page.ok(),
            extra: vec![],
        });
    }
    let seed = view(api, &input)?;
    Ok(Source {
        owner: seed.owner.clone(),
        seed: Some(seed),
        first: None,
        extra: vec![],
    })
}
#[derive(Default, Clone)]
pub struct Report {
    pub parts: Vec<Part>,
    pub access: std::collections::HashMap<String, crate::api::AccessHint>,
    pub warnings: Vec<String>,
    pub pages: u64,
    pub ended: bool,
    pub feed_started: bool,
    pub feed_pages: u64,
    pub feed_ended: bool,
    pub feed_unknown: usize,
    pub sources: std::collections::HashMap<String, std::collections::BTreeSet<&'static str>>,
}
impl Report {
    pub fn note_source(&mut self, bv: &str, source: &'static str) {
        self.sources.entry(bv.into()).or_default().insert(source);
    }
    pub fn source_text(&self, bv: &str) -> String {
        self.sources
            .get(bv)
            .map(|s| s.iter().copied().collect::<Vec<_>>().join("、"))
            .unwrap_or_else(|| "待溯源".into())
    }
    pub fn summary(&self) -> String {
        format!(
            "结果可能不全 · {}页 / {}个充电分P · {}{}{}",
            self.pages,
            self.parts.len(),
            if self.ended {
                "普通投稿索引已翻完；不是充电总目录"
            } else {
                "普通投稿分页未完成"
            },
            if self.warnings.is_empty() {
                String::new()
            } else {
                format!(" · {}处待核实", self.warnings.len())
            },
            if self.feed_started {
                format!(
                    " · 动态{}页{}，{}张卡片待核实",
                    self.feed_pages,
                    if self.feed_ended {
                        "已到末页"
                    } else {
                        "未翻完"
                    },
                    self.feed_unknown
                )
            } else {
                " · 动态未扫描".into()
            }
        )
    }
}
pub(crate) fn expand(
    api: &Api,
    v: Video,
    hint: bool,
    rep: &mut Report,
    stop: &Cancel,
    update: &mut impl FnMut(&Report),
) -> Result<()> {
    let mut ids = HashSet::new();
    for p in v.parts {
        stop.check()?;
        if !ids.insert(p.cid) {
            continue;
        }
        match api.classify(&p) {
            Ok((true, access)) => {
                rep.access.insert(p.key(), access);
                rep.parts.push(p);
                update(rep);
            }
            Ok((false, _)) if !hint => {}
            Ok((false, _)) => rep
                .warnings
                .push(format!("{} P{} 列表标为充电，播放器未确认", p.bv, p.n)),
            Err(e) if e.is::<crate::api::Risk>() => return Err(e),
            Err(e) => {
                rep.warnings.push(format!(
                    "{} P{} {}：{}",
                    p.bv,
                    p.n,
                    if hint {
                        "充电候选，状态待核实"
                    } else {
                        "分类未知"
                    },
                    e
                ));
            }
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub struct Limits {
    pub archive_pages: u64,
    pub feed_pages: u64,
    pub detail_checks_per_source: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            archive_pages: 1000,
            feed_pages: 50,
            detail_checks_per_source: usize::MAX,
        }
    }
}
pub fn discover(
    api: &Api,
    src: Source,
    stop: &Cancel,
    update: impl FnMut(&Report),
) -> Result<Report> {
    discover_limited(api, src, stop, Limits::default(), update)
}
pub fn discover_limited(
    api: &Api,
    mut src: Source,
    stop: &Cancel,
    limits: Limits,
    mut update: impl FnMut(&Report),
) -> Result<Report> {
    ensure!(
        (1..=1000).contains(&limits.archive_pages)
            && (1..=50).contains(&limits.feed_pages)
            && limits.detail_checks_per_source > 0,
        "无效的扫描上限"
    );
    let scoped = api.with_cancel(stop);
    let api = &scoped;
    let mut rep = Report::default();
    let uid = src.owner.uid;
    let mut processed = HashSet::new();
    let mut listed = HashSet::new();
    if let Some(v) = src.seed.take() {
        rep.note_source(&v.bv, "输入视频");
        processed.insert(v.bv.clone());
        if let Err(e) = expand(api, v, false, &mut rep, stop, &mut update) {
            rep.warnings.push(e.to_string());
            return Ok(rep);
        }
        update(&rep)
    }
    for (i, raw) in src.extra.into_iter().enumerate() {
        if stop.check().is_err() {
            rep.warnings.push("已取消补充链接核验".into());
            return Ok(rep);
        }
        let result = (|| -> Result<()> {
            let id = parse(&raw, api)?;
            ensure!(!matches!(id, Input::Space(_)), "应为稿件链接，不能是空间");
            if let Input::Bv(bv) = &id {
                if processed.contains(bv) {
                    rep.note_source(bv, "手动补充");
                    return Ok(());
                }
            }
            let v = view(api, &id)?;
            ensure!(v.owner.uid == uid, "投稿者不匹配，已排除");
            rep.note_source(&v.bv, "手动补充");
            if processed.insert(v.bv.clone()) {
                expand(api, v, false, &mut rep, stop, &mut update)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            rep.warnings.push(format!("补充链接 {}：{e}", i + 1));
            if e.is::<crate::api::Risk>() {
                return Ok(rep);
            }
        }
        update(&rep);
        if !api.is_fixture() {
            thread::sleep(Duration::from_millis(160))
        }
    }
    let mut count = None;
    let mut consistent = true;
    let mut detail_checks = 0usize;
    'archive: for pn in 1..=limits.archive_pages {
        if stop.check().is_err() {
            rep.warnings.push("已取消分页".into());
            return Ok(rep);
        }
        let d = match src
            .first
            .take()
            .map(Ok)
            .unwrap_or_else(|| list(api, uid, pn))
        {
            Ok(v) => v,
            Err(e) => {
                rep.warnings.push(format!("第 {pn} 页：{e}"));
                if e.is::<crate::api::Risk>() {
                    return Ok(rep);
                }
                break;
            }
        };
        let vl = d["list"]["vlist"].as_array().context("缺少 vlist")?;
        if d["page"].get("pn").is_some_and(|n| num(n) != Some(pn)) {
            rep.warnings.push(format!("投稿页码不符，期望第 {pn} 页"));
            break;
        }
        rep.pages = pn;
        let c = num(&d["page"]["count"]);
        if let (Some(a), Some(b)) = (count, c) {
            if a != b {
                consistent = false;
                rep.warnings.push("翻页期间普通投稿总数发生变化".into())
            }
        }
        if c.is_none() {
            consistent = false;
            rep.warnings.push(format!("第 {pn} 页缺少可信投稿计数"));
        }
        count = c;
        let before = listed.len();
        for item in vl {
            if stop.check().is_err() {
                rep.warnings.push("已取消分页".into());
                return Ok(rep);
            }
            let hint = flag(&item["is_charging_arc"]) == Some(true);
            let id = if let Some(b) = item["bvid"].as_str().filter(|s| bv(s)) {
                Input::Bv(b.into())
            } else if let Some(a) = num(&item["aid"]) {
                Input::Av(a)
            } else {
                consistent = false;
                rep.warnings.push("索引有未标识的稿件".into());
                continue;
            };
            let key = match &id {
                Input::Av(a) => format!("av{a}"),
                Input::Bv(b) => b.clone(),
                _ => unreachable!(),
            };
            let count_key = num(&item["aid"]).map_or_else(|| key.clone(), |n| format!("av{n}"));
            if processed.contains(&key) {
                rep.note_source(&key, "空间投稿");
            }
            if !listed.insert(count_key) || processed.contains(&key) {
                continue;
            }
            if detail_checks >= limits.detail_checks_per_source {
                rep.warnings.push("普通投稿达到本次详情核验预算".into());
                break 'archive;
            }
            detail_checks += 1;
            // A negative list hint isn't proof of a non-exclusive video: query player metadata.
            match view(api, &id) {
                Ok(v) if v.owner.uid == uid && processed.insert(v.bv.clone()) => {
                    rep.note_source(&v.bv, "空间投稿");
                    if let Err(e) = expand(api, v, hint, &mut rep, stop, &mut update) {
                        rep.warnings.push(e.to_string());
                        return Ok(rep);
                    }
                }
                Ok(v) if v.owner.uid == uid => rep.note_source(&v.bv, "空间投稿"),
                Ok(_) => {
                    consistent = false;
                    rep.warnings.push(format!("{key} 投稿者不匹配，已排除"));
                }
                Err(e) if e.is::<crate::api::Risk>() => {
                    rep.warnings.push(format!("{key}：{e}"));
                    return Ok(rep);
                }
                Err(e) => rep.warnings.push(format!(
                    "{key} {}：{e}",
                    if hint {
                        "充电候选，详情不可见"
                    } else {
                        "详情不可核实"
                    }
                )),
            };
            update(&rep);
            if !api.is_fixture() {
                thread::sleep(Duration::from_millis(160))
            }
        }
        update(&rep);
        if let Some(c) = count {
            if listed.len() as u64 >= c {
                rep.ended = consistent && listed.len() as u64 == c;
                if !rep.ended {
                    rep.warnings.push("计数不一致，不能确认索引终点".into())
                }
                break;
            }
        }
        if vl.is_empty() || listed.len() == before {
            rep.warnings.push(
                if vl.is_empty() {
                    "空页但计数缺失或未达标"
                } else {
                    "页内容重复，提前停止"
                }
                .into(),
            );
            break;
        }
        if pn == limits.archive_pages {
            rep.warnings.push("达到分页保护上限".into())
        }
    }
    if api.logged && stop.check().is_ok() {
        if let Err(e) = crate::space_feed::enrich(
            api,
            uid,
            &mut rep,
            &mut processed,
            stop,
            &mut update,
            limits,
        ) {
            rep.warnings.push(format!("空间动态：{e}"));
        }
    }
    Ok(rep)
}
