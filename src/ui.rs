//! Keyboard-driven workflow. All file, network and FFmpeg work runs off the UI thread.
mod catalog;
mod jobs;
mod terminal;
mod view;

use crate::{
    api::Api,
    clean,
    discovery::{discover, Report, Source},
    media::download,
    Cancel, Choice, Mode, Part, Track, Tracks,
};
use anyhow::Result;
pub use catalog::Browser;
use catalog::Index;
use crossterm::event::KeyCode as K;
use jobs::{transport, Sender};
use ratatui::{Frame, Terminal};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
pub use terminal::{input, run};
use unicode_segmentation::UnicodeSegmentation;
use view::Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    List,
    Plan,
    Queue,
    Issues,
}
impl Tab {
    const ALL: [Self; 4] = [Self::List, Self::Plan, Self::Queue, Self::Issues];
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}
struct Entry {
    p: Part,
    c: Choice,
    state: State,
    msg: String,
    stop: Cancel,
}
#[derive(Default)]
struct Stats {
    waiting: usize,
    done: usize,
    failed: usize,
    cancelled: usize,
}
struct App {
    b: Browser,
    r: Report,
    index: Index,
    tab: Tab,
    filtering: bool,
    detail: Option<u16>,
    detail_limit: std::cell::Cell<u16>,
    idx: usize,
    positions: [usize; 4],
    page: usize,
    note: String,
    owner: String,
    out: PathBuf,
    scanning: bool,
    rescanning: bool,
    source: Option<Source>,
    probing: bool,
    probed: usize,
    pre: Vec<String>,
    tracks: HashMap<String, Tracks>,
    choices: HashMap<String, Choice>,
    errors: HashMap<String, String>,
    queue: Vec<Entry>,
    pending: VecDeque<usize>,
    running: Option<usize>,
    live: HashSet<String>,
    stats: Stats,
    scan_stop: Cancel,
    probe_stop: Cancel,
    workers: Vec<JoinHandle<()>>,
    exit: bool,
    colors: Palette,
}
impl App {
    fn new(owner: String, out: PathBuf) -> Self {
        Self {
            owner,
            out,
            b: Browser::default(),
            r: Report::default(),
            index: Index::default(),
            tab: Tab::List,
            filtering: false,
            detail: None,
            detail_limit: std::cell::Cell::new(0),
            idx: 0,
            positions: [0; 4],
            page: 12,
            note: "正在读取可见索引 · x 停止并保留结果".into(),
            scanning: true,
            rescanning: false,
            source: None,
            probing: false,
            probed: 0,
            pre: vec![],
            tracks: HashMap::new(),
            choices: HashMap::new(),
            errors: HashMap::new(),
            queue: vec![],
            pending: VecDeque::new(),
            running: None,
            live: HashSet::new(),
            stats: Stats::default(),
            scan_stop: Cancel::default(),
            probe_stop: Cancel::default(),
            workers: vec![],
            exit: false,
            colors: Palette::detect(),
        }
    }
    fn current(&self) -> usize {
        if self.tab == Tab::List {
            self.b.cursor
        } else {
            self.idx
        }
    }
    fn len(&self) -> usize {
        match self.tab {
            Tab::List => self.index.len(),
            Tab::Plan => self.pre.len(),
            Tab::Queue => self.queue.len(),
            Tab::Issues => self.r.warnings.len(),
        }
    }
    fn set_cursor(&mut self, i: usize) {
        let i = i.min(self.len().saturating_sub(1));
        if self.tab == Tab::List {
            self.b.cursor = i;
        } else {
            self.idx = i;
        }
    }
    fn clamp_cursor(&mut self) {
        self.set_cursor(self.current());
    }
    fn switch(&mut self, tab: Tab) {
        self.positions[self.tab as usize] = self.current();
        self.tab = tab;
        self.set_cursor(self.positions[tab as usize]);
    }
    fn status(&self, k: &str) -> &str {
        match self.errors.get(k) {
            Some(s) if s.contains("无权") => "无完整播放权",
            Some(s) if s.contains("试看") => "试看/待核时长",
            Some(s) if s.contains("未登录") => "需登录",
            Some(s) if s.contains("取消") => "未核验",
            Some(_) => "核验失败",
            None if self.tracks.contains_key(k) => "已验权",
            _ => self.r.access.get(k).map_or("待验权", |h| h.text()),
        }
    }
    fn plan_part(&self, k: &str) -> Option<&Part> {
        self.r.parts.get(self.index.pos(k)?)
    }
    fn chosen(&self, k: &str) -> String {
        if let Some(e) = self.errors.get(k) {
            return e.clone();
        }
        let Some((t, c)) = self.tracks.get(k).zip(self.choices.get(k)) else {
            return "等待权限和品质检查".into();
        };
        let show = |tr: &Track| format!("{} {} {}", tr.q.id, tr.q.codec, tr.desc);
        match c.select(t) {
            Ok((v, a)) => format!(
                "{} | {} | {}",
                c.mode.label(),
                v.map(show).unwrap_or_else(|| "不下载视频轨".into()),
                a.map(show).unwrap_or_else(|| "不下载音轨".into())
            ),
            Err(e) => format!("{} · {e}", c.mode.label()),
        }
    }
    fn edit_filter(&mut self, value: &str) {
        let room = 512usize.saturating_sub(self.b.filter.len());
        let end = value.floor_char_boundary(room.min(value.len()));
        if end < value.len() {
            self.note = "筛选词最多 512 字节，已截断".into();
        }
        self.b.filter.push_str(&value[..end]);
        self.update_filter();
    }
    fn update_filter(&mut self) {
        let anchor = self.index.row(self.b.cursor).map(|row| row.key.clone());
        self.index.query(&self.b.filter);
        self.b.cursor = anchor
            .and_then(|key| self.index.visible_pos(&key))
            .unwrap_or(0);
    }
    fn change_quality(&mut self, k: K) {
        let Some(key) = self.pre.get(self.idx) else {
            return;
        };
        let Some((t, c)) = self.tracks.get(key).zip(self.choices.get_mut(key)) else {
            self.note = "这一分 P 未通过核验 · r 重新核验".into();
            return;
        };
        fn cycle(list: &[Track], q: &mut Option<crate::Quality>, same_id: bool) -> bool {
            if list.is_empty() {
                return false;
            }
            let start = list.iter().position(|x| Some(&x.q) == q.as_ref());
            let next = (1..=list.len())
                .map(|n| (start.unwrap_or(list.len() - 1) + n) % list.len())
                .find(|i| {
                    !same_id
                        || q.as_ref()
                            .is_some_and(|v| v.id == list[*i].q.id && v != &list[*i].q)
                });
            if let Some(i) = next {
                *q = Some(list[i].q.clone());
                true
            } else {
                false
            }
        }
        match k {
            K::Char('m') => c.mode = c.mode.next(),
            K::Char(a @ ('v' | 'c')) => {
                if c.mode == Mode::Audio {
                    self.note = "仅音频模式不请求视频轨 · m 切换模式".into();
                    return;
                }
                if !cycle(&t.video, &mut c.video, a == 'c') {
                    self.note = if a == 'c' {
                        "当前档位没有其他编码 · v 换档位"
                    } else {
                        "没有可选视频轨"
                    }
                    .into();
                    return;
                }
            }
            K::Char('o') => {
                if c.mode == Mode::Video {
                    self.note = "仅视频模式不请求音轨 · m 切换模式".into();
                    return;
                }
                if !cycle(&t.audio, &mut c.audio, false) {
                    self.note = "没有可选音轨".into();
                    return;
                }
            }
            K::Char('b') => {
                let c = c.clone();
                for k in &self.pre {
                    if self.tracks.contains_key(k) {
                        self.choices.insert(k.clone(), c.clone());
                    }
                }
                self.note = "已应用至本批 · 不匹配的品质会提示并拒绝入队".into();
                return;
            }
            _ => return,
        }
        self.note = self.chosen(key);
    }
    fn key(&mut self, k: K, api: &Api, tx: &Sender) {
        if let Some(y) = self.detail {
            let y = y.min(self.detail_limit.get());
            match k {
                K::Esc | K::Char('?') => self.detail = None,
                K::Down | K::Char('j') => self.detail = Some(y.saturating_add(1)),
                K::Up | K::Char('k') => self.detail = Some(y.saturating_sub(1)),
                K::PageDown => self.detail = Some(y.saturating_add(self.page as u16)),
                K::PageUp => self.detail = Some(y.saturating_sub(self.page as u16)),
                K::Home => self.detail = Some(0),
                K::Char('q') => self.exit = true,
                _ => {}
            }
            return;
        }
        if self.filtering {
            match k {
                K::Esc => {
                    self.b.filter.clear();
                    self.update_filter();
                    self.filtering = false;
                }
                K::Enter => self.filtering = false,
                K::Char(c) => self.edit_filter(c.encode_utf8(&mut [0; 4])),
                K::Backspace => {
                    if let Some((i, _)) = self.b.filter.grapheme_indices(true).next_back() {
                        self.b.filter.truncate(i);
                        self.update_filter();
                    }
                }
                _ => {}
            }
            return;
        }
        let cur = self.current();
        match k {
            K::Char('?') => self.detail = Some(0),
            K::Char('q') => self.exit = true,
            K::Char(c @ '1'..='4') => self.switch(Tab::ALL[c as usize - '1' as usize]),
            K::Tab => self.switch(Tab::ALL[(self.tab as usize + 1) % 4]),
            K::BackTab => self.switch(Tab::ALL[(self.tab as usize + 3) % 4]),
            K::Up | K::Char('k') => self.set_cursor(cur.saturating_sub(1)),
            K::Down | K::Char('j') => self.set_cursor(cur.saturating_add(1)),
            K::PageUp => self.set_cursor(cur.saturating_sub(self.page)),
            K::PageDown => self.set_cursor(cur.saturating_add(self.page)),
            K::Home => self.set_cursor(0),
            K::End => self.set_cursor(self.len()),
            K::Esc if self.tab != Tab::List => self.switch(Tab::List),
            K::Char('r') if matches!(self.tab, Tab::List | Tab::Issues) => {
                if let Some(source) = self.source.as_ref().map(Source::fresh) {
                    self.switch(Tab::List);
                    self.scan(api, tx, source, true);
                }
            }
            _ => match self.tab {
                Tab::List => match k {
                    K::Char(c @ (' ' | 'a' | 'i')) => {
                        self.b.mark_indexed(&self.index, c);
                        if !self.scanning && self.r.warnings.is_empty() {
                            self.note.clear();
                        }
                    }
                    K::Char('/') => self.filtering = true,
                    K::Esc => {
                        self.b.filter.clear();
                        self.update_filter();
                    }
                    K::Char('x') if self.scanning => {
                        self.scan_stop.stop();
                        self.note = "正在停止，已发现项会保留".into();
                    }
                    K::Enter => self.prepare(api, tx),
                    _ => {}
                },
                Tab::Plan => match k {
                    K::Char('x') if self.probing => {
                        self.probe_stop.stop();
                        self.note = "正在取消核验".into();
                    }
                    _ if self.probing => self.note = "正在核验 · x 取消".into(),
                    K::Char('r') => self.prepare(api, tx),
                    K::Enter if api.blocked() => {
                        self.note = "平台要求暂停，本次会话不再请求".into()
                    }
                    K::Enter => self.enqueue(),
                    _ => self.change_quality(k),
                },
                Tab::Queue => self.command(k, api),
                Tab::Issues => {}
            },
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.scan_stop.stop();
        self.probe_stop.stop();
        if let Some(i) = self.running {
            self.queue[i].stop.stop();
        }
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests;
