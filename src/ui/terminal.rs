use super::*;
use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::backend::CrosstermBackend;
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

struct Guard {
    closing: Arc<AtomicBool>,
    #[cfg(unix)]
    signals: Vec<signal_hook::SigId>,
}
impl Guard {
    fn enter() -> Result<Self> {
        let mut guard = Self {
            closing: Arc::default(),
            #[cfg(unix)]
            signals: vec![],
        };
        #[cfg(unix)]
        for signal in [
            signal_hook::consts::SIGTERM,
            signal_hook::consts::SIGHUP,
            signal_hook::consts::SIGINT,
        ] {
            guard
                .signals
                .push(signal_hook::flag::register(signal, guard.closing.clone())?);
        }
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
        Ok(guard)
    }
    fn closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
        #[cfg(unix)]
        for s in self.signals.drain(..) {
            signal_hook::low_level::unregister(s);
        }
    }
}
fn ctrl_c(e: &event::KeyEvent) -> bool {
    e.modifiers.contains(KeyModifiers::CONTROL) && e.code == K::Char('c')
}

/// A real TTY gets a bracketed-paste-aware input screen. The CLI retains its
/// original line-based path for redirected input and platform-independent scripts.
pub fn input() -> Result<Option<String>> {
    let guard = Guard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let palette = Palette::detect();
    let mut text = String::new();
    let mut notice = "";
    let mut dirty = true;
    loop {
        if guard.closing() {
            return Ok(None);
        }
        if dirty {
            terminal.draw(|f| view::input(f, &palette, &text, notice))?;
            dirty = false;
        }
        if !event::poll(Duration::from_millis(150))? {
            continue;
        }
        for _ in 0..64 {
            dirty = true;
            let mut insert = String::new();
            match event::read()? {
                Event::Key(e) if e.kind != KeyEventKind::Release => {
                    if ctrl_c(&e) || e.code == K::Esc {
                        return Ok(None);
                    }
                    match e.code {
                        K::Enter if text.trim().is_empty() => notice = "先粘贴一个空间或视频链接",
                        K::Enter
                            if text.trim().starts_with('【')
                                && text.trim().ends_with('】')
                                && !text.contains("://") =>
                        {
                            insert.push(' ');
                            notice = "分享文本的下一行链接：";
                        }
                        K::Enter if text.len() <= 16_384 => {
                            return Ok(Some(text.trim().to_string()))
                        }
                        K::Char('u') if e.modifiers.contains(KeyModifiers::CONTROL) => {
                            text.clear();
                            notice = "";
                        }
                        K::Char(c) => insert.push(c),
                        K::Backspace => {
                            if let Some((i, _)) = text.grapheme_indices(true).next_back() {
                                text.truncate(i);
                            }
                            notice = "";
                        }
                        _ => {}
                    }
                }
                Event::Paste(value) => insert = clean(&value),
                _ => {}
            }
            if text.len() + insert.len() > 16_384 {
                text.clear();
                notice = "分享内容过长，已清空，请只粘贴一个链接";
            } else {
                text.push_str(&insert);
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
}
pub fn run(api: Api, source: Source, out: PathBuf) -> Result<()> {
    let mut app = App::new(
        format!("{} (UID {})", clean(&source.owner.name), source.owner.uid),
        out,
    );
    app.source = Some(source.fresh());
    let guard = Guard::enter()?;
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    term.clear()?;
    // rx must be dropped before App joins blocked producers, including error exits.
    let (tx, rx) = transport();
    app.scan(&api, &tx, source, false);
    let mut dirty = true;
    while !app.exit && !guard.closing() {
        dirty |= app.tick(&api, &tx, &rx);
        if dirty {
            term.draw(|f| {
                app.page = view::page_size(f.area());
                app.render(f);
            })?;
            dirty = false;
        }
        let active = app.scanning || app.probing || app.running.is_some();
        let wait = Duration::from_millis(if active { 24 } else { 160 });
        if !event::poll(wait)? {
            continue;
        }
        // Coalesce paste/key-repeat bursts without starving terminal or worker events.
        for _ in 0..32 {
            match event::read()? {
                Event::Key(e) if e.kind != KeyEventKind::Release => {
                    if ctrl_c(&e) {
                        app.exit = true;
                    } else {
                        app.key(e.code, &api, &tx);
                    }
                    dirty = true;
                }
                Event::Paste(s) if app.filtering => {
                    app.edit_filter(&clean(&s));
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
            if app.exit || !event::poll(Duration::ZERO)? {
                break;
            }
        }
    }
    Ok(())
}
