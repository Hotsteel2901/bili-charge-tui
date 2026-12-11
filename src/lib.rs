pub mod api;
pub mod auth;
pub mod discovery;
pub mod media;
mod space_feed;
pub mod ui;
use anyhow::{bail, Result};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn check(&self) -> Result<()> {
        if self.0.load(Ordering::Acquire) {
            bail!("已取消")
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Owner {
    pub uid: u64,
    pub name: String,
}
#[derive(Clone, Debug)]
pub struct Part {
    pub bv: String,
    pub aid: u64,
    pub cid: u64,
    pub n: u64,
    pub title: String,
    pub seconds: u64,
    pub date: i64,
}
impl Part {
    pub fn key(&self) -> String {
        format!("{}:{}", self.bv, self.cid)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Quality {
    pub id: u64,
    pub codec: String,
}
#[derive(Clone)]
pub struct Track {
    pub q: Quality,
    pub url: String,
    pub desc: String,
    pub rate: u64,
}
#[derive(Default, Clone)]
pub struct Tracks {
    pub video: Vec<Track>,
    pub audio: Vec<Track>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Audio,
    Video,
    Both,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Audio => "仅音频 MP3",
            Self::Video => "仅成片（含音轨）",
            Self::Both => "MP3＋成片",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Audio => Self::Video,
            Self::Video => Self::Both,
            Self::Both => Self::Audio,
        }
    }
}

#[derive(Clone)]
pub struct Choice {
    pub mode: Mode,
    pub video: Option<Quality>,
    pub audio: Quality,
}
impl Choice {
    pub fn first(t: &Tracks) -> Result<Self> {
        Ok(Self {
            mode: Mode::Both,
            video: t.video.first().map(|x| x.q.clone()),
            audio: t
                .audio
                .first()
                .ok_or_else(|| anyhow::anyhow!("没有音轨"))?
                .q
                .clone(),
        })
    }
    pub fn select<'a>(&self, t: &'a Tracks) -> Result<(Option<&'a Track>, &'a Track)> {
        let a = t
            .audio
            .iter()
            .find(|x| x.q == self.audio)
            .ok_or_else(|| anyhow::anyhow!("所选音质不可用，请手动重选"))?;
        let v = if self.mode != Mode::Audio {
            Some(
                t.video
                    .iter()
                    .find(|x| Some(&x.q) == self.video.as_ref())
                    .ok_or_else(|| anyhow::anyhow!("所选画质/编码不可用，请手动重选"))?,
            )
        } else {
            None
        };
        Ok((v, a))
    }
}
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
