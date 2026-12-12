//! An independent candidate index, NOT an entitlement source or exhaustive catalogue.
//! Only original archive cards from this creator; no traversal of forwards or text links.
use crate::{
    api::{bv, data, flag, num, params, Api},
    discovery::{expand, view, Input, Report},
    Cancel,
};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::{collections::HashSet, thread, time::Duration};
const PATH: &str = "/x/polymer/web-dynamic/v1/feed/space";
const FEATURES:&str="itemOpusStyle,listOnlyfans,opusBigCover,onlyfansVote,forwardListHidden,decorationCard,commentsNewVersion,onlyfansAssetsV2,ugcDelete,onlyfansQaCard";
#[derive(Default)]
struct FeedPage {
    candidates: Vec<String>,
    unresolved: usize,
    more: Option<bool>,
    next: Option<String>,
    empty: bool,
}
fn decode(feed: &Value, uid: u64) -> Result<FeedPage> {
    crate::api::check_risk(feed)?;
    let items = feed["items"].as_array().context("空间动态缺少 items")?;
    let mut page = FeedPage {
        more: flag(&feed["has_more"]),
        empty: items.is_empty(),
        ..Default::default()
    };
    for item in items {
        if item["type"] == "DYNAMIC_TYPE_FORWARD" || item.get("orig").is_some_and(|v| !v.is_null())
        {
            continue;
        }
        let major = &item["modules"]["module_dynamic"]["major"];
        let author = num(&item["modules"]["module_author"]["mid"]);
        if author.is_some_and(|a| a != uid) {
            continue;
        }
        match major["type"].as_str() {
            Some("MAJOR_TYPE_ARCHIVE") => match major["archive"]["bvid"].as_str().filter(|x| bv(x))
            {
                Some(b) => page.candidates.push(b.into()),
                None => page.unresolved += 1,
            },
            Some("MAJOR_TYPE_BLOCKED") | Some("MAJOR_TYPE_UPOWER_COMMON") => page.unresolved += 1,
            _ => {}
        }
    }
    // Server offset first. Pinned SpaceDynamicFeed uses the last entry's id_str when
    // the service supplies no offset; never use a local increment or guess a page count.
    page.next = feed["offset"]
        .as_str()
        .filter(|x| !x.is_empty())
        .or_else(|| items.last()?.get("id_str")?.as_str())
        .filter(|s| !s.is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .map(str::to_string);
    Ok(page)
}
pub(crate) fn enrich(
    api: &Api,
    uid: u64,
    rep: &mut Report,
    processed: &mut HashSet<String>,
    stop: &Cancel,
    update: &mut impl FnMut(&Report),
    limits: crate::discovery::Limits,
) -> Result<()> {
    let mut cursor = None::<String>;
    let mut cursors = HashSet::new();
    rep.feed_started = true;
    let mut checks = 0usize;
    for _ in 0..limits.feed_pages {
        stop.check()?;
        let mut query = params(&[
            ("host_mid", uid.to_string()),
            ("page_size", "20".into()),
            ("timezone_offset", "-480".into()),
            ("platform", "web".into()),
            ("features", FEATURES.into()),
            ("web_location", "333.1387".into()),
        ]);
        if let Some(c) = &cursor {
            query.insert("offset".into(), c.clone());
        }
        let raw = api.get(PATH, Some(query))?;
        let page = decode(data(&raw)?, uid)?;
        rep.feed_pages += 1;
        rep.feed_unknown += page.unresolved;
        for b in page.candidates {
            stop.check()?;
            if processed.contains(&b) {
                rep.note_source(&b, "空间动态");
                continue;
            }
            if checks >= limits.detail_checks_per_source {
                bail!("空间动态达到本次详情核验预算")
            }
            checks += 1;
            match view(api, &Input::Bv(b.clone())) {
                Ok(v) if v.owner.uid == uid => {
                    processed.insert(b.clone());
                    rep.note_source(&b, "空间动态");
                    expand(api, v, false, rep, stop, update)?;
                }
                Ok(_) => rep
                    .warnings
                    .push(format!("动态候选 {b} 投稿者不匹配，已排除")),
                Err(e) if e.is::<crate::api::Risk>() => return Err(e),
                Err(e) => rep
                    .warnings
                    .push(format!("动态候选 {b}：详情无法核对：{e}")),
            }
            update(rep);
            if !api.is_fixture() {
                thread::sleep(Duration::from_millis(180))
            }
        }
        update(rep);
        match page.more {
            Some(false) => {
                rep.feed_ended = true;
                return Ok(());
            }
            Some(true) if !page.empty => {
                let c = page.next.ok_or_else(|| anyhow!("有更多动态但游标缺失"))?;
                if !cursors.insert(c.clone()) {
                    bail!("空间动态游标重复")
                }
                cursor = Some(c);
            }
            Some(true) => bail!("空间动态空页仍称有更多"),
            None => bail!("空间动态缺少可信的 has_more，不能确认终点"),
        }
        if !api.is_fixture() {
            thread::sleep(Duration::from_millis(180))
        }
    }
    bail!("空间动态达到本次 {} 页上限", limits.feed_pages)
}
