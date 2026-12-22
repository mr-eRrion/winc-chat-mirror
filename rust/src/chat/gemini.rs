use super::*;

impl Chat {
    pub(super) fn gemini(&mut self, row: &Value, summary: bool) -> Result<(), String> {
        if let Some(messages) = row.get("messages") {
            let messages = messages.as_array().ok_or("无效 Gemini 快照")?;
            self.check_gemini(row)?;
            for (index, msg) in messages.iter().enumerate() {
                self.offset = index as u64;
                if !msg.is_object() || msg.get("messages").is_some() {
                    return Err("无效 Gemini 消息".into());
                }
                self.gemini_message(msg, summary)?;
            }
            return Ok(());
        }
        self.gemini_message(row, summary)
    }

    fn check_gemini(&self, row: &Value) -> Result<(), String> {
        if row["kind"] == "subagent" || present(&row["subagentMetadata"]) {
            return Err("Gemini 子会话".into());
        }
        if row.get("$rewindTo").is_some()
            || row.get("$patch").is_some()
            || row["$set"].get("messages").is_some()
        {
            return Err("暂不支持 Gemini 分支或补丁".into());
        }
        Ok(())
    }

    fn gemini_message(&mut self, row: &Value, summary: bool) -> Result<(), String> {
        self.check_gemini(row)?;
        let user = match string(&row["type"]) {
            "user" => true,
            "gemini" => false,
            "" => return Ok(()),
            _ => {
                self.bad(self.offset, "未知记录");
                return Ok(());
            }
        };
        let content = if present(&row["displayContent"]) {
            &row["displayContent"]
        } else {
            &row["content"]
        };
        let mut text = String::new();
        match content {
            Value::String(s) => text += s,
            Value::Array(parts) => {
                for part in parts {
                    if !present(&part["thought"])
                        && let Some(s) = part["text"].as_str()
                    {
                        text += s;
                    } else {
                        self.bad(self.offset, "非文本块");
                    }
                }
            }
            _ => (),
        }
        let mid = id(&row["id"]).unwrap_or_else(|| self.offset.to_string());
        self.message(user, mid, &text, timestamp(&row["timestamp"]), user, false);
        if summary && let Some(calls) = row["toolCalls"].as_array() {
            for call in calls {
                let state = match string(&call["status"]) {
                    "success" => "已结束",
                    "error" => "失败",
                    _ => "未知",
                };
                self.tool(&call["id"], string(&call["name"]), state);
            }
        }
        Ok(())
    }
}
