use crate::{
    Options,
    chat::Filter,
    reader::{Reader, Version},
    render::{self, MARKER},
    storage::Publisher,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Baseline {
    version: Version,
    complete_bytes: u64,
    questions: HashSet<String>,
}
impl Baseline {
    fn from(reader: &Reader) -> Self {
        Self {
            version: reader.version.unwrap(),
            complete_bytes: reader.complete_bytes(),
            questions: reader.chat.questions.iter().map(|q| q.0.clone()).collect(),
        }
    }
}

pub type Targets = HashMap<PathBuf, (u64, u64)>;

const AGY_FULL: &str = "transcript_full.jsonl";
const AGY_SHORT: &str = "transcript.jsonl";

fn agy_sibling(path: &Path) -> Option<PathBuf> {
    if !path.parent()?.ends_with(".system_generated/logs") {
        return None;
    }
    match path.file_name()?.to_str()? {
        AGY_FULL => Some(path.with_file_name(AGY_SHORT)),
        AGY_SHORT => Some(path.with_file_name(AGY_FULL)),
        _ => None,
    }
}

pub struct Root {
    dir: PathBuf,
    // A literal directory component or "*" for one level. Codex recurses.
    layout: &'static [&'static str],
    source: &'static str,
}

pub fn agy_root(home: &Path) -> Root {
    Root {
        dir: home.join(".gemini/antigravity-cli/brain"),
        layout: &["*", ".system_generated", "logs"],
        source: "agy",
    }
}

pub fn roots(home: &Path) -> io::Result<Vec<Root>> {
    let config = |name: &str, default: &str| {
        std::path::absolute(
            std::env::var_os(name).map_or_else(|| home.join(default), PathBuf::from),
        )
    };
    Ok(vec![
        Root {
            dir: config("CODEX_HOME", ".codex")?.join("sessions"),
            layout: &[],
            source: "codex",
        },
        Root {
            dir: config("CLAUDE_CONFIG_DIR", ".claude")?.join("projects"),
            layout: &["*"],
            source: "claude",
        },
        agy_root(home),
        Root {
            dir: home.join(".gemini/tmp"),
            layout: &["*", "chats"],
            source: "gemini",
        },
    ])
}

fn discover(
    dir: &Path,
    source: &str,
    layout: &[&str],
    files: &mut Vec<(PathBuf, Version)>,
    targets: &mut Targets,
) -> io::Result<()> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() {
        return Ok(());
    }
    use std::os::unix::fs::MetadataExt;
    targets.insert(dir.to_owned(), (m.dev(), m.ino()));
    if source == "agy" && layout.is_empty() {
        // Both files describe the same steps. The short log elides long messages.
        for name in [AGY_FULL, AGY_SHORT] {
            let path = dir.join(name);
            match path.symlink_metadata() {
                Ok(m) if m.is_file() && m.len() == 0 => {
                    targets.insert(path, (m.dev(), m.ino()));
                }
                Ok(m) if m.is_file() => {
                    files.push((path, Version::from(&m)));
                    break;
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => (),
            }
        }
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_dir() {
            if source == "codex" {
                discover(&path, source, layout, files, targets)?;
            } else if let Some((head, rest)) = layout.split_first()
                && (*head == "*" || entry.file_name() == *head)
            {
                discover(&path, source, rest, files, targets)?;
            }
        } else if ty.is_file() && layout.is_empty() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if match source {
                "gemini" => {
                    name.starts_with("session-")
                        && (name.ends_with(".json") || name.ends_with(".jsonl"))
                }
                _ => name.ends_with(".jsonl"),
            } {
                files.push((path, Version::from(&entry.metadata()?)));
            }
        }
    }
    Ok(())
}

pub struct Watch {
    pub opts: Options,
    pub publisher: Publisher,
    pub order: String,
    roots: Vec<Root>,
    pub current: Option<PathBuf>,
    reader: Reader,
    known: HashMap<PathBuf, Baseline>,
    errors: HashMap<PathBuf, String>,
    threshold: f64,
    dirty: bool,
    last: Option<Instant>,
    pub due: Option<Instant>,
    pub failure: String,
    pub fallback: String,
    failures: u32,
}

impl Watch {
    pub fn new(opts: Options, publisher: Publisher, roots: Vec<Root>) -> Self {
        Self {
            order: opts.order.clone(),
            current: opts
                .session
                .clone()
                .or_else(|| opts.initial_session.clone()),
            opts,
            publisher,
            roots,
            reader: Reader::default(),
            known: HashMap::new(),
            errors: HashMap::new(),
            threshold: 0.,
            dirty: true,
            last: None,
            due: None,
            failure: String::new(),
            fallback: String::new(),
            failures: 0,
        }
    }

