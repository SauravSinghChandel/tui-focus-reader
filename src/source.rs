use crate::storage::{Json, Value, query};
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    File(PathBuf),
    Pipe,
    Clipboard,
    Pane(String),
    Codex(PathBuf),
    Claude(PathBuf),
    OpenCode(PathBuf, String),
}
#[derive(Clone, Debug)]
pub struct Choice {
    pub name: String,
    pub source: Source,
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let r = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !r.status.success() {
        return Err(format!(
            "{program}: {}",
            String::from_utf8_lossy(&r.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&r.stdout).into_owned())
}
fn clipboard_command(write: bool) -> Command {
    let mut cmd = if env::var_os("WAYLAND_DISPLAY").is_none() && env::var_os("DISPLAY").is_some() {
        let mut x = Command::new("xclip");
        x.args([
            "-selection",
            "clipboard",
            if write { "-in" } else { "-out" },
        ]);
        x
    } else if write {
        Command::new("wl-copy")
    } else {
        let mut w = Command::new("wl-paste");
        w.arg("--no-newline");
        w
    };
    cmd.stderr(Stdio::null());
    cmd
}
pub fn copy(text: &str) -> Result<(), String> {
    let mut c = clipboard_command(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = c.stdin.take().unwrap().write_all(text.as_bytes());
    let status = c.wait().map_err(|e| e.to_string())?;
    if status.success() && result.is_ok() {
        Ok(())
    } else {
        Err("Clipboard unavailable".into())
    }
}
fn parts(v: Value, kind: &str) -> String {
    v.items()
        .filter(|p| {
            p.at(c"type") == kind && p.at(c"synthetic") != "true" && p.at(c"ignored") != "true"
        })
        .map(|p| p.at(c"text"))
        .collect::<Vec<_>>()
        .join("\n\n")
}
fn transcript(path: &Path, codex: bool, matching: bool) -> Result<Vec<String>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(file);
    if !matching {
        return read_messages(reader, codex, false);
    }
    // Tool output can occupy megabytes between consecutive visible messages.
    // Expand a bounded tail on demand, never decoding a partial JSONL record.
    let size = reader
        .get_ref()
        .metadata()
        .map_err(|e| e.to_string())?
        .len();
    let mut bytes = 512 * 1024u64;
    loop {
        let start = size.saturating_sub(bytes);
        reader
            .seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        if start > 0 {
            reader.skip_until(b'\n').map_err(|e| e.to_string())?;
        }
        let mut messages = read_messages(&mut reader, codex, true)?;
        messages.retain(|s| !s.trim().is_empty());
        if messages.len() >= 8 || start == 0 || bytes >= 8 * 1024 * 1024 {
            return Ok(messages);
        }
        bytes *= 4;
    }
}

fn read_messages(reader: impl BufRead, codex: bool, matching: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut last_id = String::new();
    let mut saw_final = false;
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if !(line.contains("\"assistant\"")
            || codex && line.contains("\"task_complete\"")
            || matching && line.contains("\"user\""))
        {
            continue;
        }
        let Some(json) = Json::parse(&line) else {
            continue;
        };
        let v = json.root();
        if codex {
            let p = v.get(c"payload");
            if matching && v.at(c"type") == "response_item" && p.at(c"role") == "user" {
                out.push(parts(p.get(c"content"), "input_text"));
                continue;
            }
            if matching
                && v.at(c"type") == "response_item"
                && p.at(c"role") == "assistant"
                && p.at(c"phase") == "commentary"
            {
                out.push(parts(p.get(c"content"), "output_text"));
                continue;
            }
            // Older Codex transcripts lack phase. The turn event has the final
            // message, sometimes also present in a modern response item.
            if v.at(c"type") == "event_msg" && p.at(c"type") == "task_complete" {
                let final_text = p.at(c"last_agent_message");
                if !saw_final && !final_text.is_empty() {
                    out.push(final_text.to_owned());
                }
                saw_final = false;
            }
            if v.at(c"type") == "response_item"
                && p.at(c"role") == "assistant"
                && p.at(c"phase") == "final_answer"
                && p.at(c"status") != "in_progress"
            {
                out.push(parts(p.get(c"content"), "output_text"));
                saw_final = true;
            }
        } else if matching && v.at(c"type") == "user" && v.at(c"isSidechain") != "true" {
            let content = v.get(c"message").get(c"content");
            out.push(if content.text().is_empty() {
                parts(content, "text")
            } else {
                content.text().to_owned()
            });
        } else if v.at(c"type") == "assistant" && v.at(c"isSidechain") != "true" {
            let m = v.get(c"message");
            if !matches!(
                m.at(c"stop_reason"),
                "end_turn" | "stop_sequence" | "max_tokens"
            ) {
                continue;
            }
            let t = parts(m.get(c"content"), "text");
            if t.is_empty() {
                continue;
            }
            let id = m.at(c"id");
            if !id.is_empty() && id == last_id {
                out.last_mut().unwrap().push_str(&format!("\n\n{t}"))
            } else {
                out.push(t);
                last_id = id.into()
            }
        }
    }
    Ok(out)
}
fn opencode(path: &Path, id: &str, matching: bool) -> Result<Vec<String>, String> {
    let current = if matching {
        c"SELECT data,type FROM (SELECT data,type,seq FROM session_message
          WHERE session_id=? AND type IN ('assistant','user') ORDER BY seq DESC LIMIT 8) ORDER BY seq"
    } else {
        c"SELECT data,type FROM session_message
                  WHERE session_id=? AND type='assistant' ORDER BY seq"
    };
    let rows = match query(path, current, id) {
        Ok(rows) => rows,
        Err(e) if e.contains("no such table") => return legacy_opencode(path, id),
        Err(e) => return Err(e),
    };
    Ok(rows
        .iter()
        .filter_map(|row| {
            let json = Json::parse(&row[0])?;
            let v = json.root();
            if matching && row[1] == "user" {
                return Some(v.at(c"text").to_owned());
            }
            if !matches!(v.at(c"finish"), "stop" | "length" | "end_turn")
                || v.get(c"time").at(c"completed").is_empty()
            {
                return None;
            }
            Some(parts(v.get(c"content"), "text"))
        })
        .collect())
}

