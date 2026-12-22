use super::*;
fn context(s: &str) -> bool {
    [
        "# AGENTS.md instructions",
        "<environment_context>",
        "<permissions instructions>",
        "<turn_aborted>",
        "<subagent_notification>",
        "<collaboration_mode>",
        "<instructions>",
        "<skill>",
        "<user_instructions>",
        "<codex_internal_context",
    ]
    .iter()
    .any(|p| s.trim_start().starts_with(p))
}

impl Chat {
    pub(super) fn metadata(&mut self, p: &Value, f: &Filter) -> Result<(), String> {
        let source = &p["source"];
        if ["subagent", "sub_agent"]
            .iter()
            .any(|k| source == *k || source.get(*k).is_some())
            || ["parent_thread_id", "subagent_type", "agent_role"]
                .iter()
                .any(|k| !p[*k].is_null() && p[*k] != "")
        {
            return Err("Codex 子会话".into());
        }
        let cwd = Path::new(string(&p["cwd"]));
        let cwd = if cwd.is_absolute() {
            Some(crate::storage::resolve(cwd).map_err(|_| "无法解析会话目录")?)
        } else {
            None
        };
        if !f.global && !cwd.as_ref().map_or(f.locked, |d| d.starts_with(f.cwd)) {
            return Err("工作区不匹配，请显式使用 --scope global".into());
        }
        let meta = (
            id(&p["id"])
                .or_else(|| id(&p["session_id"]))
                .unwrap_or_default(),
            cwd,
        );
        if self.meta.as_ref().is_some_and(|old| old != &meta) {
            return Err("日志包含多个会话".into());
        }
        self.meta = Some(meta);
        self.agent = "codex";
        Ok(())
    }

    fn blocks(&mut self, v: &Value, response: bool) -> String {
        if let Some(s) = v.as_str() {
            return s.to_owned();
        }
        let mut text = String::new();
        let Some(parts) = v.as_array() else {
            self.bad(self.offset, "缺少正文");
            return text;
        };
        for b in parts {
            let k = string(&b["type"]);
            if (if response {
                matches!(k, "text" | "input_text" | "output_text")
            } else {
                matches!(k, "Text" | "text")
            }) && let Some(t) = b["text"].as_str()
            {
                text += t
            } else {
                self.bad(self.offset, "非文本块")
            }
        }
        text
    }

    fn visible(
        &mut self,
        lane: &str,
        user: bool,
        text: &str,
        mid: Option<String>,
        time: f64,
        done: bool,
    ) {
        if text.is_empty() || user && context(text) {
            return;
        }
        // A correction to an older answer may arrive during another stream.
        if let Some(ref id) = mid
            && let Some(key) = self.aliases.get(&(user, id.clone()))
            && let Some(&(turn, _)) = self.messages.get(&(user, key.clone()))
            && turn + 1 < self.turns.len()
        {
            self.message(user, key.clone(), text, time, done, false);
            return;
        }
        let stream = self.stream.take().filter(|_| !user);
        let original = mid
            .clone()
            .filter(|id| stream.as_ref().is_some_and(|s| s != id));
        let mid = stream.or(mid);
        let alias = mid
            .as_ref()
            .and_then(|s| self.aliases.get(&(user, s.clone())).cloned());
        let repeated = mid
            .as_ref()
            .is_some_and(|s| !self.lanes.insert((lane.into(), user, s.clone())));
        let key = if repeated {
            alias.unwrap()
        } else {
            let turn = if user { 0 } else { self.questions.len() };
            let count = self.counts.entry((lane.into(), user, turn)).or_default();
            *count += 1;
            let key = self
                .slots
                .entry((user, turn, *count))
                .or_insert_with(|| {
                    alias
                        .or(mid.clone())
                        .unwrap_or_else(|| format!("byte-{}", self.offset))
                })
                .clone();
            if let Some(mid) = mid {
                self.aliases.insert((user, mid), key.clone());
            }
            key
        };
        if let Some(id) = original {
            self.aliases.insert((user, id.clone()), key.clone());
            self.lanes.insert((lane.into(), user, id));
        }
        self.message(user, key, text, time, done, false)
    }

