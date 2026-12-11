use crate::{
    api::Api,
    clean,
    discovery::{discover, Report, Source},
    media::download,
    Cancel, Choice, Part, Track, Tracks,
};
use anyhow::Result;
use crossterm::{
    event::{self, Event, KeyCode as K, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Frame, Terminal,
};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::PathBuf,
    sync::mpsc::{channel, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Browser {
    pub filter: String,
    pub selected: HashSet<String>,
    pub cursor: usize,
}
impl Browser {
    pub fn visible<'a>(&self, r: &'a Report) -> Vec<&'a Part> {
        let query = self.filter.to_lowercase();
        r.parts
            .iter()
            .filter(|p| {
                p.title.to_lowercase().contains(&query) || p.bv.to_lowercase().contains(&query)
            })
            .collect()
    }
    pub fn mark(&mut self, r: &Report, key: char) {
        let ids: Vec<_> = self.visible(r).iter().map(|p| p.key()).collect();
        match key {
            ' ' => {
                if let Some(k) = ids.get(self.cursor) {
                    if !self.selected.remove(k) {
                        self.selected.insert(k.clone());
                    }
                }
            }
            'a' => self.selected.extend(ids),
            'i' => {
                for k in ids {
                    if !self.selected.remove(&k) {
                        self.selected.insert(k);
                    }
                }
            }
            _ => {}
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    List,
    Plan,
    Queue,
    Issues,
}
enum Job {
    Scan(Report),
    ScanEnd(Result<Report>),
    Probe(String, Result<Tracks>),
    ProbeEnd,
    Progress(usize, String),
    End(usize, Result<Vec<PathBuf>>),
}
#[derive(Clone, PartialEq)]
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
struct App {
    b: Browser,
    r: Report,
    tab: Tab,
    filtering: bool,
    detail: Option<u16>,
    idx: usize,
    note: String,
    owner: String,
    out: PathBuf,
    scanning: bool,
    probing: bool,
    pre: Vec<String>,
    tracks: HashMap<String, Tracks>,
    choices: HashMap<String, Choice>,
    errors: HashMap<String, String>,
    queue: Vec<Entry>,
    scan_stop: Cancel,
    probe_stop: Cancel,
    workers: Vec<JoinHandle<()>>,
    exit: bool,
}
impl App {
    fn new(owner: String, out: PathBuf) -> Self {
        Self {
            owner,
            out,
            b: Browser::default(),
            r: Report::default(),
            tab: Tab::List,
            filtering: false,
            detail: None,
            idx: 0,
            note: "正在读取普通投稿索引…".into(),
            scanning: true,
            probing: false,
            pre: vec![],
            tracks: HashMap::new(),
            choices: HashMap::new(),
            errors: HashMap::new(),
            queue: vec![],
            scan_stop: Cancel::default(),
            probe_stop: Cancel::default(),
            workers: vec![],
            exit: false,
        }
    }
    fn cur(&self) -> Option<String> {
        self.pre.get(self.idx).cloned()
    }
    fn chosen(&self, k: &str) -> String {
        if let Some(e) = self.errors.get(k) {
            return e.clone();
        }
        if let (Some(t), Some(c)) = (self.tracks.get(k), self.choices.get(k)) {
            let fmt = |tr: &Track| format!("{} {} {}", tr.q.id, tr.q.codec, tr.desc);
            return match c.select(t) {
                Ok((v, a)) => format!(
                    "{} | {} | {}",
                    c.mode.label(),
                    v.map(fmt).unwrap_or_else(|| "不下载视频轨".into()),
                    a.map(fmt).unwrap_or_else(|| "不下载音轨".into())
                ),
                Err(e) => format!("{} · {e}", c.mode.label()),
            };
        }
        "等待权限和品质检查".into()
    }
    fn status(&self, k: &str) -> &str {
        match self.errors.get(k) {
            Some(s) if s.contains("无权") => "无完整播放权",
            Some(s) if s.contains("试看") => "试看/待核时长",
            Some(s) if s.contains("未登录") => "需登录",
            Some(_) => "核验失败",
            None if self.tracks.contains_key(k) => "可下载",
            _ => self.r.access.get(k).map_or("待验权", |h| h.text()),
        }
    }
    fn roster(&self) -> Vec<String> {
        self.b
            .visible(&self.r)
            .into_iter()
            .map(|p| {
                let k = p.key();
                let status = self.status(&k);
                let date = chrono::DateTime::from_timestamp(p.date, 0)
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "?".into());
                format!(
                    "[{}] {} {:02}:{:02} {} {} · {}",
                    if self.b.selected.contains(&k) {
                        "✓"
                    } else {
                        " "
                    },
                    date,
                    p.seconds / 60,
                    p.seconds % 60,
                    status,
                    p.title,
                    p.bv
                )
            })
            .collect()
    }
    fn render(&self, f: &mut Frame<'_>) {
        let a = f.area();
        let zones = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(if a.height < 12 { 2 } else { 3 }),
                Constraint::Min(1),
                Constraint::Length(if a.height < 12 { 2 } else { 4 }),
            ])
            .split(a);
        let heading = format!(
            "充电投稿 | {} | {}\n{}",
            self.owner,
            if self.scanning { "扫描中" } else { "就绪" },
            self.r.summary()
        );
        f.render_widget(
            Paragraph::new(heading)
                .style(Style::default().fg(Color::Cyan))
                .wrap(Wrap { trim: false }),
            zones[0],
        );
        let (title,mut rows,cur,help)=match self.tab {
            Tab::List=>("1 投稿",self.roster(),self.b.cursor,format!("空格 多选 · a 全选 · i 反选 · / 搜索 · Enter 验权/选品质 · x 停止扫描 | 已选 {} 搜索：{}",self.b.selected.len(),self.b.filter)),
            Tab::Plan=>("2 品质确认",self.pre.iter().map(|k|{
                let name=self.r.parts.iter().find(|p|p.key()==*k).map(|p|p.title.chars().take(9).collect::<String>()).unwrap_or_default();
                format!("{name} | {}",self.chosen(k))
            }).collect(),self.idx,"m 模式 · v 画质/编码 · o 音质 · b 设本批默认 · ? 所有轨道 · Enter 入队".into()),
            Tab::Queue=>("3 下载队列",self.queue.iter().map(|j|format!("{} | {} · {}",j.msg,j.p.title,j.c.mode.label())).collect(),self.idx,"x 取消当前行 · r 重试失败/已取消行".into()),
            Tab::Issues=>("4 发现异常",self.r.warnings.clone(),self.idx,"保留此前结果；限制、分类未知或详情缺失不等于没有投稿。".into())
        };
        if let Some(scroll) = self.detail {
            let mut detail = match self.tab {
                Tab::List => self
                    .b
                    .visible(&self.r)
                    .get(self.b.cursor)
                    .map(|p| {
                        format!(
                            "{}\n{} / P{} · {} 秒\n{} · 来源：{}",
                            p.title,
                            p.bv,
                            p.n,
                            p.seconds,
                            self.status(&p.key()),
                            self.r.source_text(&p.bv)
                        )
                    })
                    .unwrap_or_default(),
                Tab::Plan => self
                    .cur()
                    .map(|k| {
                        let mut s = format!("当前：{}\n", self.chosen(&k));
                        if let Some(t) = self.tracks.get(&k) {
                            for (kind, tracks) in [("画质", &t.video), ("音质", &t.audio)] {
                                for tr in tracks {
                                    s.push_str(&format!(
                                        "{kind} {} | {} | {}\n",
                                        tr.q.id, tr.q.codec, tr.desc
                                    ));
                                }
                            }
                        }
                        s
                    })
                    .unwrap_or_default(),
                _ => rows.get(cur).cloned().unwrap_or_default(),
            };
            detail.push_str(&format!(
                "\n{}\n\n{}\n1 投稿  2 品质  3 队列  4 异常\n按 ? 或 Esc 返回；↑↓ 滚动。",
                self.r.summary(),
                help
            ));
            f.render_widget(
                Paragraph::new(detail)
                    .block(Block::default().borders(Borders::ALL).title("详情 / 帮助"))
                    .wrap(Wrap { trim: false })
                    .scroll((scroll, 0)),
                a,
            );
            return;
        }
        if a.width < 64 && self.tab == Tab::List {
            rows = self
                .b
                .visible(&self.r)
                .iter()
                .map(|p| {
                    format!(
                        "[{}] P{} {}",
                        if self.b.selected.contains(&p.key()) {
                            "✓"
                        } else {
                            " "
                        },
                        p.n,
                        p.title
                    )
                })
                .collect();
        }
        if rows.is_empty() {
            rows.push(
                match self.tab {
                    Tab::List if self.scanning => "正在发现已确认的充电分 P…",
                    Tab::List if !self.b.filter.is_empty() => "当前筛选无匹配",
                    Tab::List
                        if self.r.ended
                            && self.r.feed_ended
                            && self.r.feed_unknown == 0
                            && self.r.warnings.is_empty() =>
                    {
                        "本次未发现：两个可见索引已翻完，未确认充电投稿；不是完整充电目录"
                    }
                    Tab::List => {
                        "本次未发现已确认条目；扫描未覆盖全部或有待核实项，不能断言没有充电投稿"
                    }
                    Tab::Queue => "队列为空",
                    Tab::Issues => "没有具体异常；普通投稿索引仍不保证充电目录完整",
                    _ => "在投稿页用空格选择，然后 Enter",
                }
                .into(),
            )
        }
        let mut st = ListState::default().with_selected(Some(cur.min(rows.len() - 1)));
        f.render_stateful_widget(
            List::new(rows.into_iter().map(ListItem::new))
                .block(Block::default().borders(Borders::ALL).title(title))
                .highlight_style(
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("› "),
            zones[1],
            &mut st,
        );
        f.render_widget(
            Paragraph::new(format!(
                "{}\n{}\n{}",
                if self.filtering {
                    "输入筛选词 · Enter 完成 · Esc 清空"
                } else {
                    "1 投稿  2 品质  3 队列  4 异常  ↑↓ 移动  ? 详情  q 退出"
                },
                help,
                self.note
            ))
            .wrap(Wrap { trim: false }),
            zones[2],
        );
    }
    fn prepare(&mut self, api: &Api, tx: &Sender<Job>) {
        if self.probing {
            return;
        }
        self.pre = self
            .r
            .parts
            .iter()
            .map(Part::key)
            .filter(|k| self.b.selected.contains(k))
            .collect();
        if self.pre.is_empty() {
            self.note = "请先选择至少一个分 P".into();
            return;
        }
        let parts: Vec<_> = self
            .r
            .parts
            .iter()
            .filter(|p| self.b.selected.contains(&p.key()))
            .cloned()
            .collect();
        self.probing = true;
        self.idx = 0;
        self.tab = Tab::Plan;
        self.note = "正在按账号逐条核验；不可用项不影响其余条目".into();
        let api = api.clone();
        let tx = tx.clone();
        let stop = self.probe_stop.clone();
        self.workers.push(thread::spawn(move || {
            for p in parts {
                if stop.check().is_err() {
                    break;
                }
                let result = api.tracks(&p).map(|mut t| {
                    for v in t.audio.iter_mut().chain(t.video.iter_mut()) {
                        v.url.clear()
                    }
                    t
                });
                if tx.send(Job::Probe(p.key(), result)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Job::ProbeEnd);
        }));
    }
    fn key(&mut self, k: K, api: &Api, tx: &Sender<Job>) {
        if let Some(y) = self.detail {
            match k {
                K::Esc | K::Char('?') => self.detail = None,
                K::Down => self.detail = Some(y.saturating_add(1)),
                K::Up => self.detail = Some(y.saturating_sub(1)),
                K::Char('q') => self.exit = true,
                _ => {}
            }
            return;
        }
        if !self.filtering && k == K::Char('?') {
            self.detail = Some(0);
            return;
        }
        if self.filtering {
            match k {
                K::Esc => {
                    self.b.filter.clear();
                    self.filtering = false
                }
                K::Enter => self.filtering = false,
                K::Char(c) => self.b.filter.push(c),
                K::Backspace => {
                    self.b.filter.pop();
                }
                _ => {}
            }
            self.b.cursor = 0;
            return;
        }
        if let K::Char(c @ '1'..='4') = k {
            self.tab = match c {
                '1' => Tab::List,
                '2' => Tab::Plan,
                '3' => Tab::Queue,
                _ => Tab::Issues,
            };
            self.idx = 0;
            return;
        }
        if matches!(k, K::Up | K::Down) {
            let (cursor, len) = if self.tab == Tab::List {
                let n = self.b.visible(&self.r).len();
                (&mut self.b.cursor, n)
            } else {
                (
                    &mut self.idx,
                    match self.tab {
                        Tab::Plan => self.pre.len(),
                        Tab::Queue => self.queue.len(),
                        _ => self.r.warnings.len(),
                    },
                )
            };
            *cursor = if k == K::Up {
                cursor.saturating_sub(1)
            } else {
                (*cursor + 1).min(len.saturating_sub(1))
            };
            return;
        }
        if k == K::Char('q') {
            self.exit = true;
            return;
        }
        match self.tab {
            Tab::List => match k {
                K::Char(c @ (' ' | 'a' | 'i')) => self.b.mark(&self.r, c),
                K::Char('/') => self.filtering = true,
                K::Char('x') => self.scan_stop.stop(),
                K::Enter => self.prepare(api, tx),
                _ => {}
            },
            Tab::Plan => {
                if self.probing {
                    self.note = "正在核验，请稍候".into();
                    return;
                }
                if k == K::Enter {
                    let mut rejected = 0;
                    let mut enqueued = 0;
                    for key in &self.pre {
                        let Some((t, c)) = self.tracks.get(key).zip(self.choices.get(key)) else {
                            rejected += 1;
                            continue;
                        };
                        if c.select(t).is_err() {
                            rejected += 1;
                            continue;
                        }
                        if let Some(p) = self.r.parts.iter().find(|p| p.key() == *key) {
                            self.queue.push(Entry {
                                p: p.clone(),
                                c: c.clone(),
                                state: State::Waiting,
                                msg: "等待".into(),
                                stop: Cancel::default(),
                            });
                            enqueued += 1
                        }
                    }
                    self.note = format!("已入队 {enqueued}，未入队 {rejected}（回品质页查看原因）");
                    self.idx = 0;
                    if enqueued > 0 {
                        self.tab = Tab::Queue
                    }
                    return;
                }
                let Some(key) = self.cur() else { return };
                let Some((t, c)) = self.tracks.get(&key).zip(self.choices.get_mut(&key)) else {
                    return;
                };
                match k {
                    K::Char('m') => c.mode = c.mode.next(),
                    K::Char('v') if c.mode != crate::Mode::Audio && !t.video.is_empty() => {
                        let i = t
                            .video
                            .iter()
                            .position(|x| Some(&x.q) == c.video.as_ref())
                            .map_or(0, |i| (i + 1) % t.video.len());
                        c.video = Some(t.video[i].q.clone())
                    }
                    K::Char('o') if c.mode != crate::Mode::Video && !t.audio.is_empty() => {
                        let i = t
                            .audio
                            .iter()
                            .position(|x| Some(&x.q) == c.audio.as_ref())
                            .map_or(0, |i| (i + 1) % t.audio.len());
                        c.audio = Some(t.audio[i].q.clone())
                    }
                    K::Char('b') => {
                        let c = c.clone();
                        for key in &self.pre {
                            if self.tracks.contains_key(key) {
                                self.choices.insert(key.clone(), c.clone());
                            }
                        }
                        self.note = "已设置本批默认；不匹配的品质会提示并拒绝入队".into()
                    }
                    _ => {}
                }
            }
            Tab::Queue => {
                if let Some(j) = self.queue.get_mut(self.idx) {
                    match k {
                        K::Char('x') if j.state == State::Waiting => {
                            j.state = State::Cancelled;
                            j.msg = "已取消".into()
                        }
                        K::Char('x') if j.state == State::Running => {
                            j.stop.stop();
                            j.msg = "正在取消".into()
                        }
                        K::Char('r') if matches!(j.state, State::Failed | State::Cancelled) => {
                            j.state = State::Waiting;
                            j.stop = Cancel::default();
                            j.msg = "等待重试".into()
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    fn tick(&mut self, api: &Api, tx: &Sender<Job>, rx: &Receiver<Job>) {
        for msg in rx.try_iter() {
            match msg {
                Job::Scan(r) => self.r = r,
                Job::ScanEnd(r) => {
                    self.scanning = false;
                    match r {
                        Ok(r) => {
                            self.r = r;
                            self.note = self.r.summary()
                        }
                        Err(e) => {
                            self.r.warnings.push(e.to_string());
                            self.note = format!("扫描停止，已发现结果保留：{e}")
                        }
                    }
                }
                Job::Probe(k, res) => {
                    self.errors.remove(&k);
                    self.tracks.remove(&k);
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
                Job::ProbeEnd => {
                    self.probing = false;
                    self.note = "逐条检查所选品质，再按 Enter。服务端没有的档位绝不替换。".into()
                }
                Job::Progress(i, m) => self.queue[i].msg = m,
                Job::End(i, r) => {
                    let j = &mut self.queue[i];
                    match r {
                        Ok(paths) => {
                            j.state = State::Done;
                            j.msg = format!(
                                "完成：{}",
                                paths
                                    .iter()
                                    .filter_map(|p| p.file_name()?.to_str())
                                    .collect::<Vec<_>>()
                                    .join("、")
                            )
                        }
                        Err(e) => {
                            j.state = if j.stop.check().is_err() {
                                State::Cancelled
                            } else {
                                State::Failed
                            };
                            j.msg = format!("未完成：{e}")
                        }
                    }
                }
            }
        }
        self.workers.retain(|h| !h.is_finished());
        if !self.queue.iter().any(|j| j.state == State::Running) {
            if let Some((i, j)) = self
                .queue
                .iter_mut()
                .enumerate()
                .find(|(_, j)| j.state == State::Waiting)
            {
                j.state = State::Running;
                let (p, c, stop) = (j.p.clone(), j.c.clone(), j.stop.clone());
                let out = self.out.clone();
                let api = api.clone();
                let tx = tx.clone();
                self.workers.push(thread::spawn(move || {
                    let r = download(&api, &p, &c, &out, &stop, |m| {
                        let _ = tx.send(Job::Progress(i, m));
                    });
                    let _ = tx.send(Job::End(i, r));
                }));
            }
        }
    }
}
impl Drop for App {
    fn drop(&mut self) {
        self.scan_stop.stop();
        self.probe_stop.stop();
        for j in &self.queue {
            j.stop.stop()
        }
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, crossterm::cursor::Show);
    }
}
pub fn run(api: Api, source: Source, out: PathBuf) -> Result<()> {
    let mut app = App::new(
        format!("{} (UID {})", clean(&source.owner.name), source.owner.uid),
        out,
    );
    enable_raw_mode()?;
    let _guard = Guard;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    term.clear()?;
    let (tx, rx) = channel();
    let s = app.scan_stop.clone();
    let a = api.clone();
    let t = tx.clone();
    app.workers.push(thread::spawn(move || {
        let mut last = None;
        let r = discover(&a, source, &s, |r| {
            if last.is_none_or(|i: Instant| i.elapsed() >= Duration::from_millis(150)) {
                let _ = t.send(Job::Scan(r.clone()));
                last = Some(Instant::now());
            }
        });
        let _ = t.send(Job::ScanEnd(r));
    }));
    while !app.exit {
        app.tick(&api, &tx, &rx);
        term.draw(|f| app.render(f))?;
        if event::poll(Duration::from_millis(90))? {
            match event::read()? {
                Event::Key(e) if e.kind == KeyEventKind::Press => {
                    if e.modifiers == KeyModifiers::CONTROL && e.code == K::Char('c') {
                        app.exit = true
                    } else {
                        app.key(e.code, &api, &tx)
                    }
                }
                Event::Paste(s) if app.filtering => {
                    app.b.filter.push_str(&clean(&s));
                    app.b.cursor = 0
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    fn part(cid: u64, title: &str) -> Part {
        Part {
            bv: "BV1aaaaaaaaa".into(),
            aid: 1,
            cid,
            n: cid,
            title: title.into(),
            seconds: 60,
            date: 1700000000,
        }
    }
    fn screen(app: &App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.render(f)).unwrap();
        let buffer = t.backend().buffer();
        let mut out = String::new();
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let text = buffer[(x, y)].symbol();
                out.push_str(text);
                x += ratatui::text::Span::raw(text).width().max(1) as u16;
            }
            out.push('\n');
        }
        out
    }
    #[test]
    fn narrow_chinese_and_filtered_multi_use_stable_ids() {
        let mut app = App::new("中文名字".into(), ".".into());
        app.r.parts = vec![
            part(1, "甲：非常长的中文标题".repeat(8).as_str()),
            part(2, "乙：另外一条超长标题"),
            part(3, "乙：同稿另一分P"),
        ];
        app.b.mark(&app.r, ' ');
        app.b.filter = "乙".into();
        app.b.cursor = 1;
        app.b.mark(&app.r, ' ');
        assert_eq!(
            app.b.selected,
            HashSet::from([app.r.parts[0].key(), app.r.parts[2].key()])
        );
        let s = screen(&app, 32, 12);
        assert!(s.contains("另外一条") && s.contains("✓") && !s.contains("甲："));
        app.b.mark(&app.r, 'i');
        assert!(
            app.b.selected.contains(&app.r.parts[0].key())
                && app.b.selected.contains(&app.r.parts[1].key())
        );
        assert!(!app.b.selected.contains(&app.r.parts[2].key()));
        app.b.filter.clear();
        app.b.cursor = 0;
        app.detail = Some(0);
        let s = screen(&app, 30, 16);
        assert!(s.contains("详情") && s.contains("非常长"));
    }
    #[test]
    fn report_never_promises_all_even_without_errors() {
        let r = Report {
            ended: true,
            ..Report::default()
        };
        assert!(r.summary().contains("不是充电总目录"));
        assert!(r.summary().contains("结果可能不全"));
        let mut app = App::new("".into(), ".".into());
        app.scanning = false;
        assert!(screen(&app, 84, 12).contains("本次未发现"));
    }
}
