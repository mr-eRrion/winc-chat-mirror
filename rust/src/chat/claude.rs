use super::*;

pub(super) fn child(row: &Value) -> bool {
    present(&row["isSidechain"]) || present(&row["agentId"])
}

impl Chat {
    pub(super) fn claude(&mut self, row: &Value, summary: bool) -> Result<(), String> {
        if child(row) || present(&row["isMeta"]) || present(&row["isCompactSummary"]) {
            return Ok(());
        }
        let role = string(&row["type"]);
        if role == "system" && row["subtype"] == "turn_duration" {
            self.finish();
        }
        if !matches!(role, "user" | "assistant") {
            return Ok(());
        }
        let user = role == "user";
        let m = &row["message"];
        if !m.is_object() || m.get("role").is_some_and(|r| r != role) {
            self.bad(self.offset, "无效消息");
            return Ok(());
        }
        let mut text = String::new();
        match &m["content"] {
            Value::String(s) => text.push_str(s),
            Value::Array(parts) => {
                for b in parts {
                    match string(&b["type"]) {
                        "text" => text += string(&b["text"]),
                        "tool_use" if summary => self.tool(&b["id"], string(&b["name"]), "运行中"),
                        "tool_result" if summary => self.tool(
                            &b["tool_use_id"],
                            "",
                            if present(&b["is_error"]) {
                                "失败"
                            } else {
                                "已结束"
                            },
                        ),
                        "thinking" | "redacted_thinking" | "tool_use" | "tool_result" => (),
                        _ => self.bad(self.offset, "未知块"),
                    }
                }
            }
            _ => self.bad(self.offset, "缺少正文"),
        }
        if user
            && (present(&row["toolUseResult"])
                || [
                    "<local-command-",
                    "<command-name>",
                    "<command-message>",
                    "<task-notification>",
                    "<system-reminder>",
                    "<teammate-message",
                    "<bash-stdout>",
                ]
                .iter()
                .any(|s| text.trim_start().starts_with(s)))
        {
            return Ok(());
        }
        if !text.is_empty() {
            let mid = id(&m["id"])
                .or_else(|| id(&row["uuid"]))
                .unwrap_or_else(|| self.offset.to_string());
            if let Some(parent) = id(&row["parentUuid"])
                && *self.children.entry(parent).or_insert_with(|| mid.clone()) != mid
            {
                return Err("Claude 存在并行分支，无法确定主线".into());
            }
            // Blocks of one reply share an ID. A snapshot replaces its previous text.
            let delta = match row["apiBlockIndex"].as_i64() {
                Some(index) => self
                    .last_block
                    .insert(mid.clone(), index)
                    .is_some_and(|old| index > old),
                None => {
                    self.last_block.remove(&mid);
                    false
                }
            };
            self.message(
                user,
                mid,
                &text,
                timestamp(&row["timestamp"]),
                user || present(&m["stop_reason"]),
                delta,
            );
        }
        if !user && matches!(string(&m["stop_reason"]), "end_turn" | "stop_sequence") {
            self.finish();
        }
        Ok(())
    }
}
