use crate::markdown::{self, Event};
use std::mem;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Ink {
    #[default]
    Body,
    Title,
    Bold,
    Italic,
    Link,
    Code,
    Keyword,
    String,
    Number,
    Quiet,
    Strike,
}
use Ink::{Body, Bold, Code, Italic, Keyword, Link, Number, Quiet, Strike, Title};
#[derive(Default, Debug)]
pub struct Row {
    pub text: String,
    pub runs: Vec<(usize, Ink)>,
    pub para: usize,
    pub wide: bool,
    pub code: bool,
}
impl Row {
    pub fn add(&mut self, s: &str, ink: Ink) {
        if s.is_empty() {
            return;
        }
        if self.runs.last().map(|x| x.1) != Some(ink) {
            self.runs.push((self.text.len(), ink))
        }
        self.text.push_str(s);
    }
    pub fn new(s: &str, ink: Ink) -> Self {
        let mut r = Self::default();
        r.add(s, ink);
        r
    }
}
unsafe extern "C" {
    fn wcwidth(c: libc::wchar_t) -> i32;
}
pub fn cells(c: char) -> usize {
    if c.is_ascii() {
        return 1;
    }
    unsafe { wcwidth(c as i32).max(0) as usize }
}
pub fn width(s: &str) -> usize {
    s.chars().map(cells).sum()
}
pub fn clean(s: &str) -> String {
    // Never echo terminal control sequences from a transcript, filename or clipboard.
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    chars.find(|c| ('@'..='~').contains(c));
                }
                Some(']' | 'P' | '_' | '^') => {
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' || (ch == '\x1b' && chars.next() == Some('\\')) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => out.push_str("    "),
            '\n' => out.push(c),
            c if !c.is_control() => out.push(c),
            _ => {}
        }
    }
    out
}

fn syntax(line: &str, lang: &str) -> Row {
    let mut row = Row {
        wide: true,
        code: true,
        ..Default::default()
    };
    row.add("│ ", Quiet);
    let mut chars = line.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let ink = if line[start..].starts_with("//")
            || (c == '#' && !matches!(lang, "rust" | "c" | "cpp"))
        {
            row.add(&line[start..], Quiet);
            break;
        } else if matches!(c, '\'' | '"' | '`') {
            while let Some((_, ch)) = chars.next() {
                if ch == '\\' {
                    chars.next();
                } else if ch == c {
                    break;
                }
            }
            Ink::String
        } else if c.is_alphanumeric() || c == '_' {
            while chars
                .next_if(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
                .is_some()
            {}
            let word = &line[start..chars.peek().map_or(line.len(), |p| p.0)];
            if c.is_ascii_digit() {
                Number
            } else if matches!(
                word,
                "let"
                    | "fn"
                    | "mut"
                    | "pub"
                    | "impl"
                    | "struct"
                    | "enum"
                    | "use"
                    | "as"
                    | "mod"
                    | "match"
                    | "where"
                    | "self"
                    | "return"
                    | "if"
                    | "else"
                    | "in"
                    | "for"
                    | "while"
                    | "loop"
                    | "break"
                    | "continue"
                    | "async"
                    | "await"
                    | "import"
                    | "def"
                    | "class"
                    | "from"
                    | "with"
                    | "try"
                    | "catch"
                    | "except"
                    | "function"
                    | "const"
                    | "var"
                    | "export"
                    | "type"
                    | "interface"
                    | "new"
                    | "null"
                    | "None"
                    | "true"
                    | "false"
                    | "SELECT"
                    | "FROM"
                    | "WHERE"
                    | "func"
                    | "package"
            ) {
                Keyword
            } else if chars.peek().is_some_and(|(_, c)| *c == '(') {
                Link
            } else {
                Body
            }
        } else {
            Body
        };
        let end = chars.peek().map_or(line.len(), |p| p.0);
        row.add(&line[start..end], ink)
    }
    row
}

