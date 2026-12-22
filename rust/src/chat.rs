mod agy;
mod claude;
mod codex;
mod gemini;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Instant,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Default)]
pub struct Message {
    pub text: String,
    pub done: bool,
    pub open: Option<(usize, Instant)>,
}

#[derive(Default)]
pub struct Turn {
    pub question: Option<Message>,
    pub answers: Vec<Message>,
    pub tools: Vec<(String, &'static str)>,
    pub section: String,
    pub deadline: Option<Instant>,
}

#[derive(Default)]
pub struct Chat {
    pub turns: Vec<Turn>,
    pub skipped: usize,
    pub diagnostic: String,
    pub activity: f64,
    pub questions: Vec<(String, u64, f64)>,
    pub revision: usize,
    pub agent: &'static str,
    session: Option<String>,
    children: HashMap<String, String>,
    last_block: HashMap<String, i64>,
    meta: Option<(String, Option<PathBuf>)>,
    seen: HashSet<String>,
    // Pair parallel representations by channel occurrence, never by visible text.
    counts: HashMap<(String, bool, usize), usize>,
    slots: HashMap<(bool, usize, usize), String>,
    aliases: HashMap<(bool, String), String>,
    lanes: HashSet<(String, bool, String)>,
    messages: HashMap<(bool, String), (usize, usize)>,
    calls: HashMap<String, (usize, usize)>,
    stream: Option<String>,
    offset: u64,
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn timestamp(v: &Value) -> f64 {
    if let Some(x) = v.as_f64().filter(|x| *x > 0. && *x < 1e14) {
        return if x > 1e11 { x / 1000. } else { x };
    }
    OffsetDateTime::parse(string(v), &Rfc3339).map_or(0., |t| t.unix_timestamp_nanos() as f64 / 1e9)
}
pub struct Filter<'a> {
    pub cwd: &'a Path,
    pub global: bool,
    pub locked: bool,
    pub summary: bool,
}

impl Chat {
    pub fn identified(&self) -> bool {
        !self.agent.is_empty()
    }

    pub fn bad(&mut self, offset: u64, reason: &str) {
        self.skipped += 1;
        self.diagnostic = format!("偏移 {offset} · {reason}");
    }

    fn finish(&mut self) {
        self.stream = None;
        if let Some(turn) = self.turns.last_mut() {
            for m in &mut turn.answers {
                if !m.done {
                    m.done = true;
                    turn.section.clear();
                    self.revision += 1
                }
            }
        }
    }

    fn message(&mut self, user: bool, key: String, text: &str, time: f64, done: bool, delta: bool) {
        if text.is_empty() {
            return;
        }
        let pos = if let Some(&pos) = self.messages.get(&(user, key.clone())) {
            pos
        } else {
            if user {
                self.finish();
                self.questions.push((key.clone(), self.offset, time));
                self.turns.push(Turn {
                    question: Some(Message::default()),
                    ..Default::default()
                });
            } else if self.turns.is_empty() {
                self.turns.push(Turn::default())
            }
            let i = self.turns.len() - 1;
            let j = self.turns[i].answers.len();
            if !user {
                self.turns[i].answers.push(Message::default())
            }
            self.messages.insert((user, key), (i, j));
            (i, j)
        };
        let turn = &mut self.turns[pos.0];
        let m = if user {
            turn.question.as_mut().unwrap()
        } else {
            &mut turn.answers[pos.1]
        };
        if delta {
            if m.done {
                return;
            }
            m.text += text;
        } else {
            if m.text == text && m.done == done {
                return;
            }
            m.text.clear();
            m.text += text;
        }
        m.done = done;
        turn.section.clear();
        self.activity = self.activity.max(time);
        self.revision += 1;
    }

    fn tool(&mut self, cid: &Value, name: &str, state: &'static str) {
        let Some(key) = id(cid) else { return };
        if self.turns.is_empty() {
            return;
        }
        let i = if let Some(&(i, j)) = self.calls.get(&key) {
            let old = &mut self.turns[i].tools[j].1;
            if *old == state {
                return;
            }
            *old = state;
            i
        } else {
            if name.is_empty() {
                return;
            }
            let i = self.turns.len() - 1;
            self.calls.insert(key, (i, self.turns[i].tools.len()));
            self.turns[i].tools.push((name.into(), state));
            i
        };
        self.turns[i].section.clear();
        self.revision += 1;
    }

    pub fn recheck_agy(&self, path: &Path, f: &Filter) -> Result<(), String> {
        self.check_dirs(&agy::workspaces(path)?, f)
    }
    fn check_dirs(&self, dirs: &[PathBuf], f: &Filter) -> Result<(), String> {
        if f.global || (dirs.is_empty() && f.locked) || dirs.iter().any(|d| d.starts_with(f.cwd)) {
            Ok(())
        } else if dirs.is_empty() {
            Err("工作区不匹配，未知归属，请指定 --session 或 --scope global".into())
        } else {
            Err("工作区不匹配，请显式使用 --scope global".into())
        }
    }

    pub fn feed(
        &mut self,
        path: &Path,
        row: &Value,
        offset: u64,
        f: &Filter,
    ) -> Result<(), String> {
        self.offset = offset;
        let t = string(&row["type"]);
        let p = &row["payload"];
        if t == "session_meta" && p.is_object() {
            if self.identified() && self.agent != "codex" {
                return Err("日志包含多个会话".into());
            }
            return self.metadata(p, f);
        }
        if !self.identified() {
            if row.get("step_index").is_some()
                && row.get("source").is_some()
                && row.get("created_at").is_some()
            {
                self.recheck_agy(path, f)?;
                self.agent = "agy";
            } else if let Some(sid) = id(&row["sessionId"]) {
                self.agent = if row.get("messages").is_some() || present(&row["projectHash"]) {
                    "gemini"
                } else if matches!(t, "assistant" | "user" | "attachment" | "system") {
                    if claude::child(row) || path.iter().any(|s| s == "subagents") {
                        return Err("Claude 子会话".into());
                    }
                    "claude"
                } else {
                    return Ok(());
                };
                self.session = Some(sid);
                self.check_dirs(directory(string(&row["cwd"]))?.as_slice(), f)?;
            } else {
                return Ok(());
            }
        }
        if let Some(sid) = &self.session
            && id(&row["sessionId"]).is_some_and(|s| s != *sid)
        {
            return Err("日志包含多个会话".into());
        }
        let mut event = id(&row["event_id"]).or_else(|| id(&row["uuid"]));
        if p.is_object() && event.is_none() {
            event = id(&p["event_id"]).or_else(|| id(&row["id"]));
        }
        if let Some(eid) = event
            && !self.seen.insert(eid)
        {
            return Ok(());
        }
        match self.agent {
            "codex" => self.codex(row, f.summary),
            "claude" => self.claude(row, f.summary),
            "agy" => self.agy(row, f.summary),
            "gemini" => self.gemini(row, f.summary),
            _ => unreachable!(),
        }
    }
}

fn present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
    }
}
fn directory(s: &str) -> Result<Option<PathBuf>, String> {
    if !s.starts_with('/') || s.contains('\0') {
        return Ok(None);
    }
    crate::storage::resolve(Path::new(s))
        .map(Some)
        .map_err(|_| "无法解析会话工作目录".into())
}
