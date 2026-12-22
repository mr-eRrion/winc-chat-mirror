use super::*;
use crate::reader::Version;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, percent_encode};
use rusqlite::{Connection, ErrorCode, OpenFlags};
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
    let meta = db.symlink_metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let sid = session.file_name()?.to_str()?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let query = |path: &Path, flags| {
        let conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(Duration::from_millis(200))?;
        conn.query_row(
            "SELECT workspace_uris, coalesce(parent_conversation_id,'') <> '' OR coalesce(nesting_depth,0) > 0
             FROM conversation_summaries WHERE conversation_id = ?1",
            [sid],
            |row| Ok((row.get(0).unwrap_or(None), row.get(1)?)),
        )
    };
    match query(&db, flags) {
        Ok(row) => return Some(row),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::CannotOpen) => (),
        Err(_) => return None,
    }

    // macOS may reject a read-only WAL database after agy closes its last connection.
    // Only accept a lock-free read if the database stays unchanged and has no journals.
    let idle = || {
        ["db-wal", "db-shm", "db-journal"].iter().all(|ext| {
            db.with_extension(ext)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        }) && db
            .symlink_metadata()
            .is_ok_and(|m| Version::from(&m) == Version::from(&meta))
    };
    if !idle() {
        return None;
    }
    const URI_PATH: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'/');
    let encoded = percent_encode(db.as_os_str().as_encoded_bytes(), URI_PATH);
    let uri = format!("file:{encoded}?immutable=1");
    let row = query(Path::new(&uri), flags | OpenFlags::SQLITE_OPEN_URI).ok()?;
    idle().then_some(row)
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