fn legacy_opencode(path: &Path, id: &str) -> Result<Vec<String>, String> {
    let sql = c"SELECT m.id, p.data FROM message m JOIN part p ON p.message_id=m.id
        WHERE m.session_id=? AND json_extract(m.data,'$.role')='assistant'
        AND json_extract(m.data,'$.finish') IN ('stop','length')
        AND json_extract(m.data,'$.time.completed') IS NOT NULL
        AND json_extract(p.data,'$.type')='text' ORDER BY m.time_created,m.id,p.id";
    let mut replies = Vec::new();
    let mut last = String::new();
    for row in query(path, sql, id)? {
        let Some(j) = Json::parse(&row[1]) else {
            continue;
        };
        let p = j.root();
        if p.at(c"synthetic") == "true" || p.at(c"ignored") == "true" {
            continue;
        }
        if replies.is_empty() || row[0] != last {
            replies.push(String::new());
            last = row[0].clone();
        }
        let s = replies.last_mut().unwrap();
        if !s.is_empty() {
            s.push_str("\n\n")
        }
        s.push_str(p.at(c"text"));
    }
    Ok(replies)
}
impl Source {
    pub fn raw_by_default(&self, body: &str) -> bool {
        matches!(self, Self::Pane(_))
            || body.starts_with("diff --git ")
            || matches!(self,Self::File(p) if p.extension().and_then(|e|e.to_str()).is_some_and(|e|matches!(e,"log"|"patch"|"diff")))
    }
    pub fn load(&self) -> Result<Vec<String>, String> {
        let mut texts = match self {
            Self::Pipe => return Err("Standard input is a snapshot".into()),
            Self::Clipboard => {
                let result = clipboard_command(false)
                    .output()
                    .map_err(|e| format!("Clipboard unavailable: {e}"))?;
                if !result.status.success() {
                    return Err("No text on clipboard".into());
                }
                vec![String::from_utf8_lossy(&result.stdout).into_owned()]
            }
            Self::File(path) => vec![fs::read_to_string(path).map_err(|e| e.to_string())?],
            Self::Pane(id) => vec![
                output("tmux", &["capture-pane", "-p", "-J", "-S", "-", "-t", id])?
                    .trim_end()
                    .to_owned(),
            ],
            Self::Codex(p) => transcript(p, true, false)?,
            Self::Claude(p) => transcript(p, false, false)?,
            Self::OpenCode(db, id) => opencode(db, id, false)?,
        };
        texts.retain(|s| !s.trim().is_empty());
        if texts.is_empty() {
            Err("No completed replies or readable text here".into())
        } else {
            Ok(texts)
        }
    }
    fn kind(&self) -> &str {
        match self {
            Self::Codex(_) => "codex",
            Self::Claude(_) => "claude",
            Self::OpenCode(..) => "opencode",
            _ => "",
        }
    }
    fn id(&self) -> &str {
        match self {
            Self::OpenCode(_, id) => id,
            Self::Claude(p) | Self::Codex(p) => {
                p.file_stem().and_then(|x| x.to_str()).unwrap_or("")
            }
            _ => "",
        }
    }
}
fn dir(path: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}
fn json_meta(p: &Path) -> Option<Json> {
    let mut line = String::new();
    BufReader::new(File::open(p).ok()?)
        .read_line(&mut line)
        .ok()?;
    Json::parse(&line)
}
fn recent(path: &Path, extension: &str) -> Vec<PathBuf> {
    let mut files: Vec<_> = dir(path)
        .filter(|p| p.extension().is_some_and(|e| e == extension))
        .collect();
    files.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    files
}
fn label(app: &str, id: &str, title: &str) -> String {
    let suffix: String = id
        .chars()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!(
        "{app:<10} {suffix}   {}",
        title
            .split_whitespace()
            .take(12)
            .collect::<Vec<_>>()
            .join(" ")
    )
}
fn user_session(meta: Value) -> bool {
    !meta.at(c"source").is_empty() && matches!(meta.at(c"thread_source"), "" | "user")
}
fn sessions(home: &Path, cwd: &str) -> Vec<Choice> {
    let mut out = Vec::new();
    let codex = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let mut found_index = false;
    for path in dir(&codex).filter(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("state_"))
            && p.extension().is_some_and(|e| e == "sqlite")
    }) {
        // Review workers can mirror the parent chat while leaving agent_role
        // null. Keep those threads out of both matching and the picker.
        let sql = c"SELECT id, rollout_path, title FROM threads WHERE cwd=?
                  AND archived=0 AND agent_role IS NULL AND COALESCE(thread_source,'user')='user'
                  AND source NOT LIKE '%subagent%' ORDER BY updated_at DESC";
        let legacy = c"SELECT id, rollout_path, title FROM threads WHERE cwd=?
                  AND archived=0 AND agent_role IS NULL ORDER BY updated_at DESC";
        let indexed = query(&path, sql, cwd);
        let legacy_index = matches!(&indexed,Err(e) if e.contains("no such column"));
        let indexed = if legacy_index {
            query(&path, legacy, cwd)
        } else {
            indexed
        };
        if let Ok(rows) = indexed {
            found_index = true;
            for row in rows {
                let p = PathBuf::from(&row[1]);
                if p.starts_with(codex.join("sessions"))
                    && p.is_file()
                    && (!legacy_index
                        || json_meta(&p).is_some_and(|j| {
                            j.root().at(c"type") != "session_meta"
                                || user_session(j.root().get(c"payload"))
                        }))
                {
                    out.push(Choice {
                        name: label("Codex", &row[0], &row[2]),
                        source: Source::Codex(p),
                    });
                }
            }
        }
    }
    if !found_index {
        // Avoid opening every transcript on machines with years of archives.
        let mut days: Vec<_> = dir(&codex.join("sessions"))
            .flat_map(|y| dir(&y))
            .flat_map(|m| dir(&m))
            .collect();
        days.sort();
        for p in days
            .into_iter()
            .rev()
            .flat_map(|d| recent(&d, "jsonl"))
            .take(80)
        {
            if let Some(j) = json_meta(&p) {
                let meta = j.root().get(c"payload");
                if meta.at(c"cwd") == cwd && user_session(meta) {
                    out.push(Choice {
                        name: label("Codex", meta.at(c"id"), meta.at(c"timestamp")),
                        source: Source::Codex(p),
                    });
                }
            }
        }
    }
    let key: String = cwd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let claude = env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    for path in recent(&claude.join("projects").join(key), "jsonl") {
        let id = path.file_stem().unwrap().to_string_lossy();
        let mut title = String::new();
        if let Ok(f) = File::open(&path) {
            let mut matches = false;
            for line in BufReader::new(f).lines().map_while(Result::ok).take(40) {
                let Some(j) = Json::parse(&line) else {
                    continue;
                };
                let v = j.root();
                if !v.at(c"cwd").is_empty() {
                    matches = v.at(c"cwd") == cwd;
                }
                if matches && v.at(c"type") == "user" {
                    title = v.get(c"message").at(c"content").to_owned();
                    break;
                }
            }
            if matches {
                out.push(Choice {
                    name: label("Claude", &id, &title),
                    source: Source::Claude(path),
                })
            }
        }
    }
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let db = data.join("opencode/opencode.db");
    if db.exists() {
        let current = c"SELECT id,title FROM session_v2 WHERE directory=? AND parent_id IS NULL
                      AND time_archived IS NULL ORDER BY time_updated DESC";
        let legacy = c"SELECT id,title FROM session WHERE directory=? AND parent_id IS NULL
                     AND time_archived IS NULL ORDER BY time_updated DESC";
        let rows = query(&db, current, cwd).or_else(|_| query(&db, legacy, cwd));
        for row in rows.unwrap_or_default() {
            out.push(Choice {
                name: label("OpenCode", &row[0], &row[1]),
                source: Source::OpenCode(db.clone(), row[0].clone()),
            });
        }
    }
    out
}

