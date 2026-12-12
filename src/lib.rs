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
    // Dropping an in-flight reqwest future interrupts both headers and body reads.
    // Sampling the same token keeps old blocking callers and FFmpeg cancellation compatible.
    pub(crate) async fn guard<T>(&self, f: impl std::future::Future<Output = T>) -> Result<T> {
        tokio::pin!(f);
        loop {
            self.check()?;
            tokio::select! {
                value = &mut f => {self.check()?; return Ok(value)},
                _ = tokio::time::sleep(std::time::Duration::from_millis(35)) => {}
            }
        }
    }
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
            Self::Audio => "仅下载音频（MP3）",
            Self::Video => "仅下载视频（无音轨 MKV）",
            Self::Both => "视频+音频（合并 MKV + 单独 MP3）",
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
    pub audio: Option<Quality>,
}
impl Choice {
    pub fn first(t: &Tracks) -> Result<Self> {
        anyhow::ensure!(!t.audio.is_empty() || !t.video.is_empty(), "没有音视频轨道");
        Ok(Self {
            mode: Mode::Both,
            video: t.video.first().map(|x| x.q.clone()),
            audio: t.audio.first().map(|x| x.q.clone()),
        })
    }
    pub fn select<'a>(&self, t: &'a Tracks) -> Result<(Option<&'a Track>, Option<&'a Track>)> {
        let a = if self.mode != Mode::Video {
            Some(
                t.audio
                    .iter()
                    .find(|x| Some(&x.q) == self.audio.as_ref())
                    .ok_or_else(|| {
                        anyhow::anyhow!("所选音质不可用，请重选音质或明确切换为仅下载视频")
                    })?,
            )
        } else {
            None
        };
        let v = if self.mode != Mode::Audio {
            Some(
                t.video
                    .iter()
                    .find(|x| Some(&x.q) == self.video.as_ref())
                    .ok_or_else(|| {
                        anyhow::anyhow!("所选画质/编码不可用，请重选画质或明确切换为仅下载音频")
                    })?,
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
