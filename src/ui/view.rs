//! Bounded rendering: clip by grapheme display cells, not bytes, and build at
//! most one screenful of rows. Labels and markers carry meaning without color.
use super::*;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph, Wrap},
};
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy)]
pub(super) struct Palette {
    base: Style,
    panel: Style,
    text: Style,
    muted: Style,
    line: Style,
    accent: Style,
    ok: Style,
    warn: Style,
    fail: Style,
    brand: Style,
    focus: Style,
}
fn bold(style: Style) -> Style {
    style.add_modifier(Modifier::BOLD)
}
impl Palette {
    pub fn detect() -> Self {
        let term = std::env::var("TERM").unwrap_or_default();
        let mono = term == "dumb" || std::env::var_os("NO_COLOR").is_some_and(|s| !s.is_empty());
        let rich = term.contains("256color") || std::env::var_os("COLORTERM").is_some();
        let color = |id, ansi| {
            if mono {
                Color::Reset
            } else if rich {
                Color::Indexed(id)
            } else {
                ansi
            }
        };
        let fg = |n, c| Style::default().fg(color(n, c));
        let base = fg(253, Color::White).bg(color(233, Color::Reset));
        let panel = fg(253, Color::White).bg(color(235, Color::Reset));
        let accent = bold(fg(80, Color::Cyan));
        let (brand, focus) = if mono {
            let reverse = bold(Style::default().add_modifier(Modifier::REVERSED));
            (reverse, reverse)
        } else {
            (
                bold(fg(233, Color::Black).bg(color(80, Color::Cyan))),
                bold(fg(231, Color::White).bg(color(24, Color::Blue))),
            )
        };
        Self {
            base,
            panel,
            text: fg(255, Color::White),
            muted: fg(248, Color::Gray),
            line: fg(242, Color::DarkGray),
            accent,
            ok: fg(109, Color::Cyan),
            warn: fg(222, Color::Yellow),
            fail: fg(210, Color::Red),
            brand,
            focus,
        }
    }
}
fn at(a: Rect, y: u16) -> Rect {
    Rect::new(a.x, a.y.saturating_add(y), a.width, 1)
}
fn inset(mut a: Rect, n: u16) -> Rect {
    let n = n.min(a.width / 2);
    a.x += n;
    a.width -= 2 * n;
    a
}
fn paint<'a>(f: &mut Frame<'_>, a: Rect, line: impl Into<Line<'a>>) {
    if a.width != 0 && a.height != 0 {
        f.render_widget(Paragraph::new(line.into()), a);
    }
}
fn clip(s: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    if s.width() <= n {
        return s.to_owned();
    }
    let mut len = 0;
    let mut end = 0;
    for (i, g) in s.grapheme_indices(true) {
        let cells = g.width();
        if len + cells >= n {
            break;
        }
        end = i + g.len();
        len += cells;
    }
    format!("{}…", &s[..end])
}
fn suffix(s: &str, n: usize) -> String {
    if n < 2 {
        return String::new();
    }
    if s.width() <= n {
        return s.into();
    }
    let mut used = 1;
    let mut start = s.len();
    for (i, g) in s.grapheme_indices(true).rev() {
        if used + g.width() > n {
            break;
        }
        start = i;
        used += g.width();
    }
    format!("…{}", &s[start..])
}
fn fit(s: &str, n: usize) -> String {
    let mut out = clip(s, n);
    out.push_str(&" ".repeat(n.saturating_sub(out.width())));
    out
}
fn frame<'a>(title: impl Into<Line<'a>>, p: &Palette) -> Block<'a> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .style(p.panel)
        .border_style(p.line)
        .title(title)
}
fn title(s: &str, p: &Palette) -> Line<'static> {
    Line::from(Span::styled(format!(" {s} "), p.accent))
}
fn dimensions(a: Rect) -> (u16, u16) {
    if a.height >= 16 {
        (4, 3)
    } else if a.height >= 10 {
        (3, 3)
    } else {
        (2, 2)
    }
}
pub(super) fn page_size(a: Rect) -> usize {
    let (head, foot) = dimensions(a);
    usize::from(a.height.saturating_sub(head + foot + 2).max(1))
}
pub(super) fn input(f: &mut Frame<'_>, p: &Palette, text: &str, notice: &str) {
    let a = f.area();
    f.render_widget(Block::new().style(p.base), a);
    if a.height < 6 || a.width < 22 {
        paint(f, at(a, 0), Span::styled("分享文本：", p.accent));
        if a.height >= 2 {
            paint(f, at(a, 1), suffix(text, a.width as usize));
        }
        return;
    }
    let w = a.width.saturating_sub(2).min(86);
    let h = a.height.min(14);
    let panel = Rect::new((a.width - w) / 2, (a.height - h) / 2, w, h);
    let area = inset(panel, 1);
    paint(
        f,
        at(area, 0),
        Line::from(vec![
            Span::styled(" BILI ", p.brand),
            Span::styled("  充电投稿", bold(p.text)),
            Span::styled(
                if w >= 50 {
                    "   /   01 输入  ›  02 确认作者  ›  03 选分 P"
                } else {
                    "  /  输入"
                },
                p.muted,
            ),
        ]),
    );
    let high = h >= 11;
    let y = if high { 4 } else { 1 };
    if high {
        paint(
            f,
            at(area, 2),
            Span::styled(
                if w >= 46 {
                    "输入 UP 主空间、视频链接或 App 分享文本："
                } else {
                    "空间、视频或分享文本："
                },
                bold(p.text),
            ),
        );
    }
    let entry = Rect::new(panel.x, panel.y + y, w, 3);
    let block = frame(
        title(
            if high {
                "链接 / BV / av"
            } else {
                "分享文本："
            },
            p,
        ),
        p,
    );
    let inner = inset(block.inner(entry), 1);
    f.render_widget(block, entry);
    let value = if text.is_empty() {
        clip("https://space.bilibili.com/…", inner.width as usize)
    } else {
        suffix(text, inner.width.saturating_sub(1) as usize)
    };
    paint(
        f,
        inner,
        Span::styled(value, if text.is_empty() { p.muted } else { p.text }),
    );
    if !text.is_empty() {
        let x = inner.x + suffix(text, inner.width.saturating_sub(1) as usize).width() as u16;
        if x < inner.right() {
            f.set_cursor_position((x, inner.y));
        }
    }
    if high && h >= 12 {
        paint(
            f,
            at(area, y + 4),
            Span::styled(
                if notice.is_empty() {
                    "支持整段粘贴、b23.tv、bili2233.cn 与手机空间链接"
                } else {
                    notice
                },
                if notice.is_empty() { p.muted } else { p.warn },
            ),
        );
        if w >= 48 && h >= 13 {
            paint(
                f,
                at(area, y + 5),
                Span::styled(
                    "先确认昵称与 UID，再扫描。仅保存已获完整播放权的分 P。",
                    p.muted,
                ),
            );
        }
    } else if !notice.is_empty() {
        paint(f, at(area, h - 2), Span::styled(notice, p.warn));
    }
    paint(
        f,
        at(area, h - 1),
        Line::from(vec![
            Span::styled(" Enter ", p.brand),
            Span::styled(
                if w >= 42 {
                    " 识别作者    Ctrl+U 清空    Esc 退出"
                } else {
                    " 识别  Esc 退出"
                },
                p.text,
            ),
        ]),
    );
}
// Use the same wrapped slices for scrolling and painting, including wide CJK and emoji.
fn fold_detail(text: &str, width: usize) -> Vec<Line<'_>> {
    let mut out = vec![];
    for line in text.lines() {
        let (mut start, mut used) = (0, 0);
        for (pos, grid) in line.grapheme_indices(true) {
            let size = grid.width();
            if used != 0 && used + size > width {
                out.push(Line::from(&line[start..pos]));
                start = pos;
                used = 0;
            }
            used += size;
        }
        out.push(Line::from(&line[start..]));
    }
    out
}
fn clock(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}
fn row_title(part: &Part) -> String {
    let marker = format!(" · P{} ", part.n);
    if let Some((base, name)) = part.title.rsplit_once(&marker) {
        if !name.trim().is_empty() {
            return format!("{name}  /  {base}");
        }
    }
    part.title.clone()
}
fn mode(m: Mode) -> &'static str {
    match m {
        Mode::Both => "双轨 + MP3",
        Mode::Audio => "仅音频",
        Mode::Video => "仅视频",
    }
}
impl App {
    fn incomplete(&self) -> bool {
        !self.r.ended
            || !self.r.feed_ended
            || self.r.feed_unknown > 0
            || !self.r.warnings.is_empty()
    }
    fn heading(&self, f: &mut Frame<'_>, a: Rect, head: u16) {
        let p = &self.colors;
        let wide = a.width >= 72;
        let (state, tone) = if self.scanning {
            ("扫描中", p.warn)
        } else if self.incomplete() {
            ("部分就绪", p.warn)
        } else {
            ("就绪", p.accent)
        };
        let state = if a.width >= 46 {
            format!(" {state}  ·  已选 {} ", self.b.selected.len())
        } else {
            format!(" {state} ")
        };
        let brand = if a.width >= 46 { " BILI " } else { "" };
        let label = if a.width >= 32 {
            " 充电投稿 "
        } else {
            " 投稿 "
        };
        let size = (a.width as usize).saturating_sub(brand.width() + label.width() + state.width());
        let owner = if wide {
            format!(" / {}", self.owner)
        } else {
            self.owner
                .split(" (UID ")
                .next()
                .unwrap_or(&self.owner)
                .to_string()
        };
        paint(
            f,
            at(a, 0),
            Line::from(vec![
                Span::styled(brand, p.brand),
                Span::styled(label, bold(p.text)),
                Span::styled(fit(&owner, size), p.muted),
                Span::styled(state, bold(tone)),
            ]),
        );
        let mut tabs = vec![];
        for (i, name) in ["投稿", "品质", "队列", "异常"].iter().enumerate() {
            let item = if a.width >= 62 {
                format!("  {}  {name}  ", i + 1)
            } else if a.width >= 31 {
                format!(" {}{name} ", i + 1)
            } else {
                format!(" {} ", i + 1)
            };
            tabs.push(Span::styled(
                item,
                if i == self.tab as usize {
                    p.focus
                } else {
                    p.muted
                },
            ));
        }
        if wide {
            let extra = format!(
                "    队列 {}    待核实 {}",
                self.queue.len(),
                self.r.warnings.len() + self.r.feed_unknown
            );
            if extra.width() + 44 <= usize::from(a.width) {
                tabs.push(Span::styled(extra, p.muted));
            }
        }
        paint(f, at(a, 1), Line::from(tabs));
        if head >= 3 {
            let line = match self.tab {
                Tab::Queue if a.width < 55 => format!(
                    "等待{} 运行{} 成功{} 失败{} 取消{}",
                    self.stats.waiting,
                    usize::from(self.running.is_some()),
                    self.stats.done,
                    self.stats.failed,
                    self.stats.cancelled
                ),
                Tab::Queue => format!(
                    "等待 {}   进行中 {}   成功 {}   失败 {}   取消 {}",
                    self.stats.waiting,
                    usize::from(self.running.is_some()),
                    self.stats.done,
                    self.stats.failed,
                    self.stats.cancelled
                ),
                Tab::Plan => format!(
                    "已核验 {} / {}   ·   ? 查看当前分 P 的全部档位",
                    self.probed,
                    self.pre.len()
                ),
                _ if a.width >= 108 => self.r.summary(),
                _ if a.width >= 58 && !self.scanning => format!(
                    "{} 个分 P   ·   投稿 {} 页   ·   动态 {} 页   ·   结果可能不全",
                    self.r.parts.len(),
                    self.r.pages,
                    self.r.feed_pages
                ),
                _ if self.scanning => format!(
                    "扫描中 · 投稿 {} 页 · 动态 {} 页 · 可见 {} P",
                    self.r.pages,
                    self.r.feed_pages,
                    self.r.parts.len()
                ),
                _ => format!(
                    "{} P · 已选 {} · {}",
                    self.r.parts.len(),
                    self.b.selected.len(),
                    if self.incomplete() {
                        "结果可能不全"
                    } else {
                        "仅可见索引"
                    }
                ),
            };
            let meter = if self.tab == Tab::Queue && a.width >= 84 && !self.queue.is_empty() {
                let sent = self.stats.done + self.stats.cancelled + self.stats.failed;
                let n = 16 * sent / self.queue.len();
                format!(
                    "{}{}  {sent}/{}   ",
                    "━".repeat(n),
                    "·".repeat(16 - n),
                    self.queue.len()
                )
            } else {
                String::new()
            };
            paint(
                f,
                at(inset(a, 1), 2),
                Line::from(vec![
                    Span::styled(meter, p.accent),
                    Span::styled(clip(&line, a.width.saturating_sub(2) as usize), p.muted),
                ]),
            );
        }
        if head >= 4 {
            let text = match self.tab {
                Tab::List if self.filtering || !self.b.filter.is_empty() => {
                    format!("/ {}   ·  匹配 {} 个分 P", self.b.filter, self.index.len())
                }
                Tab::List if self.scanning => {
                    "正在核实每个分 P 的充电标记与来源，已发现的条目可先选择".into()
                }
                Tab::List => {
                    let body_height = a.height.saturating_sub(head + dimensions(a).1);
                    let pane = if a.width >= 110 && body_height >= 10 && self.len() > 0 {
                        (a.width / 3).clamp(32, 48) + 1
                    } else {
                        0
                    };
                    let width = (a.width - pane - 2) as usize;
                    let mut labels = "  选  分 P ".to_string();
                    if width >= 60 {
                        labels += &fit("播放状态", 16);
                        labels += &fit("时长", 10);
                    }
                    if width >= 103 {
                        labels += &fit("投稿日期", 12);
                    }
                    labels + "投稿标题"
                }
                Tab::Plan => "  输出模式     可用轨道 / 投稿标题".into(),
                Tab::Queue => "  状态  当前步骤 / 产物".into(),
                Tab::Issues => "  索引中断、未确认的投稿与授权状态".into(),
            };
            paint(
                f,
                at(inset(a, 1), 3),
                Span::styled(text, if self.filtering { p.accent } else { p.muted }),
            );
        }
    }
    fn hints(&self, width: u16) -> &'static str {
        if self.filtering {
            return if width >= 48 {
                "输入筛选词 · Enter 确定 · Esc 清空 · Ctrl+C 退出"
            } else {
                "Enter 确定 · Esc 清空"
            };
        }
        let narrow = width < 58;
        match self.tab {
            Tab::List if narrow => "空格选择 /搜索 Enter核验",
            Tab::List if self.scanning => {
                "空格 选择   a 全选   i 反选   / 搜索   Enter 核验   x 停止"
            }
            Tab::List => "空格 选择   a 全选   i 反选   / 搜索   Enter 核验   r 重扫",
            Tab::Plan if self.probing => "x 取消核验 · 未核验的分 P 不会入队",
            Tab::Plan if narrow => "m 模式 v 画质 o 音质 Enter 入队",
            Tab::Plan => {
                "m 模式   v 画质/编码   c 同档编码   o 音质   b 应用整批   Enter 入队   r 重新核验"
            }
            Tab::Queue if narrow => "x 取消   r 重试   ? 结果",
            Tab::Queue => "x 取消当前行   r 重试失败或已取消项   ? 查看所选品质和结果",
            Tab::Issues => "r 重新扫描   ? 查看完整原因   Esc 返回投稿",
        }
    }
    fn footer(&self, f: &mut Frame<'_>, a: Rect, foot: u16) {
        let p = &self.colors;
        let a = inset(a, 1);
        let y = a.height - foot;
        let msg = if self.filtering {
            format!(
                "/ {}▏",
                suffix(&self.b.filter, a.width.saturating_sub(4) as usize)
            )
        } else if self.tab == Tab::List && self.note.is_empty() {
            if !self.b.filter.is_empty() {
                format!(
                    "筛选「{}」 · 匹配 {} · Esc 清空，选择保留",
                    self.b.filter,
                    self.index.len()
                )
            } else if let Some(row) = self.index.row(self.b.cursor) {
                let part = &self.r.parts[row.position];
                if a.width < 54 {
                    format!(
                        "{} · {} · r 重扫",
                        self.status(&row.key),
                        clock(part.seconds)
                    )
                } else {
                    format!(
                        "{} · P{} · {} · {} · 来源：{}",
                        part.bv,
                        part.n,
                        row.date,
                        clock(part.seconds),
                        self.r.source_text(&part.bv)
                    )
                }
            } else {
                "r 重新扫描 · 4 查看异常".into()
            }
        } else {
            self.note.clone()
        };
        paint(
            f,
            at(a, y),
            Span::styled(
                clip(&msg, a.width as usize),
                if self.filtering {
                    p.accent
                } else if self.note.is_empty() {
                    p.muted
                } else {
                    p.warn
                },
            ),
        );
        paint(
            f,
            at(a, y + 1),
            Span::styled(self.hints(a.width), bold(p.text)),
        );
        if foot >= 3 {
            let shortcuts = if a.width < 44 {
                "1-4 切页  ? 详情  q 退出"
            } else if a.width < 72 {
                "↑↓ 移动   1-4 切页   ? 详情   q 退出"
            } else {
                "↑↓ / j k 移动   PgUp/Dn 翻页   Home/End 跳转   1-4 切页   ? 详情   q 退出"
            };
            paint(f, at(a, y + 2), Span::styled(shortcuts, p.muted));
        }
    }
    fn empty(&self) -> &'static str {
        match self.tab {
            Tab::List if !self.b.filter.is_empty() => "当前筛选无匹配 · Esc 清空筛选，已选项保留",
            Tab::List if self.scanning => "正在发现已确认的充电分 P…",
            Tab::List if self.incomplete() => {
                "本次未发现已确认条目 · 范围不全或有待核实项，按 4 查看原因"
            }
            Tab::List => "本次未发现充电投稿 · 两个可见索引不等于完整目录",
            Tab::Queue => "队列为空 · 在品质页按 Enter 入队",
            Tab::Issues if self.r.feed_unknown > 0 => "存在无可验证 BV 的动态卡片，不能推断播放权",
            Tab::Issues => "没有具体异常 · 可见索引不保证充电目录完整",
            Tab::Plan => "在投稿页用空格选择，然后按 Enter 核验品质",
        }
    }
    fn row(&self, i: usize, width: usize, active: bool) -> Line<'static> {
        let p = &self.colors;
        let mut cells = vec![Span::styled(
            if active { "› " } else { "  " },
            if active { p.focus } else { p.muted },
        )];
        let mut left = width.saturating_sub(2);
        let mut add = |s: String, style: Style| {
            let s = clip(&s, left);
            left = left.saturating_sub(s.width());
            cells.push(Span::styled(s, if active { p.focus } else { style }));
        };
        match self.tab {
            Tab::List => {
                let row = self.index.row(i).expect("visible index");
                let part = &self.r.parts[row.position];
                let marked = self.b.selected.contains(&row.key);
                add(
                    if marked {
                        "[✓] ".into()
                    } else {
                        "[ ] ".into()
                    },
                    if marked { p.accent } else { p.muted },
                );
                add(format!("P{:<3} ", part.n), p.muted);
                if width >= 60 {
                    let status = self.status(&row.key);
                    let tone = if status.contains("无完整") || status.contains("失败") {
                        p.fail
                    } else if status.starts_with('已') {
                        p.ok
                    } else {
                        p.warn
                    };
                    add(fit(status.split('·').next().unwrap_or(status), 16), tone);
                    add(fit(&clock(part.seconds), 10), p.muted);
                }
                if width >= 103 {
                    add(format!("{}  ", row.date), p.muted);
                }
                add(row_title(part), p.text);
            }
            Tab::Plan => {
                let k = &self.pre[i];
                if let Some(err) = self.errors.get(k) {
                    add(format!("! {err}"), p.fail);
                } else if let Some((t, c)) = self.tracks.get(k).zip(self.choices.get(k)) {
                    match c.select(t) {
                        Ok((v, a)) => {
                            add(fit(mode(c.mode), 13), p.accent);
                            if let Some(v) = v {
                                add(format!("{} {}  ", v.q.id, v.q.codec), p.text);
                            }
                            if let Some(a) = a {
                                add(format!("{} {}  ", a.q.id, a.q.codec), p.muted);
                            }
                        }
                        Err(e) => add(format!("! {e}"), p.warn),
                    }
                } else {
                    add("核验中  ".into(), p.warn);
                }
                if let Some(part) = self.plan_part(k) {
                    add(format!("  P{} {}", part.n, row_title(part)), p.text);
                }
            }
            Tab::Queue => {
                let j = &self.queue[i];
                let (state, style) = match j.state {
                    State::Waiting => ("等待", p.muted),
                    State::Running => ("进行", p.warn),
                    State::Done => ("成功", p.accent),
                    State::Failed => ("失败", p.fail),
                    State::Cancelled => ("取消", p.muted),
                };
                add(format!("{state}  "), style);
                if matches!(j.state, State::Running | State::Failed | State::Cancelled) {
                    add(format!("{}  ", j.msg), style);
                }
                let output = match j.c.mode {
                    Mode::Both => "MKV + MP3",
                    Mode::Audio => "MP3",
                    Mode::Video => "无音轨 MKV",
                };
                add(fit(output, 13), p.muted);
                add(format!("P{}  {}", j.p.n, row_title(&j.p)), p.text);
            }
            Tab::Issues => add(format!("{:02}  {}", i + 1, self.r.warnings[i]), p.warn),
        }
        Line::from(cells)
    }
    fn description(&self) -> String {
        match self.tab {
            Tab::List => self
                .index
                .row(self.b.cursor)
                .map(|row| {
                    let p = &self.r.parts[row.position];
                    format!(
                        "{}\n\n稿件标识\n{} / P{}\n\n投稿日期与时长\n{} · {}\n\n播放状态\n{}\n\n来源：{}",
                        p.title,
                        p.bv,
                        p.n,
                        row.date,
                        clock(p.seconds),
                        self.status(&row.key),
                        self.r.source_text(&p.bv)
                    )
                })
                .unwrap_or_default(),
            Tab::Plan => self
                .pre
                .get(self.idx)
                .map(|k| {
                    let mut s = self
                        .plan_part(k)
                        .map(|p| format!("{} · P{}\n{}\n\n", p.bv, p.n, p.title))
                        .unwrap_or_default();
                    s.push_str(&self.chosen(k));
                    if let Some(t) = self.tracks.get(k) {
                        let c = self.choices.get(k);
                        for (label, tracks) in [("画质", &t.video), ("音质", &t.audio)] {
                            s.push_str(&format!("\n\n{label}  /  {} 档", tracks.len()));
                            for tr in tracks {
                                let active = c.is_some_and(|c| {
                                    if label == "画质" {
                                        c.mode != Mode::Audio && c.video.as_ref() == Some(&tr.q)
                                    } else {
                                        c.mode != Mode::Video && c.audio.as_ref() == Some(&tr.q)
                                    }
                                });
                                s.push_str(&format!(
                                    "\n{} {}  {}  {}",
                                    if active { "›" } else { " " },
                                    tr.q.id,
                                    tr.q.codec,
                                    tr.desc
                                ));
                            }
                        }
                    }
                    s
                })
                .unwrap_or_default(),
            Tab::Queue => self
                .queue
                .get(self.idx)
                .map(|j| {
                    let mut s = format!(
                        "{} · P{}\n{}\n\n{}",
                        j.p.bv,
                        j.p.n,
                        j.p.title,
                        j.c.mode.label()
                    );
                    for q in [
                        (j.c.mode != Mode::Audio)
                            .then_some(j.c.video.as_ref())
                            .flatten(),
                        (j.c.mode != Mode::Video)
                            .then_some(j.c.audio.as_ref())
                            .flatten(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        s.push_str(&format!("\n{}  {}", q.id, q.codec));
                    }
                    format!(
                        "{s}\n\n{}\n\n输出根目录\n{}",
                        j.msg,
                        clean(&self.out.to_string_lossy())
                    )
                })
                .unwrap_or_default(),
            Tab::Issues => self.r.warnings.get(self.idx).cloned().unwrap_or_default(),
        }
    }
    pub(super) fn render(&self, f: &mut Frame<'_>) {
        let a = f.area();
        let p = &self.colors;
        f.render_widget(Block::new().style(p.base), a);
        if a.height < 7 || a.width < 18 {
            paint(f, at(a, 0), Span::styled("请放大终端 · q 退出", p.warn));
            return;
        }
        if let Some(scroll) = self.detail {
            let block = frame(title("详情 / 帮助", p), p);
            let area = inset(block.inner(a), 1);
            f.render_widget(block, a);
            let detail=format!("{}\n\n{}\n\n{}\n\n1 投稿  2 品质  3 队列  4 异常\n↑↓ 滚动 · Home 顶部 · ? 或 Esc 返回",self.description(),self.r.summary(),self.hints(120));
            let lines = fold_detail(&detail, area.width as usize);
            let cap = lines
                .len()
                .saturating_sub(area.height as usize)
                .min(u16::MAX as usize) as u16;
            self.detail_limit.set(cap);
            f.render_widget(
                Paragraph::new(lines)
                    .style(p.text)
                    .scroll((scroll.min(cap), 0)),
                area,
            );
            return;
        }
        let (head, foot) = dimensions(a);
        self.heading(f, a, head);
        let mut body = Rect::new(a.x, a.y + head, a.width, a.height - head - foot);
        let cur = self.current();
        let total = self.len();
        if a.width >= 110 && body.height >= 10 && total > 0 {
            let w = (a.width / 3).clamp(32, 48);
            body.width -= w + 1;
            let right = Rect::new(body.right() + 1, body.y, w, body.height);
            let label = match self.tab {
                Tab::List => "当前分 P",
                Tab::Plan => "可选轨道",
                Tab::Queue => "任务详情",
                Tab::Issues => "异常详情",
            };
            let block = frame(title(label, p), p);
            let inner = inset(block.inner(right), 1);
            f.render_widget(block, right);
            let info = self.description();
            let lines: Vec<Line<'_>> = info
                .lines()
                .enumerate()
                .map(|(i, line)| {
                    let style = if i == 0 {
                        bold(p.text)
                    } else if line.starts_with('›') {
                        p.accent
                    } else if matches!(
                        line,
                        "稿件标识" | "投稿日期与时长" | "播放状态" | "输出根目录"
                    ) || line.starts_with("画质  /")
                        || line.starts_with("音质  /")
                    {
                        p.muted
                    } else if line.contains("失败") || line.contains("无完整") {
                        p.fail
                    } else if line.contains("试看") {
                        p.warn
                    } else if line.starts_with("已获") || line.starts_with("完成") {
                        p.ok
                    } else {
                        p.text
                    };
                    Line::from(Span::styled(line, style))
                })
                .collect();
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        let name = match self.tab {
            Tab::List => "投稿",
            Tab::Plan => "品质确认",
            Tab::Queue => "下载队列",
            Tab::Issues => "发现异常",
        };
        let block = frame(
            title(
                &format!(
                    "{name}   {} / {total}",
                    if total == 0 { 0 } else { cur + 1 }
                ),
                p,
            ),
            p,
        );
        let list = if body.height >= 3 {
            let inner = block.inner(body);
            f.render_widget(block, body);
            inner
        } else {
            body
        };
        if total == 0 {
            f.render_widget(
                Paragraph::new(self.empty())
                    .style(p.muted)
                    .wrap(Wrap { trim: false }),
                inset(list, 1),
            );
        } else {
            let height = list.height as usize;
            let start = cur
                .saturating_sub(height / 2)
                .min(total.saturating_sub(height));
            for i in start..total.min(start + height) {
                let line = at(list, (i - start) as u16);
                if i == cur {
                    f.render_widget(Block::new().style(p.focus), line);
                }
                paint(f, line, self.row(i, line.width as usize, i == cur));
            }
        }
        self.footer(f, a, foot);
    }
}
