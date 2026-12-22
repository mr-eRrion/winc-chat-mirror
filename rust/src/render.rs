use crate::chat::{Chat, Message, Turn};
use std::time::{Duration, Instant};

pub const MARKER: &str = "<!-- winc-chat-mirror:v1 -->\n\n";

fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            _ => {
                if r"\`*_{}[]()#+.!|~$-".contains(c) {
                    out.push('\\')
                }
                out.push(c)
            }
        }
    }
    out
}
fn title(s: &str) -> String {
    let line = s
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("未命名提问")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if line.starts_with('`') || line.starts_with("~~~") {
        return "代码问题".into();
    }
    if line.starts_with("$$")
        || line.starts_with(r"\[")
        || line.starts_with(r"\(") && line.ends_with(r"\)")
        || line
            .strip_prefix('$')
            .and_then(|s| s.strip_suffix('$'))
            .is_some_and(|s| !s.is_empty() && !s.contains('$'))
    {
        return "公式问题".into();
    }
    plain(&line.chars().take(48).collect::<String>())
}
fn run(s: &[u8], b: u8) -> usize {
    s.iter().take_while(|&&c| c == b).count()
}

fn unfinished(s: &str) -> Option<usize> {
    if !s.contains(['`', '~', '$', '\\']) {
        return None;
    }
    let mut fence = None;
    let mut math = None;
    let mut start = 0;
    for raw in s.split_inclusive('\n') {
        let offset = start;
        start += raw.len();
        let b = raw.trim_end_matches('\n').as_bytes();
        let n = run(b, b' ');
        if n <= 3
            && let Some(&ch @ (b'`' | b'~')) = b.get(n)
        {
            let len = run(&b[n..], ch);
            let rest = &b[n + len..];
            if let Some((old, size, _)) = fence {
                if ch == old && len >= size && rest.iter().all(u8::is_ascii_whitespace) {
                    fence = None
                }
                continue;
            }
            if math.is_none() && len >= 3 && (ch == b'~' || !rest.contains(&ch)) {
                fence = Some((ch, len, offset));
                continue;
            }
        }
        if fence.is_some() {
            continue;
        }
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'`' {
                let len = run(&b[i..], b'`');
                i += len;
                let mut j = i;
                while j < b.len() {
                    let k = run(&b[j..], b'`');
                    j += k.max(1);
                    if k == len {
                        i = j;
                        break;
                    }
                }
            } else if i + 1 < b.len() && (b[i] == b'\\' || &b[i..i + 2] == b"$$") {
                let tok = &b[i..i + 2];
                if let Some((end, _)) = math {
                    if tok == end {
                        math = None
                    }
                } else if tok == b"$$" || tok == br"\[" {
                    math = Some((if tok == b"$$" { b"$$" } else { br"\]" }, offset + i))
                }
                i += 2
            } else {
                i += 1
            }
        }
    }
    fence
        .map(|(_, _, pos)| pos)
        .or_else(|| math.map(|(_, pos)| pos))
}

fn body(m: &mut Message, now: Instant, deadline: &mut Option<Instant>) -> String {
    let s = m.text.replace("\r\n", "\n").replace('\r', "\n");
    let Some(pos) = unfinished(&s) else {
        m.open = None;
        return s;
    };
    if !m.done {
        let since = m.open.filter(|(p, _)| *p == pos).map_or(now, |(_, t)| t);
        m.open = Some((pos, since));
        *deadline = (*deadline).max(Some(since + Duration::from_secs(2)));
    }
    let (prefix, tail) = s.split_at(pos);
    let len = tail
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
        .max(2)
        + 1;
    let fence = "`".repeat(len);
    let gap = if pos > 0 { "\n\n" } else { "" };
    format!("{prefix}{gap}{fence}text\n{tail}\n{fence}")
}

fn section(agent: &str, t: &mut Turn, n: usize, now: Instant) {
    t.deadline = None;
    let (q, label) = if let Some(m) = &mut t.question {
        (body(m, now, &mut t.deadline), title(&m.text))
    } else {
        ("缺少提问记录".into(), "缺少提问记录".into())
    };
    let s = &mut t.section;
    *s = format!("## Q{n} · [{agent}] {label}\n\n> [!NOTE]");
    for line in q.split('\n') {
        *s += "\n>";
        if !line.is_empty() {
            *s += " ";
            *s += line
        }
    }
    if t.answers.is_empty() {
        *s += "\n\n等待回答"
    }
    for a in &mut t.answers {
        *s += "\n\n";
        *s += &body(a, now, &mut t.deadline)
    }
    if !t.tools.is_empty() {
        *s += "\n\n**工具**\n";
        for (name, state) in &t.tools {
            let label = plain(&name.split_whitespace().collect::<Vec<_>>().join(" "));
            *s += &format!("\n- {label} · {state}");
        }
    }
}

pub fn prepare(chat: &mut Chat, order: &str, now: Instant) -> Option<Instant> {
    let skip = if order == "latest" {
        chat.turns.len().saturating_sub(1)
    } else {
        0
    };
    let mut deadline = None;
    for (i, t) in chat.turns.iter_mut().enumerate().skip(skip) {
        if t.section.is_empty() {
            section(chat.agent, t, i + 1, now)
        }
        deadline = deadline.max(t.deadline);
    }
    deadline
}

pub fn page(chat: &Chat, order: &str) -> String {
    let turns = &chat.turns;
    let mut s = String::from(MARKER);
    for i in 0..turns.len() {
        let j = if order == "chronological" {
            i
        } else {
            turns.len() - 1 - i
        };
        if i > 0 {
            s += "\n\n---\n\n"
        }
        s += &turns[j].section;
        if order == "latest" {
            break;
        }
    }
    s.push('\n');
    s
}

#[test]
fn delimiters() {
    for s in [
        "`$$`",
        "~~~~\n$$\n~~~~~",
        "\\$$",
        "$1",
        r"\[x\]",
        "```\n~~~\n```",
    ] {
        assert_eq!(unfinished(s), None)
    }
    for s in ["````\n```", "~~~\n```", "$$x", r"\[x"] {
        assert_eq!(unfinished(s), Some(0))
    }
    assert_eq!(title("  \n **a**"), r"\*\*a\*\*");
}
