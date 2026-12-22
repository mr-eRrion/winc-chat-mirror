# winc-chat-mirror

在终端里照常使用 CLI Agent，在 Winc 里打开一份随日志更新的 Markdown。镜像器只读本机文件，无需 API 密钥，不会调用模型。Rust 版和 Winc 插件从 0.1.0 起统一版本号，支持 macOS，运行时无需 Python。

## 快速开始

从源码构建并安装到 Winc 可见的 PATH。已有旧版时先停止监听，另存旧镜像，保留归档。

```sh
(cd rust && cargo build --release --locked)
mkdir -p ~/.local/bin
install -m 755 rust/target/release/winc-chat-mirror-rs ~/.local/bin/winc-chat-mirror-rs
winc-chat-mirror-rs --help
```

进入作业目录，运行下面的命令。在 Winc 右栏打开命令打印的绝对路径，切到 Markdown 预览。可随时按 Ctrl+C 正常停止。

```sh
winc-chat-mirror-rs watch
```

构建后可以直接在项目根目录预览合成样本。这里显式锁定了示例文件，`global` 用来允许读取样本里虚构的工作区。

```sh
rust/target/release/winc-chat-mirror-rs watch --session tests/fixtures/codex.jsonl --scope global
```

## 日常使用

所有命令的 `--cwd` 默认取当前目录。请始终使用同一个项目根目录，子目录有独立实例。相对的 `--session` 和 `--out` 路径都按这个根目录解析。

```sh
winc-chat-mirror-rs watch --cwd . --background
winc-chat-mirror-rs status
winc-chat-mirror-rs mode latest
winc-chat-mirror-rs archive
winc-chat-mirror-rs mode next
winc-chat-mirror-rs stop
```

- 默认跟随本工作区及子目录。启动时找最近 30 分钟有问答的主会话，之后只有新提问才能触发切换。没有匹配时会显示“等待会话”。多终端并行时可用 `--session /path/to/log.jsonl` 锁定。用 `--initial-session 文件` 可接续空闲超过 30 分钟的本工作区日志，之后仍跟随新提问。显式指定的日志应已存在，监听中暂时消失会等待恢复。
- `--scope global` 可能显示其他项目的对话。锁定已知属于另一工作区的会话也需此选项。改变启动配置前先执行 `stop`。
- `watch --order reverse|chronological|latest` 依次为倒序、正序、仅最新一轮。`mode next` 按此顺序循环，重启后按启动参数显示。`--tools summary` 只显示工具名和状态，默认 `hide`。
- 从 Winc 插件启动时，预览位于项目根目录的 `.session/live-chat.md`，归档位于 `.session/archive/`。建议将 `/.session/` 加入项目的 `.gitignore`，避免提交对话。
- 直接运行命令行时，预览默认位于 `~/.cache/winc-chat-mirror-rs/<工作区真实路径的 SHA-256>/live-chat.md`。加上 `--out .session/live-chat.md` 可与插件使用同一路径。镜像请保持只读。已有文件的标记或摘要不符时会拒绝覆盖，请另存手改内容后移走旧文件或换路径。
- `archive` 保存最近一次已发布内容，去掉管理标记，保留当时的顺序和范围。文件位于镜像旁的 `archive/`，同秒重名会加序号。也可在停止后用 `archive --out 文件`。缓存可能被系统清理，重要内容请另存。
- 默认监听文件事件，每 2 s 补扫，连续写入间隔 200 ms。可用 `--schedule poll` 恢复 200 ms 轮询和 400 ms 节流。未闭合块等待最多 2 s，再用长围栏临时保护。工具输出、参数、推理和系统消息不作为正文。可见问答仍可能含密钥、链接或私有路径，预览器可能加载外部资源。
- `status` 显示来源、输出、模式、跳过记录和最近错误。私有缓存中的文件锁分别保护工作区和输出，控制请求只接受固定操作，超时不会按 PID 杀进程。成功返回 0，配置和路径错误返回 2，实例冲突、控制或写入失败返回 1。

## 日志支持

| 来源 | 默认位置 | 支持范围 |
| --- | --- | --- |
| Codex | `~/.codex/sessions/**/*.jsonl` | 按 session_meta.cwd 归属。支持 response_item、event_msg 与 item_completed。可用 CODEX_HOME 覆盖根目录 |
| Claude Code | `~/.claude/projects/*/*.jsonl` | 读取主会话里的 cwd 和文本块，跳过工具回执。检测到主线不明确的同父分支时停止接入。支持 CLAUDE_CONFIG_DIR |
| Antigravity CLI | `~/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript.jsonl` | 仅取显式用户请求和模型正文。从同目录的 `conversation_summaries.db` 只读解析工作区 `workspace_uris` 和子会话标记；缺失时退回需 `--session` 或 `--scope global` |
| Gemini CLI（实验性） | `~/.gemini/tmp/*/chats/session-*.json{,l}` | 支持 ConversationRecord 快照和简单追加记录，不支持回退、消息补丁或仅凭 projectHash 判断目录。没有 cwd 时需指定文件或启用 global |

本机核对过 Codex 0.179.0 当前会话的记录结构和重复表示，以及 Claude Code 2.1.352、agy 1.6.1 的部分日志字段。样本只保留结构，正文为合成内容。Gemini 本机未安装，参考[上游记录格式](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/services/chatRecordingService.ts)编写测试。更新速度受各客户端写盘时机限制，不保证逐字刷新。JSONL 缺末尾换行会等到下一次写入。Markdown 公式分隔符保持原样。

## Winc 和验证

[插件安装](plugin/OVERVIEW.md) · [构建与测试](rust/README.md) · [编辑器验收](plugin/OVERVIEW.md#编辑器验收步骤)
