use super::*;
use percent_encoding::percent_decode_str;
use rusqlite::{Connection, OpenFlags};
use std::time::Duration;

fn summary(path: &Path) -> Option<(Option<String>, bool)> {
    let logs = path.parent()?;
    let generated = logs.parent()?;
    let session = generated.parent()?;
    let brain = session.parent()?;
    if !logs.ends_with("logs")
        || !generated.ends_with(".system_generated")
        || !brain.ends_with("brain")
    {
        return None;
    }
    let db = brain.parent()?.join("conversation_summaries.db");
    if !db.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .ok()?;
    conn.busy_timeout(Duration::from_millis(200)).ok()?;
    conn.query_row("SELECT workspace_uris, coalesce(parent_conversation_id,'') <> '' OR coalesce(nesting_depth,0) > 0
                    FROM conversation_summaries WHERE conversation_id = ?1", [session.file_name()?.to_str()?],
        |row| Ok((row.get(0).unwrap_or(None),row.get(1)?))).ok()
}

fn local_path(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let raw = if let Some(authority) = rest.strip_prefix("//") {
        let index = authority.find('/')?;
        if !matches!(&authority[..index], "" | "localhost") {
            return None;
        }
        &authority[index..]
    } else {
        rest
    };
    let path = percent_decode_str(raw.split(['?', '#']).next()?)
        .decode_utf8()
        .ok()?;
    directory(&path).ok().flatten()
}

pub(super) fn workspaces(path: &Path) -> Result<Vec<PathBuf>, String> {
    let raw = match summary(path) {
        Some((_, true)) => return Err("Antigravity 子会话".into()),
        Some((Some(raw), false)) => raw,
        _ => return Ok(vec![]),
    };
    let uris: Vec<Value> = serde_json::from_str(&raw).unwrap_or_default();
    Ok(uris.iter().filter_map(|v| local_path(string(v))).collect())
}

impl Chat {
    pub(super) fn agy(&mut self, row: &Value, summary: bool) -> Result<(), String> {
        if present(&row["parent_conversation_id"]) || present(&row["is_subagent"]) {
            return Err("Antigravity 子会话".into());
        }
        let Some(mid) = id(&row["step_index"]) else {
            self.bad(self.offset, "缺少步骤编号");
            return Ok(());
        };
        let time = timestamp(&row["created_at"]);
        let mut text = string(&row["content"]);
        match (string(&row["type"]), string(&row["source"])) {
            ("USER_INPUT", "USER_EXPLICIT") => {
                if let Some((_, rest)) = text.split_once("<USER_REQUEST>") {
                    let Some((body, _)) = rest.split_once("</USER_REQUEST>") else {
                        self.bad(self.offset, "提问被截断");
                        return Ok(());
                    };
                    text = body.trim_matches('\n');
                } else if text.contains("<ADDITIONAL_METADATA>") {
                    self.bad(self.offset, "缺少提问");
                    return Ok(());
                }
                self.message(true, mid, text, time, true, false);
            }
            ("PLANNER_RESPONSE", "MODEL") => {
                self.message(
                    false,
                    mid.clone(),
                    text,
                    time,
                    row["status"] == "DONE",
                    false,
                );
                if summary && let Some(calls) = row["tool_calls"].as_array() {
                    for (i, call) in calls.iter().enumerate() {
                        self.tool(
                            &Value::String(format!("{mid}-{i}")),
                            string(&call["name"]),
                            "未知",
                        );
                    }
                }
            }
            ("SYSTEM_MESSAGE" | "GENERIC", _) => (),
            _ => self.bad(self.offset, "未知记录"),
        }
        Ok(())
    }
}
