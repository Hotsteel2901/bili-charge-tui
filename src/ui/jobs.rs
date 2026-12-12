//! One serial download producer, one coalesced progress slot, and a bounded
//! lossless lane for state transitions. Always drop the receiver before joining.
use super::*;
use std::sync::{
    mpsc::{sync_channel, Receiver, SyncSender},
    Arc, Mutex,
};
pub(super) enum Job {
    Scan(Box<Report>),
    ScanEnd(Box<Result<Report>>),
    Probe(String, Result<Tracks>),
    ProbeEnd(Option<String>),
    End(usize, Result<Vec<PathBuf>>),
}
#[derive(Clone)]
pub(super) struct Sender {
    pub events: SyncSender<Job>,
    progress: Arc<Mutex<Option<(usize, String)>>>,
}
pub(super) fn transport() -> (Sender, Receiver<Job>) {
    let (events, rx) = sync_channel(32);
    (
        Sender {
            events,
            progress: Arc::default(),
        },
        rx,
    )
}
impl Sender {
    pub fn progress(&self, i: usize, m: String) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = Some((i, m));
    }
    fn take(&self) -> Option<(usize, String)> {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}
#[derive(Default)]
struct Delta {
    rows: usize,
    warnings: usize,
}
impl Delta {
    fn collect(&mut self, r: &Report) -> Report {
        let mut chunk = Report {
            parts: r.parts[self.rows..].to_vec(),
            warnings: r.warnings[self.warnings..].to_vec(),
            pages: r.pages,
            ended: r.ended,
            feed_pages: r.feed_pages,
            feed_started: r.feed_started,
            feed_ended: r.feed_ended,
            feed_unknown: r.feed_unknown,
            ..Report::default()
        };
        for p in &chunk.parts {
            let key = p.key();
            if let Some(h) = r.access.get(&key) {
                chunk.access.insert(key, *h);
            }
            if let Some(s) = r.sources.get(&p.bv) {
                chunk.sources.insert(p.bv.clone(), s.clone());
            }
        }
        self.rows = r.parts.len();
        self.warnings = r.warnings.len();
        chunk
    }
}
impl App {
    pub(super) fn replace_report(&mut self, r: Report) {
        let anchor = self.index.row(self.b.cursor).map(|row| row.key.clone());
        self.r = r;
        self.index = Index::default();
        self.index.query(&self.b.filter);
        self.index.extend(&self.r);
        self.b.selected.retain(|k| self.index.pos(k).is_some());
        self.b.cursor = anchor
            .and_then(|k| self.index.visible_pos(&k))
            .unwrap_or_else(|| self.b.cursor.min(self.index.len().saturating_sub(1)));
    }
    fn append(&mut self, r: Report) {
        self.r.parts.extend(r.parts);
        self.r.access.extend(r.access);
        self.r.sources.extend(r.sources);
        self.r.warnings.extend(r.warnings);
        self.r.pages = r.pages;
        self.r.ended = r.ended;
        self.r.feed_started = r.feed_started;
        self.r.feed_pages = r.feed_pages;
        self.r.feed_ended = r.feed_ended;
        self.r.feed_unknown = r.feed_unknown;
        self.index.extend(&self.r);
    }
    pub(super) fn scan(&mut self, api: &Api, tx: &Sender, source: Source, retry: bool) {
        if self.probing
            || self.running.is_some()
            || self.stats.waiting > 0
            || (retry && self.scanning)
        {
            self.note = "请等待当前扫描、核验或队列结束".into();
            return;
        }
        if api.blocked() {
            self.note = "平台要求暂停，本次会话不再请求".into();
            return;
        }
        self.scanning = true;
        self.rescanning = retry;
        self.scan_stop = Cancel::default();
        if retry {
            self.note = "重新核对中，保留上次列表；按 x 停止".into();
            self.pre.clear();
            self.tracks.clear();
            self.errors.clear();
        }
        let stop = self.scan_stop.clone();
        let a = api.clone();
        let t = tx.events.clone();
        self.workers.push(thread::spawn(move || {
            let mut last = None;
            let mut delta = Delta::default();
            let result = discover(&a, source, &stop, |r| {
                if !retry && last.is_none_or(|i: Instant| i.elapsed() >= Duration::from_millis(120))
                {
                    if t.send(Job::Scan(Box::new(delta.collect(r)))).is_err() {
                        stop.stop();
                    }
                    last = Some(Instant::now());
                }
            });
            let _ = t.send(Job::ScanEnd(Box::new(result)));
        }));
    }
    fn finish_scan(&mut self, r: Result<Report>) {
        self.scanning = false;
        match r {
            Ok(mut r) => {
                if self.rescanning && (!r.ended || !r.feed_ended || !r.warnings.is_empty()) {
                    let current: HashSet<_> = r.parts.iter().map(Part::key).collect();
                    let before = r.parts.len();
                    for p in &self.r.parts {
                        if !current.contains(&p.key()) {
                            r.access
                                .insert(p.key(), crate::api::AccessHint::Unconfirmed);
                            r.note_source(&p.bv, "上次发现，本轮未核实");
                            r.parts.push(p.clone());
                        }
                    }
                    if r.parts.len() > before {
                        r.warnings.push(format!(
                            "本轮未能核实 {} 个旧分 P，已保留并标记，入队前须重新核验",
                            r.parts.len() - before
                        ));
                    }
                }
                if !self.rescanning && r.parts.len() >= self.index.rows.len() {
                    // Final snapshots preserve discovery order; do not re-fold 10k titles.
                    self.r = r;
                    self.index.extend(&self.r);
                } else {
                    self.replace_report(r);
                }
                self.note = if self.scan_stop.check().is_err() {
                    "扫描已停止，已保留结果 · r 重新扫描".into()
                } else if let Some(w) = self.r.warnings.first() {
                    format!("{} · 按 4 查看详情", w)
                } else if self.r.feed_unknown > 0 {
                    format!("{}张卡片待核实，结果可能不全", self.r.feed_unknown)
                } else {
                    String::new()
                };
            }
            Err(e) => {
                self.r.warnings.push(e.to_string());
                self.note = format!("扫描停止，已发现结果保留：{e}");
            }
        }
        self.rescanning = false;
        self.clamp_cursor();
    }
    pub(super) fn prepare(&mut self, api: &Api, tx: &Sender) {
        if self.probing || self.rescanning {
            self.note = "正在核验或重新扫描，请稍候".into();
            return;
        }
        if api.blocked() {
            self.note = "平台要求暂停，本次会话不再请求".into();
            return;
        }
        let mut parts = vec![];
        for row in &self.index.rows {
            if self.b.selected.contains(&row.key) {
                parts.push(self.r.parts[row.position].clone());
            }
        }
        if parts.is_empty() {
            self.note = "请先选择至少一个分 P".into();
            return;
        }
        self.pre = parts.iter().map(Part::key).collect();
        for k in &self.pre {
            self.tracks.remove(k);
            self.errors.remove(k);
        }
        self.probe_stop = Cancel::default();
        self.probing = true;
        self.probed = 0;
        self.switch(Tab::Plan);
        self.idx = 0;
        self.note = "正在按账号逐条核验 · x 取消，未核验项不入队".into();
        let stop = self.probe_stop.clone();
        let api = api.with_cancel(&stop);
        let t = tx.events.clone();
        self.workers.push(thread::spawn(move || {
            let mut reason = None;
            for p in parts {
                if stop.check().is_err() {
                    reason = Some("核验已取消".into());
                    break;
                }
                let result = api.tracks(&p).map(|mut tracks| {
                    for v in tracks.audio.iter_mut().chain(tracks.video.iter_mut()) {
                        // Keep only the offered qualities, never the signed addresses.
                        v.url = String::new();
                    }
                    tracks
                });
                let risk = result
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.is::<crate::api::Risk>());
                if t.send(Job::Probe(p.key(), result)).is_err() {
                    return;
                }
                if risk {
                    reason = Some("平台要求暂停，余项未核验".into());
                    break;
                }
                if stop.check().is_err() {
                    reason = Some("核验已取消".into());
                    break;
                }
            }
            let _ = t.send(Job::ProbeEnd(reason));
        }));
    }
    pub(super) fn enqueue(&mut self) {
        if self.pre.len() != self.b.selected.len()
            || self.pre.iter().any(|k| !self.b.selected.contains(k))
        {
            self.note = "选择已变更 · r 重新核验当前选择，原批次未入队".into();
            return;
        }
        let (mut rejected, mut enqueued, mut duplicate) = (0, 0, 0);
        let first = self.queue.len();
        for key in &self.pre {
            let Some((t, c)) = self.tracks.get(key).zip(self.choices.get(key)) else {
                rejected += 1;
                continue;
            };
            let Some(pos) = self.index.pos(key) else {
                rejected += 1;
                continue;
            };
            if c.select(t).is_err() {
                rejected += 1;
                continue;
            }
            if !self.live.insert(key.clone()) {
                duplicate += 1;
                continue;
            }
            self.pending.push_back(self.queue.len());
            self.queue.push(Entry {
                p: self.r.parts[pos].clone(),
                c: c.clone(),
                state: State::Waiting,
                msg: "等待".into(),
                stop: Cancel::default(),
            });
            enqueued += 1;
        }
        self.stats.waiting += enqueued;
        self.note =
            format!("已入队 {enqueued} · 未入队 {rejected} · 重复 {duplicate}（回品质页查看原因）");
        if enqueued > 0 {
            self.switch(Tab::Queue);
            self.idx = first;
        }
    }
    pub(super) fn command(&mut self, k: K, api: &Api) {
        let Some(j) = self.queue.get_mut(self.idx) else {
            return;
        };
        match k {
            K::Char('x') if j.state == State::Waiting => {
                j.state = State::Cancelled;
                j.msg = "已取消".into();
                self.stats.waiting -= 1;
                self.stats.cancelled += 1;
                self.live.remove(&j.p.key());
            }
            K::Char('x') if j.state == State::Running => {
                j.stop.stop();
                j.msg = "正在取消".into();
            }
            K::Char('r') if matches!(j.state, State::Failed | State::Cancelled) => {
                if api.blocked() {
                    self.note = "平台要求暂停，本次会话不再请求".into();
                    return;
                }
                if !self.live.insert(j.p.key()) {
                    self.note = "这一分 P 已在队列中".into();
                    return;
                }
                if j.state == State::Failed {
                    self.stats.failed -= 1;
                } else {
                    self.stats.cancelled -= 1;
                }
                self.stats.waiting += 1;
                j.state = State::Waiting;
                j.stop = Cancel::default();
                j.msg = "等待重试".into();
                // A waiting item cancelled before dispatch may still be in the FIFO.
                if !self.pending.contains(&self.idx) {
                    self.pending.push_back(self.idx);
                }
            }
            _ => {}
        }
    }
    fn finish_download(&mut self, i: usize, r: Result<Vec<PathBuf>>) {
        let j = &mut self.queue[i];
        self.running = None;
        self.live.remove(&j.p.key());
        match r {
            Ok(paths) => {
                j.state = State::Done;
                self.stats.done += 1;
                j.msg = format!(
                    "完成：\n{}",
                    paths
                        .iter()
                        .filter_map(|p| p.strip_prefix(&self.out).ok()?.to_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                );
            }
            Err(e) => {
                if j.stop.check().is_err() {
                    self.stats.cancelled += 1;
                    j.state = State::Cancelled;
                } else {
                    self.stats.failed += 1;
                    j.state = State::Failed;
                }
                j.msg = format!("未完成：{e}");
                if e.is::<crate::api::Risk>() {
                    for pos in self.pending.drain(..) {
                        let j = &mut self.queue[pos];
                        if j.state == State::Waiting {
                            j.state = State::Cancelled;
                            self.stats.waiting -= 1;
                            self.stats.cancelled += 1;
                            self.live.remove(&j.p.key());
                            j.msg = "平台要求暂停，未发起请求".into();
                        }
                    }
                }
            }
        }
        if self.stats.waiting == 0 {
            self.note = format!(
                "队列结果 · 成功 {} · 失败 {} · 已取消 {}  | ? 查看详情，r 重试",
                self.stats.done, self.stats.failed, self.stats.cancelled
            );
        }
    }
    fn dispatch(&mut self, api: &Api, tx: &Sender) -> bool {
        if self.running.is_some() {
            return false;
        }
        while let Some(i) = self.pending.pop_front() {
            let j = &mut self.queue[i];
            if j.state != State::Waiting {
                continue;
            }
            j.state = State::Running;
            j.msg = "正在核实账号与权限".into();
            self.running = Some(i);
            self.stats.waiting -= 1;
            let (p, c, stop) = (j.p.clone(), j.c.clone(), j.stop.clone());
            let (out, api, tx) = (self.out.clone(), api.clone(), tx.clone());
            self.workers.push(thread::spawn(move || {
                let r = download(&api, &p, &c, &out, &stop, |m| tx.progress(i, m));
                let _ = tx.events.send(Job::End(i, r));
            }));
            return true;
        }
        false
    }
    pub(super) fn tick(&mut self, api: &Api, tx: &Sender, rx: &Receiver<Job>) -> bool {
        let mut dirty = false;
        if let Some((i, m)) = tx.take() {
            if self.running == Some(i) && self.queue[i].stop.check().is_ok() {
                self.queue[i].msg = m;
                dirty = true;
            }
        }
        for msg in rx.try_iter().take(32) {
            dirty = true;
            match msg {
                Job::Scan(chunk) => self.append(*chunk),
                Job::ScanEnd(r) => self.finish_scan(*r),
                Job::Probe(k, res) => {
                    self.probed += 1;
                    match res.and_then(|t| Ok((Choice::first(&t)?, t))) {
                        Ok((c, t)) => {
                            self.choices.entry(k.clone()).or_insert(c);
                            self.tracks.insert(k, t);
                        }
                        Err(e) => {
                            self.errors.insert(k, e.to_string());
                        }
                    }
                }
                Job::ProbeEnd(reason) => {
                    self.probing = false;
                    if let Some(why) = reason {
                        for k in self.pre.iter().skip(self.probed) {
                            self.errors.insert(k.clone(), why.clone());
                        }
                        self.note = format!("{why} · r 重新核验，未通过项不入队");
                    } else {
                        self.note =
                            "逐条检查所选品质，再按 Enter。服务端没有的档位绝不替换。".into();
                    }
                }
                Job::End(i, r) => self.finish_download(i, r),
            }
        }
        self.workers.retain(|h| !h.is_finished());
        self.dispatch(api, tx) || dirty
    }
}