    pub(super) fn codex(&mut self, row: &Value, summary: bool) -> Result<(), String> {
        let offset = self.offset;
        let p = &row["payload"];
        let t = string(&row["type"]);
        let time = timestamp(&row["timestamp"]);
        let state = |fail: bool| if fail { "失败" } else { "已结束" };
        match (t, string(&p["type"])) {
            ("event_msg", "task_complete" | "turn_aborted" | "turn_complete") => self.finish(),
            ("event_msg", "agent_message_delta" | "agent_message_content_delta") => {
                let mid = id(&p["message_id"])
                    .or_else(|| id(&p["item_id"]))
                    .or_else(|| self.stream.clone())
                    .unwrap_or_else(|| format!("stream-{offset}"));
                let mid = self
                    .aliases
                    .get(&(false, mid.clone()))
                    .cloned()
                    .unwrap_or(mid);
                if let Some(&(i, j)) = self.messages.get(&(false, mid.clone()))
                    && self.turns[i].answers[j].done
                {
                    return Ok(());
                }
                self.stream = Some(mid.clone());
                self.aliases
                    .entry((false, mid.clone()))
                    .or_insert_with(|| mid.clone());
                self.message(false, mid, string(&p["delta"]), time, false, true)
            }
            ("event_msg", "user_message" | "agent_message" | "item_completed") => {
                let item = if p["type"] == "item_completed" {
                    &p["item"]
                } else {
                    p
                };
                match string(&item["type"]) {
                    lane @ ("UserMessage" | "user_message" | "AgentMessage" | "agent_message") => {
                        let user = matches!(lane, "UserMessage" | "user_message");
                        let text = item["message"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| self.blocks(&item["content"], false));
                        self.visible(
                            lane,
                            user,
                            &text,
                            id(&item["message_id"]).or_else(|| id(&item["id"])),
                            time,
                            item["status"] != "in_progress",
                        )
                    }
                    "CommandExecution" if summary => self.tool(
                        &item["id"],
                        "command",
                        state(item["exit_code"].as_i64().unwrap_or(0) != 0),
                    ),
                    "McpToolCall" if summary => self.tool(
                        &item["id"],
                        string(&item["tool"]),
                        state(!item["error"].is_null()),
                    ),
                    _ => (),
                }
            }
            ("event_msg", k @ ("exec_command_begin" | "exec_command_end")) => {
                if summary {
                    self.tool(
                        &p["call_id"],
                        "command",
                        if k.ends_with("begin") {
                            "运行中"
                        } else {
                            state(p["exit_code"].as_i64().unwrap_or(0) != 0)
                        },
                    )
                }
            }
            ("response_item", "message") => {
                if matches!(string(&p["role"]), "user" | "assistant") {
                    let text = self.blocks(&p["content"], true);
                    self.visible(
                        t,
                        p["role"] == "user",
                        &text,
                        id(&p["id"]),
                        time,
                        p["status"] != "in_progress",
                    )
                }
            }
            ("response_item", "function_call" | "custom_tool_call") => {
                if summary {
                    self.tool(&p["call_id"], string(&p["name"]), "运行中")
                }
            }
            ("response_item", "function_call_output" | "custom_tool_call_output") => {
                if summary {
                    self.tool(&p["call_id"], "", state(p["is_error"] == true))
                }
            }
            ("response_item", "reasoning" | "additional_tools")
            | (
                "event_msg",
                "task_started"
                | "token_count"
                | "thread_settings_applied"
                | "agent_reasoning"
                | "agent_reasoning_delta"
                | "item_started",
            )
            | ("turn_context" | "world_state" | "token_usage_record" | "compacted", _) => (),
            _ => self.bad(offset, "未知记录"),
        }
        Ok(())
    }
}