fn wrap(input: Row, prefix: &str, continuation: &str, w: usize, para: usize, out: &mut Vec<Row>) {
    let mut row = Row::new(prefix, Quiet);
    let mut x = width(prefix);
    let mut initial = x;
    let mut run = 0;
    let mut space = false;
    let mut start_word = true;
    for (i, c) in input.text.char_indices() {
        if c == ' ' {
            space = x > initial;
            start_word = true;
            continue;
        }
        let available = w.saturating_sub(width(continuation));
        let word = if start_word {
            input.text[i..]
                .split_whitespace()
                .next()
                .map(width)
                .unwrap_or(0)
        } else {
            0
        };
        let need = if word > available {
            cells(c)
        } else {
            word.max(cells(c))
        };
        if c == '\n' || (x > initial && x + need + usize::from(space) > w) {
            row.para = para;
            out.push(row);
            row = Row::new(continuation, Quiet);
            x = width(continuation);
            initial = x;
            space = false;
            if c == '\n' {
                start_word = true;
                continue;
            }
        }
        if space {
            row.add(" ", input.runs[run].1);
            x += 1;
            space = false
        }
        start_word = false;
        while input.runs.get(run + 1).is_some_and(|r| r.0 <= i) {
            run += 1
        }
        row.add(&input.text[i..i + c.len_utf8()], input.runs[run].1);
        x += cells(c);
    }
    row.para = para;
    out.push(row)
}
#[derive(Default)]
struct Flow {
    rows: Vec<Row>,
    para: usize,
    line: Row,
    quote: usize,
    lists: Vec<Option<usize>>,
    bullet: String,
    heading: bool,
    spans: Vec<(Ink, String)>,
    table: Vec<Vec<String>>,
    code: Option<(String, String)>,
    w: usize,
}
impl Flow {
    fn gap(&mut self) {
        if let Some(r) = self.rows.last()
            && !r.text.is_empty()
        {
            self.rows.push(Row {
                para: self.para,
                ..Default::default()
            })
        }
    }
    fn flush(&mut self) {
        if self.line.text.is_empty() {
            return;
        }
        if self.lists.is_empty() && self.quote == 0 {
            self.gap()
        }
        self.para += 1;
        let margin = "│ ".repeat(self.quote) + &"  ".repeat(self.lists.len().saturating_sub(1));
        let indent = if self.bullet.is_empty() && !self.lists.is_empty() {
            2
        } else {
            width(&self.bullet)
        };
        let next = margin.clone() + &" ".repeat(indent);
        let prefix = if self.bullet.is_empty() {
            next.clone()
        } else {
            margin + &mem::take(&mut self.bullet)
        };
        wrap(
            mem::take(&mut self.line),
            &prefix,
            &next,
            self.w,
            self.para,
            &mut self.rows,
        );
    }
    fn table(&mut self) {
        let mut widths = Vec::<usize>::new();
        for row in &self.table {
            widths.resize(widths.len().max(row.len()), 0);
            for (i, s) in row.iter().enumerate() {
                widths[i] = widths[i].max(width(s))
            }
        }
        self.para += 1;
        for (n, cells) in mem::take(&mut self.table).iter().enumerate() {
            let mut r = Row {
                para: self.para,
                wide: true,
                ..Default::default()
            };
            for (i, s) in cells.iter().enumerate() {
                if i > 0 {
                    r.add("  │  ", Quiet)
                }
                r.add(s, if n == 0 { Title } else { Body });
                if i + 1 < cells.len() {
                    r.add(&" ".repeat(widths[i] - width(s)), Body)
                }
            }
            self.rows.push(r);
            if n == 0 {
                let mut rule = Row::new(
                    &widths
                        .iter()
                        .map(|n| "─".repeat(*n))
                        .collect::<Vec<_>>()
                        .join("──┼──"),
                    Quiet,
                );
                rule.para = self.para;
                rule.wide = true;
                self.rows.push(rule)
            }
        }
    }
    fn event(&mut self, e: Event) {
        match e {
            Event::Start(t, extra) => match t {
                1 => {
                    self.flush();
                    self.gap();
                    self.quote += 1
                }
                2 | 3 => {
                    self.flush();
                    if self.lists.is_empty() {
                        self.gap()
                    }
                    self.lists.push(extra.parse().ok())
                }
                4 => {
                    self.flush();
                    self.bullet = match self.lists.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{n}. ");
                            *n += 1;
                            s
                        }
                        _ => "• ".to_owned(),
                    }
                }
                5 => {
                    self.flush();
                    self.line.add(&"─".repeat(self.w.min(24)), Quiet);
                    self.flush()
                }
                6 => {
                    self.flush();
                    self.heading = true
                }
                7 => {
                    self.flush();
                    self.gap();
                    self.code = Some((extra, String::new()))
                }
                10 => {
                    self.flush();
                    self.gap()
                }
                13 => self.table.push(vec![]),
                _ => {}
            },
            Event::End(t) => match t {
                1 => {
                    self.flush();
                    self.quote -= 1
                }
                2 | 3 => {
                    self.flush();
                    self.lists.pop();
                }
                4 | 6 | 9 | 0 => {
                    self.flush();
                    self.heading = false
                }
                7 => {
                    if let Some((lang, body)) = self.code.take() {
                        self.para += 1;
                        let mut top = Row::new(
                            &format!("╭─ {}", if lang.is_empty() { "code" } else { &lang }),
                            Quiet,
                        );
                        top.para = self.para;
                        self.rows.push(top);
                        for s in body.lines() {
                            let mut r = syntax(s, &lang);
                            r.para = self.para;
                            self.rows.push(r)
                        }
                        let mut r = Row::new("╰─", Quiet);
                        r.para = self.para;
                        self.rows.push(r)
                    }
                }
                10 => self.table(),
                14 | 15 => {
                    if let Some(row) = self.table.last_mut() {
                        row.push(mem::take(&mut self.line).text)
                    }
                }
                _ => {}
            },
            Event::Open(t, url) => self.spans.push((
                match t {
                    0 => Italic,
                    1 => Bold,
                    2 | 3 => Link,
                    4 => Code,
                    5 => Strike,
                    _ => Body,
                },
                url,
            )),
            Event::Close(t) => {
                if let Some((_, url)) = self.spans.pop()
                    && matches!(t, 2 | 3)
                    && !url.is_empty()
                    && !self.line.text.ends_with(&url)
                {
                    self.line.add(&format!(" ({url})"), Quiet)
                }
            }
            Event::Text(s) => {
                if let Some((_, content)) = self.code.as_mut() {
                    content.push_str(&s)
                } else {
                    let ink = self.spans.last().map(|x| x.0).unwrap_or(if self.heading {
                        Title
                    } else {
                        Body
                    });
                    self.line.add(&s, ink)
                }
            }
        }
    }
}
pub fn layout(text: &str, w: usize, raw: bool) -> Vec<Row> {
    let text = clean(text);
    let mut f = Flow {
        w,
        ..Default::default()
    };
    if raw {
        let mut start = true;
        for line in text.lines() {
            if start && !line.is_empty() {
                f.para += 1
            }
            start = line.is_empty();
            let mut r = Row::new(line, Body);
            r.wide = true;
            r.para = f.para;
            f.rows.push(r)
        }
    } else {
        for e in markdown::parse(&text) {
            f.event(e)
        }
        f.flush()
    }
    if f.rows.is_empty() {
        f.rows.push(Row::new("Empty document", Quiet))
    }
    f.rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_blocks() {
        let input = "# Title\n\n1. hello **there**\n2. [more](https://example.com)\n\n> quote\n\n|left|right|\n|---|---|\n|x|y|\n\n```rs\n    let x = 10;\n```";
        let rows = layout(input, 60, false);
        let text: Vec<_> = rows.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(rows[0].runs, [(0, Title)]);
        assert!(text.contains(&"1. hello there"));
        assert!(text.contains(&"2. more (https://example.com)"));
        assert!(text.contains(&"│ quote"));
        assert!(text.contains(&"left  │  right"));
        let code = rows.iter().find(|r| r.code).unwrap();
        assert_eq!(code.text, "│     let x = 10;");
        assert!(code.runs.iter().any(|(_, ink)| *ink == Keyword));
    }
    #[test]
    fn controls_and_narrow_lines() {
        assert_eq!(clean("a\x1b[2Jb\x1b]52;c;Zm9v\x07c\x1b[31m!"), "abc!");
        let text = "supercalifragilistic\n\nhi 🌊 你好";
        let rows = layout(text, 5, false);
        assert!(rows.iter().all(|r| width(&r.text) <= 5));
        assert!(rows.iter().any(|r| r.text.contains('🌊')));
        assert_eq!(layout("   **raw**  ", 6, true)[0].text, "   **raw**  ");
    }
    #[test]
    fn long_code_is_not_wrapped() {
        let body = "x".repeat(100_000);
        let rows = layout(&format!("```\n{body}\n```"), 21, false);
        assert_eq!(rows.len(), 3);
        assert!(rows[1].wide && rows[1].text.ends_with(&body));
    }
}
