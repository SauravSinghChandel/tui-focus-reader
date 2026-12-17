use crate::{
    config::Config,
    layout::{self, Ink, Row, clean, width},
    source::{self, Choice, Source},
    terminal::{Palette, Terminal},
};
use std::{fmt::Write, io, ops::Range};

enum Mode {
    Read,
    Picker,
    Help,
    Search(String),
}
struct App {
    cfg: Config,
    palette: Palette,
    pane: Option<String>,
    mode: Mode,
    choices: Vec<Choice>,
    selected: usize,
    source: Option<Source>,
    docs: Vec<String>,
    idx: usize,
    raw: bool,
    focus: bool,
    rows: Vec<Row>,
    col: usize,
    height: usize,
    top: usize,
    cursor: usize,
    offset: usize,
    notice: String,
    query: String,
}
impl App {
    fn new(cfg: Config, pane: Option<String>) -> Self {
        Self {
            palette: Palette {
                theme: cfg.theme.clone(),
                dim: cfg.intensity,
            },
            raw: cfg.mode == "raw",
            focus: cfg.mode == "focus",
            cfg,
            pane,
            mode: Mode::Picker,
            choices: vec![],
            selected: 0,
            source: None,
            docs: vec![],
            idx: 0,
            rows: vec![],
            col: 0,
            height: 1,
            top: 0,
            cursor: 0,
            offset: 0,
            notice: String::new(),
            query: String::new(),
        }
    }
    fn picker(&mut self, auto: bool) {
        let (choices, idx) = source::discover(self.pane.as_deref(), auto);
        self.choices = choices;
        self.selected = idx.unwrap_or(0);
        self.mode = Mode::Picker;
        if idx.is_some() {
            self.choose()
        }
    }
    fn choose(&mut self) {
        let source = self.choices[self.selected].source.clone();
        match source.load() {
            Ok(docs) => self.open(source, docs),
            Err(e) => self.notice = e,
        }
    }
    fn open(&mut self, src: Source, docs: Vec<String>) {
        self.idx = docs.len() - 1;
        self.docs = docs;
        self.mode = Mode::Read;
        self.raw = self.cfg.mode == "raw" || src.raw_by_default(&self.docs[self.idx]);
        self.source = Some(src);
        self.reset();
    }
    fn reset(&mut self) {
        self.offset = 0;
        self.cursor = 0;
        self.top = 0;
        self.rows.clear();
        self.query.clear()
    }
    fn last(&self) -> usize {
        self.rows.len().saturating_sub(1)
    }
    // Paragraph IDs are monotone. Keep separator rows out of the highlight,
    // and split oversized paragraphs into usable keyboard stops.
    fn focus_range(&self) -> Range<usize> {
        let para = self.rows[self.cursor].para;
        let first = self.rows.partition_point(|r| r.para < para);
        let mut end = self.rows.partition_point(|r| r.para <= para);
        while end > first + 1 && self.rows[end - 1].text.trim().is_empty() {
            end -= 1
        }
        let chunk = (self.height / 2).max(1);
        let start = first + (self.cursor.min(end - 1) - first) / chunk * chunk;
        start..(start + chunk).min(end)
    }
    fn position(&mut self, n: usize) {
        self.cursor = n.min(self.last());
        if self.focus {
            let range = self.focus_range();
            self.top = range.start.saturating_sub((self.height - range.len()) / 2)
        } else {
            self.top = self.cursor.min(self.rows.len().saturating_sub(self.height))
        }
    }
    fn step(&mut self, forward: bool) {
        if !self.focus {
            self.scroll(if forward { 1 } else { -1 });
            return;
        }
        let range = self.focus_range();
        let target = if forward {
            (range.end..self.rows.len()).find(|&i| !self.rows[i].text.trim().is_empty())
        } else {
            (0..range.start)
                .rev()
                .find(|&i| !self.rows[i].text.trim().is_empty())
        };
        if let Some(i) = target {
            self.position(i)
        }
    }
    fn scroll(&mut self, n: isize) {
        let at = if self.focus {
            self.focus_range().start
        } else {
            self.top
        };
        self.position(at.saturating_add_signed(n));
    }
    fn paragraph(&mut self, next: bool) {
        let p = self.rows[self.cursor].para;
        let i = if next {
            self.rows.iter().position(|r| r.para > p)
        } else {
            self.rows.iter().position(|r| r.para == p.saturating_sub(1))
        };
        if let Some(n) = i {
            self.position(n)
        }
    }
    fn find(&mut self, forward: bool, include: bool) {
        if self.query.is_empty() {
            return;
        }
        let len = self.rows.len();
        let first = usize::from(!include);
        let query = self.query.to_ascii_lowercase();
        for n in first..len + first {
            let i = (self.cursor + if forward { n } else { len - n }) % len;
            let row = &self.rows[i];
            if let Some(pos) = row.text.to_ascii_lowercase().find(&query) {
                self.offset = if row.wide && width(&row.text[..pos]) + width(&query) > self.col {
                    width(&row.text[..pos]).saturating_sub(3)
                } else {
                    0
                };
                self.position(i);
                return;
            }
        }
        self.notice = "No match".into()
    }
    fn key(&mut self, k: &str) -> bool {
        if k == "\x03" {
            return false;
        }
        if k == "resize" {
            return true;
        }
        self.notice.clear();
        match &mut self.mode {
            Mode::Picker => match k {
                "q" | "\x1b" | "escape" => {
                    if self.source.is_some() {
                        self.mode = Mode::Read
                    } else {
                        return false;
                    }
                }
                "j" | "down" => self.selected = (self.selected + 1).min(self.choices.len() - 1),
                "k" | "up" => self.selected = self.selected.saturating_sub(1),
                "g" | "home" => self.selected = 0,
                "G" | "end" => self.selected = self.choices.len() - 1,
                "\r" | "\n" => self.choose(),
                "r" => self.picker(false),
                _ => {}
            },
            Mode::Help => self.mode = Mode::Read,
            Mode::Search(s) => match k {
                "\x1b" | "escape" => self.mode = Mode::Read,
                "\r" | "\n" => {
                    self.query = std::mem::take(s);
                    self.mode = Mode::Read;
                    self.find(true, true)
                }
                "\x7f" | "\x08" => {
                    s.pop();
                }
                ch if ch.chars().count() == 1 && !ch.chars().any(char::is_control) => {
                    s.push_str(ch)
                }
                _ => {}
            },
            Mode::Read => match k {
                "q" => return false,
                "j" | "down" => self.step(true),
                "k" | "up" => self.step(false),
                "\x04" => self.scroll((self.height / 2).max(1) as isize),
                "\x15" => self.scroll(-((self.height / 2).max(1) as isize)),
                " " | "pgdown" => self.scroll(self.height as isize),
                "pgup" => self.scroll(-(self.height as isize)),
                "g" | "home" => self.position(0),
                "G" | "end" => self.position(self.last()),
                "left" | "h" => self.offset = self.offset.saturating_sub(8),
                "right" | "l" => {
                    let max = self
                        .rows
                        .iter()
                        .skip(self.top)
                        .take(self.height)
                        .filter(|r| r.wide)
                        .map(|r| width(&r.text))
                        .max()
                        .unwrap_or(0);
                    self.offset = (self.offset + 8).min(max.saturating_sub(self.col))
                }
                "{" | "}" => self.paragraph(k == "}"),
                "f" => {
                    self.focus = !self.focus;
                    self.position(self.cursor)
                }
                "m" => {
                    self.raw = !self.raw;
                    self.reset()
                }
                "[" if self.idx > 0 => {
                    self.idx -= 1;
                    self.reset()
                }
                "]" if self.idx + 1 < self.docs.len() => {
                    self.idx += 1;
                    self.reset()
                }
                "s" => self.picker(false),
                "r" => {
                    let src = self.source.clone().unwrap();
                    match src.load() {
                        Ok(docs) => {
                            let raw = self.raw;
                            self.open(src, docs);
                            self.raw = raw;
                            self.notice = "Refreshed".into()
                        }
                        Err(e) => self.notice = e,
                    }
                }
                "y" => {
                    self.notice = source::copy(&self.docs[self.idx])
                        .err()
                        .unwrap_or_else(|| "Copied".into())
                }
                "?" => self.mode = Mode::Help,
                "/" => self.mode = Mode::Search(String::new()),
                "n" | "N" => self.find(k == "n", false),
                "\x1b" | "escape" => self.query.clear(),
                "+" | "-" | "=" => {
                    self.notice = "Use Kitty zoom or reader --float for + / −".into()
                }
                _ => {}
            },
        }
        true
    }
    fn frame(&mut self, (w, h): (usize, usize)) -> String {
        let col = w
            .saturating_sub(if w >= 40 { 6 } else { 2 })
            .max(1)
            .min(self.cfg.width);
        let margin = (w - col) / 2;
        let y = if h > 14 { 3 } else { 1 };
        self.height = h.saturating_sub(y + 1).max(1);
        if !self.docs.is_empty() && (self.col != col || self.rows.is_empty()) {
            let para = self.rows.get(self.cursor).map(|r| r.para).unwrap_or(0);
            self.rows = layout::layout(&self.docs[self.idx], col, self.raw);
            self.position(self.rows.iter().position(|r| r.para == para).unwrap_or(0))
        }
        if !self.rows.is_empty() {
            self.position(self.cursor)
        }
        self.col = col;
        let mut frame = String::from("\x1b[H\x1b[2J");
        let mut print = |line: usize, s: &str, ink: Ink| {
            if line <= h {
                let text = clean(s).replace('\n', " ");
                let r = Row::new(&text, ink);
                let _ = write!(
                    frame,
                    "\x1b[{line};{}H{}",
                    margin + 1,
                    self.palette.paint(&r, false, 0, col, "")
                );
            }
        };
        let mut status = String::new();
        match &self.mode {
            Mode::Picker => {
                print(y, "Read from", Ink::Title);
                let cap = self.height.saturating_sub(2).max(1);
                let begin = self
                    .selected
                    .saturating_sub(cap / 2)
                    .min(self.choices.len().saturating_sub(cap));
                for (i, item) in self.choices.iter().enumerate().skip(begin).take(cap) {
                    let (mark, ink) = if i == self.selected {
                        ("› ", Ink::Code)
                    } else {
                        ("  ", Ink::Body)
                    };
                    print(y + 2 + i - begin, &format!("{mark}{}", item.name), ink)
                }
                status = "j/k  select    enter  open    r  reload    q  back".into()
            }
            Mode::Help => {
                for (i, s) in [
                    "Reader    /    keyboard",
                    "",
                    "j k   scroll / focus   Ctrl+d/u   half page",
                    "g G   top / bottom     h l        pan code or raw",
                    "[ ]   replies          { }        paragraphs",
                    "f     focus            m          raw / Markdown",
                    "/     search           n N        next / previous",
                    "s     sources          r          refresh",
                    "y     copy             + −        font in floating Kitty",
                    "q     quit             Esc        clear search",
                ]
                .iter()
                .enumerate()
                {
                    print(y + i, s, if i == 0 { Ink::Title } else { Ink::Body })
                }
                status = "Press any key to return".into()
            }
            _ => {
                let focus = self.focus.then(|| self.focus_range());
                let pad = focus.as_ref().map_or(0, |range| {
                    ((self.height - range.len()) / 2).saturating_sub(range.start)
                });
                for (i, r) in self
                    .rows
                    .iter()
                    .skip(self.top)
                    .take(self.height - pad)
                    .enumerate()
                {
                    let off = if r.wide {
                        self.offset.min(width(&r.text).saturating_sub(col))
                    } else {
                        0
                    };
                    let _ = write!(
                        frame,
                        "\x1b[{};{}H{}",
                        y + pad + i,
                        margin + 1,
                        self.palette.paint(
                            r,
                            focus
                                .as_ref()
                                .is_some_and(|range| !range.contains(&(self.top + i))),
                            off,
                            col,
                            &self.query
                        )
                    );
                    if r.wide && width(&r.text) > col + off && margin > 0 {
                        let _ = write!(
                            frame,
                            "\x1b[{};{}H\x1b[38;5;245m›\x1b[0m",
                            y + pad + i,
                            margin + col + 1
                        );
                    }
                }
                if let Mode::Search(s) = &self.mode {
                    status = format!("/{s}▏")
                } else {
                    if self.focus {
                        status.push_str("focus   ")
                    }
                    if self.raw {
                        status.push_str("raw   ")
                    }
                    if self.docs.len() > 1 {
                        let _ = write!(status, "{}/{}   ·   ", self.idx + 1, self.docs.len());
                    }
                    let _ = write!(
                        status,
                        "{}%",
                        focus
                            .map_or(self.top + self.height, |r| r.end)
                            .saturating_mul(100)
                            .div_ceil(self.rows.len())
                            .min(100)
                    );
                }
            }
        }
        if !self.notice.is_empty() {
            status = clean(&self.notice).replace('\n', " ")
        }
        let left = if self.notice.is_empty() && matches!(self.mode, Mode::Read) {
            col.saturating_sub(width(&status))
        } else {
            0
        };
        let _ = write!(
            frame,
            "\x1b[{h};{}H{}",
            margin + left + 1,
            self.palette
                .paint(&Row::new(&status, Ink::Quiet), false, 0, col, "")
        );
        frame
    }
}
pub fn run(
    cfg: Config,
    pane: Option<String>,
    initial: Option<(Source, Vec<String>)>,
    auto: bool,
) -> io::Result<()> {
    let mut term = Terminal::start()?;
    let mut app = App::new(cfg, pane);
    match initial {
        Some((src, docs)) => app.open(src, docs),
        None => app.picker(auto),
    }
    loop {
        let size = term.size();
        term.mouse(app.focus && matches!(app.mode, Mode::Read))?;
        term.write(&app.frame(size))?;
        if !app.key(&term.key(size)?) {
            return Ok(());
        }
    }
}