    fn filter(&self) -> Filter<'_> {
        self.opts.filter()
    }
    pub fn update(&mut self, starting: bool) -> io::Result<()> {
        let Some(path) = self.current.as_ref() else {
            return Ok(());
        };
        let old = self.reader.version;
        let count = self.reader.chat.questions.len();
        match self.reader.read(path, &self.opts.filter()) {
            Ok(changed) => {
                self.errors.remove(path);
                if changed && !self.reader.chat.turns.is_empty() {
                    self.dirty = true;
                    let wall = wall();
                    if old.is_some() {
                        for q in self.reader.chat.questions.iter().skip(count) {
                            self.threshold = self.threshold.max(if q.2 > 0. { q.2 } else { wall });
                        }
                    }
                }
            }
            Err(e) => {
                if starting {
                    return Err(e);
                }
                self.errors.insert(path.clone(), e.to_string());
                // Retry from the beginning after an interrupted read.
                self.reader.version = None;
            }
        }
        Ok(())
    }

    pub fn scan(&mut self, starting: bool) -> io::Result<Targets> {
        let mut targets = Targets::new();
        if let Some(path) = &self.current {
            use std::os::unix::fs::MetadataExt;
            for p in [path.parent().unwrap(), path] {
                if let Ok(m) = p.symlink_metadata()
                    && !m.is_symlink()
                {
                    targets.insert(p.to_owned(), (m.dev(), m.ino()));
                }
            }
            if self.opts.session.is_some() {
                return Ok(targets);
            }
        }
        let now = wall();
        let mut files = Vec::new();
        let had_errors = !self.errors.is_empty();
        self.errors.retain(|p, _| Some(p) == self.current.as_ref());
        for root in &self.roots {
            let result = root
                .dir
                .canonicalize()
                .and_then(|dir| discover(&dir, root.source, root.layout, &mut files, &mut targets));
            if let Err(e) = result
                && e.kind() != io::ErrorKind::NotFound
            {
                self.errors.insert(root.dir.clone(), e.to_string());
            }
        }
        let mut next = HashMap::new();
        let mut best: Option<(f64, PathBuf, Reader)> = None;
        for (path, v) in files {
            if v.wall() >= now - 1800. || Some(&path) == self.current.as_ref() {
                targets.insert(path.clone(), (v.identity.0, v.identity.1));
            }
            if Some(&path) == self.current.as_ref() {
                continue;
            }
            let snapshot = path.extension().is_some_and(|ext| ext == "json");
            // A late full log replaces the active transcript without a new question.
            let sibling = agy_sibling(&path);
            let replacing = sibling.is_some() && sibling == self.current;
            let prev = self
                .known
                .remove(&path)
                .or_else(|| self.known.remove(sibling.as_ref()?));
            if let Some(b) = prev.as_ref()
                && b.version == v
            {
                next.insert(path, prev.unwrap());
                continue;
            }
            if starting && !replacing && !snapshot && v.wall() < now - 1800. {
                next.insert(
                    path,
                    Baseline {
                        version: v,
                        complete_bytes: v.size,
                        questions: HashSet::new(),
                    },
                );
                continue;
            }
            let mut r = Reader::default();
            if let Err(e) = r.read(&path, &self.filter()) {
                let error = e.to_string();
                // The summary row can appear after the first user request.
                if error.contains("未知归属") && sibling.is_some() && v.wall() >= now - 30. {
                    continue;
                }
                if !error.contains("子会话") && !error.contains("工作区不匹配") {
                    self.errors.insert(path.clone(), error);
                    // A partially rewritten snapshot must not turn old questions into new ones.
                    if let Some(baseline) = prev {
                        next.insert(path, baseline);
                    }
                } else {
                    next.insert(
                        path,
                        Baseline {
                            version: v,
                            complete_bytes: v.size,
                            questions: HashSet::new(),
                        },
                    );
                }
                continue;
            }
            let rank = if replacing {
                if r.chat.activity < self.reader.chat.activity {
                    continue;
                }
                self.threshold
                    .max(r.chat.questions.last().map_or(0., |q| q.2))
            } else if starting {
                if r.chat.activity > 0. {
                    r.chat.activity
                } else {
                    v.wall()
                }
            } else {
                r.chat
                    .questions
                    .iter()
                    .filter(|(id, off, _)| {
                        prev.as_ref().is_none_or(|b| {
                            !b.questions.contains(id)
                                && (snapshot
                                    || b.version.identity != v.identity
                                    || v.size < b.version.size
                                    || *off >= b.complete_bytes)
                        })
                    })
                    .map(|q| if q.2 > 0. { q.2 } else { now })
                    .fold(0., f64::max)
            };
            next.insert(path.clone(), Baseline::from(&r));
            let eligible = if starting {
                self.current.is_none() && rank >= now - 1800.
            } else {
                rank > self.threshold
                    || (self.current.is_none() && rank > 0. && rank >= self.threshold.floor())
            };
            if !r.chat.turns.is_empty()
                && (replacing || eligible)
                && best
                    .as_ref()
                    .is_none_or(|(t, p, _)| rank > *t || rank == *t && path < *p)
            {
                best = Some((rank, path, r));
            }
        }
        if let Some((rank, path, r)) = best {
            if path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && Some(Version::from(&m)) == r.version)
            {
                if let Some(old) = self.current.take()
                    && self.reader.version.is_some()
                    && agy_sibling(&path).as_ref() != Some(&old)
                {
                    next.insert(old, Baseline::from(&self.reader));
                }
                next.remove(&path);
                self.current = Some(path);
                self.reader = r;
                self.threshold = rank;
                self.last = None;
                self.due = None;
                self.dirty = true;
                self.failures = 0;
                self.failure.clear();
            } else {
                next.remove(&path);
            }
        } else if starting {
            self.threshold = now
        }
        if self.current.is_none() && had_errors == self.errors.is_empty() {
            self.dirty = true
        }
        self.known = next;
        Ok(targets)
    }

    pub fn flush(&mut self, force: bool) {
        // A rejected batch may already have parsed rows preceding a branch.
        // Keep the published page until a complete replay succeeds.
        if self
            .current
            .as_ref()
            .is_some_and(|p| self.errors.contains_key(p))
            && self.reader.version.is_none()
        {
            self.due = None;
            return;
        }
        if !force && !self.dirty {
            return;
        }
        let now = Instant::now();
        if !force && !self.failure.is_empty() && self.due.is_some_and(|t| now < t) {
            return;
        }
        let interval = if self.events() {
            self.opts.interval
        } else {
            400
        };
        let chat = &mut self.reader.chat;
        let mut deferred = false;
        self.due = None;
        let page = if chat.turns.is_empty() {
            if !self.errors.is_empty() {
                format!("{MARKER}来源异常，详见 status\n")
            } else {
                format!("{MARKER}等待会话\n")
            }
        } else {
            let deadline = render::prepare(chat, &self.order, now);
            let throttle = self.last.map(|t| t + Duration::from_millis(interval));
            if !force && let Some(at) = deadline.max(throttle).filter(|t| *t > now) {
                self.due = Some(at);
                if self.last.is_some() {
                    return;
                }
                deferred = true;
                format!("{MARKER}等待完整内容\n")
            } else {
                render::page(chat, &self.order)
            }
        };
        match self.publisher.publish(&page) {
            Ok(changed) => {
                if changed || self.last.is_none() {
                    self.last = Some(now)
                }
                self.dirty = deferred;
                self.failure.clear();
                self.failures = 0;
            }
            Err(e) => {
                self.failure = e.to_string();
                self.dirty = true;
                self.due =
                    Some(now + Duration::from_millis((400 << self.failures.min(5)).min(10000)));
                self.failures += 1;
            }
        }
    }

    pub fn events(&self) -> bool {
        self.opts.schedule == "event" && self.fallback.is_empty()
    }
    pub fn status(&self) -> Value {
        let mut error = self.failure.clone();
        if error.is_empty()
            && let Some((p, e)) = self.errors.iter().next()
        {
            error = format!("{} · {e}", p.display())
        }
        let status = if !error.is_empty() || !self.fallback.is_empty() {
            "降级"
        } else if self.reader.chat.turns.is_empty() {
            "等待会话"
        } else {
            "运行"
        };
        json!({"status":status,"pid":std::process::id(),"source":self.current,"out":self.publisher.path,
            "order":self.order,"scope":self.opts.scope,"published":self.publisher.last,
            "skipped":self.reader.chat.skipped,"diagnostic":self.reader.chat.diagnostic,"error":error,
            "schedule":if self.events(){format!("event {} ms",self.opts.interval)}else{format!("poll 400 ms {}",self.fallback)},
            "write_failed":!self.failure.is_empty(),"config":self.opts.config()})
    }
}

fn wall() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