#[derive(Default)]
struct Identity {
    app: String,
    ids: Vec<String>,
}
fn harness(cmd: &str) -> Option<&'static str> {
    let file = cmd.rsplit('/').next()?.to_ascii_lowercase();
    ["opencode", "codex", "claude"]
        .into_iter()
        .find(|a| file == *a || file.starts_with(&format!("{a}-")) || file == format!("{a}.js"))
}
impl Identity {
    fn inspect(&mut self, pid: u32, home: &Path, depth: u8) {
        if depth > 5 {
            return;
        }
        let p = PathBuf::from(format!("/proc/{pid}"));
        let args = fs::read_to_string(p.join("cmdline")).unwrap_or_default();
        let args: Vec<_> = args.split_terminator('\0').collect();
        let name = fs::read_to_string(p.join("comm")).unwrap_or_default();
        // The pane shell can have suspended jobs. Only the foreground
        // process group can identify the current conversation.
        let stat = fs::read_to_string(p.join("stat")).unwrap_or_default();
        let fields: Vec<_> = stat
            .rsplit_once(") ")
            .map(|(_, tail)| tail.split_whitespace().take(6).collect())
            .unwrap_or_default();
        let foreground = fields.len() == 6 && fields[2] == fields[5];
        if foreground
            && let Some(app) = harness(name.trim())
                .or_else(|| args.first().and_then(|s| harness(s)))
                .or_else(|| {
                    if name.trim() == "node" {
                        args.get(1).and_then(|s| harness(s))
                    } else {
                        None
                    }
                })
        {
            self.app = app.into();
            for pair in args.windows(2) {
                if matches!(
                    pair[0],
                    "resume" | "--resume" | "--session" | "--session-id" | "-s" | "-r"
                ) && pair[1].len() >= 12
                {
                    self.ids.push(pair[1].into())
                }
            }
            for arg in &args {
                if let Some((flag, value)) = arg.split_once('=')
                    && matches!(flag, "--resume" | "--session" | "--session-id")
                    && value.len() >= 12
                {
                    self.ids.push(value.to_owned());
                }
            }
            if app == "claude" {
                let root = env::var_os("CLAUDE_CONFIG_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".claude"));
                if let Some(j) = json_meta(&root.join(format!("sessions/{pid}.json"))) {
                    self.ids.push(j.root().at(c"sessionId").into());
                }
            }
            if app == "codex" {
                for target in dir(&p.join("fd")).filter_map(|f| fs::read_link(f).ok()) {
                    if target
                        .parent()
                        .and_then(Path::file_name)
                        .is_some_and(|p| p == "thread-writer-locks")
                        && target.extension().is_some_and(|e| e == "lock")
                        && let Some(id) = target.file_stem().and_then(|s| s.to_str())
                        && id.len() == 36
                    {
                        self.ids.push(id.to_owned())
                    }
                    if target.extension().is_some_and(|e| e == "jsonl")
                        && let Some(id) = target.file_stem().and_then(|n| n.to_str())
                        && id.starts_with("rollout-")
                    {
                        self.ids.push(id.to_owned())
                    }
                }
            }
            // Node shims may launch a native CLI holding the actual rollout.
            if name.trim() != "node" {
                return;
            }
        }
        if matches!(name.trim(), "ssh" | "mosh-client" | "docker" | "tmux") {
            return;
        }
        if let Ok(children) = fs::read_to_string(p.join(format!("task/{pid}/children"))) {
            for child in children
                .split_whitespace()
                .take(16)
                .filter_map(|s| s.parse().ok())
            {
                self.inspect(child, home, depth + 1);
            }
        }
    }
}
fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn unique(mut ids: impl Iterator<Item = usize>) -> Option<usize> {
    let first = ids.next()?;
    ids.next().is_none().then_some(first)
}
fn resolve(choices: &[Choice], identity: &Identity, screen: &str) -> Option<usize> {
    if identity.app.is_empty() {
        return None;
    }
    let candidates: Vec<_> = choices
        .iter()
        .enumerate()
        .filter(|(_, c)| c.source.kind() == identity.app)
        .collect();
    let ids: Vec<_> = identity.ids.iter().filter(|s| s.len() >= 12).collect();
    if !ids.is_empty() {
        return unique(
            candidates
                .iter()
                .filter(|(_, c)| {
                    ids.iter().any(|id| {
                        c.source.id() == *id || c.source.id().ends_with(&format!("-{id}"))
                    })
                })
                .map(|(i, _)| *i),
        );
    }
    // Compare prompts as well as answers. The prompt is often all that's
    // visible while the next response is being generated. Never display it.
    let screen = normalized(screen);
    if screen.chars().count() < 20 {
        return None;
    }
    let chars: Vec<_> = screen.chars().collect();
    let fragments: Vec<String> = chars
        .windows(40)
        .step_by(6)
        .map(|s| s.iter().collect())
        .collect();
    let mut hits = Vec::new();
    for (i, c) in candidates {
        let samples = match &c.source {
            Source::Codex(p) => transcript(p, true, true),
            Source::Claude(p) => transcript(p, false, true),
            Source::OpenCode(db, id) => opencode(db, id, true),
            _ => continue,
        }
        .ok()?;
        if samples
            .iter()
            .rev()
            .filter(|s| !s.is_empty())
            .take(8)
            .any(|text| {
                let s = normalized(text);
                let len = s.chars().count();
                (len >= 20 && screen.contains(&s))
                    || (len >= 40 && fragments.iter().any(|part| s.contains(part)))
            })
        {
            hits.push(i);
            if hits.len() > 1 {
                return None;
            }
        }
    }
    unique(hits.into_iter())
}

pub fn discover(pane: Option<&str>, auto: bool) -> (Vec<Choice>, Option<usize>) {
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    let mut cwd = env::current_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut identity = Identity::default();
    let mut screen = String::new();
    let mut choices = vec![];
    if let Some(id) = pane {
        let info = output(
            "tmux",
            &[
                "display-message",
                "-p",
                "-t",
                id,
                "#{pane_pid}\t#{pane_current_command}\t#{pane_current_path}",
            ],
        );
        if let Ok(info) = info {
            let mut fields = info.trim_end_matches('\n').splitn(3, '\t');
            let pid = fields.next().and_then(|s| s.parse().ok());
            let name = fields.next().unwrap_or_default();
            if let Some(path) = fields.next() {
                cwd = path.to_owned()
            }
            if auto {
                identity.app = harness(name).unwrap_or_default().into();
                if let Some(pid) = pid {
                    identity.inspect(pid, &home, 0)
                }
                if identity.app.is_empty() || matches!(name, "ssh" | "mosh-client" | "docker") {
                    identity = Identity::default()
                } else if identity.ids.is_empty() {
                    screen =
                        output("tmux", &["capture-pane", "-p", "-J", "-t", id]).unwrap_or_default();
                }
            }
            choices.push(Choice {
                name: format!("tmux       {id}   Pane + scrollback"),
                source: Source::Pane(id.into()),
            });
        }
    }
    choices.push(Choice {
        name: "Clipboard         Copied text".into(),
        source: Source::Clipboard,
    });
    let mut sources = sessions(&home, &cwd);
    sources.sort_by_key(|c| c.source.kind() != identity.app);
    sources.extend(choices);
    let idx = if auto {
        resolve(&sources, &identity, &screen)
    } else {
        None
    };
    (sources, idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_id_matches_only_the_correct_harness() {
        let id = "12345678-1234-5678";
        let codex = Choice {
            name: "test".into(),
            source: Source::Codex(format!("rollout-2026-{id}.jsonl").into()),
        };
        let claude = Choice {
            name: "test".into(),
            source: Source::Claude(format!("{id}.jsonl").into()),
        };
        let who = Identity {
            app: "codex".into(),
            ids: vec![id.into()],
        };
        assert_eq!(resolve(&[claude.clone(), codex.clone()], &who, ""), Some(1));
        assert_eq!(resolve(&[claude], &who, ""), None);
        assert_eq!(resolve(&[codex.clone(), codex], &who, ""), None);
    }
    #[test]
    fn text_only() {
        let j=Json::parse(r#"[{"type":"text","text":"a"},{"type":"reasoning","text":"private"},{"type":"text","synthetic":true,"text":"hidden"},{"type":"text","text":"b"}]"#).unwrap();
        assert_eq!(parts(j.root(), "text"), "a\n\nb")
    }
}
