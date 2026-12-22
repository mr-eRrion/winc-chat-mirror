# Winc Chat Mirror

> 在 [Winc](https://winc.si) 中以 Markdown 实时预览本地 CLI Agent 对话——完整支持 LaTeX 公式、代码高亮、大纲跳转与一键归档。

**版本**：`0.1.1` · **平台**：macOS · **最低 Winc 版本**：`>= 0.3.798` · **运行方式**：本地只读，零 API 密钥，零外部运行时依赖

在终端里照常使用 Codex、Claude Code、Antigravity CLI 或 Gemini CLI，在 Winc 右侧直接打开自动同步的 Markdown 预览，获得更适合长回答、数学公式和代码阅读的排版体验。

---

## 核心特性

- **实时同步与原生预览**：基于 macOS `kqueue` 事件监听本地会话日志，自动渲染为结构化 Markdown；配合 Winc 预览热重载与大纲导航，无需反复切换终端或手动复制。
- **数学公式与代码友好**：保持原始 LaTeX 公式分隔符不变，对流式输出中尚未闭合的代码块或公式块自动延迟缓冲并临时加围栏保护，避免预览闪烁或错乱。
- **Winc 工具栏一键控制**：声明式插件提供中文/英文双语界面，可直接在工具栏启动/停止监听、循环切换阅读顺序（倒序 / 正序 / 仅最新一轮）和归档当前对话。
- **按工作区隔离**：默认仅跟随当前工作区及其子目录的活跃主会话，多项目并行互不干扰；也支持锁定单个日志文件或切换全局范围。
- **本地只读、隐私可控**：单 Rust 二进制运行，仅读取本机日志文件，不请求 API 密钥，不调用任何模型或外部网络；默认隐藏工具原始输出、参数、推理过程与系统消息，正文聚焦清晰问答。

## 预览效果示例

开启默认倒序模式后，镜像文件按轮次生成带大纲标题的 Markdown（示例来自 [tests/fixtures/reverse.md](tests/fixtures/reverse.md)）：

```markdown
## Q2 · [codex] 为什么交叉项为零？

> [!NOTE]
> 为什么交叉项为零？

由 $u$ 与 $v$ 正交可得

$$
\lVert u + v \rVert^2
= \lVert u \rVert^2 + 2 \langle u, v \rangle + \lVert v \rVert^2
= \lVert u \rVert^2 + \lVert v \rVert^2.
$$

---

## Q1 · [codex] 什么是正交？

> [!NOTE]
> 什么是正交？

在实内积空间中，$\langle u, v \rangle = 0$ 表示两向量正交。
```

## 环境要求

- **操作系统**：macOS
- **编辑器**：Winc `>= 0.3.798`
- **构建依赖**：Rust 工具链（Edition 2024，仅源码构建时需要；构建完成后的可执行文件无额外运行时依赖）

## 安装

本插件由 **Rust CLI 后端（`winc-chat-mirror-rs`）** 与 **Winc 声明式插件（`plugin/`）** 两部分组成。

### 1. 构建并安装 CLI

在仓库根目录构建发布版二进制，并安装到 Winc 终端 `PATH` 可见的目录（如 `~/.local/bin`）：

```sh
(cd rust && cargo build --release --locked)
mkdir -p ~/.local/bin
install -m 755 rust/target/release/winc-chat-mirror-rs ~/.local/bin/winc-chat-mirror-rs
```

验证 Winc 终端可以找到该命令：

```sh
winc-chat-mirror-rs --help
```

### 2. 在 Winc 中加载插件

1. 打开 Winc，进入 **Settings → Plugins → Add Plugin → Load Development Plugin**。
2. 选择本仓库中包含 `plugin.json` 的 `plugin/` 目录。
3. 确认工具栏出现四个镜像控制按钮。

> [!TIP]
> 从 Winc 插件启动时，实时预览与归档会保存在项目根目录下的 `.session/` 中。建议将 `/.session/` 加入项目的 `.gitignore`，避免误提交对话记录。

## 在 Winc 中使用

1. 在 Winc 中打开你的项目目录。
2. 点击工具栏的 **启动镜像（Start Mirror）**，后台监听会在项目根目录生成 `.session/live-chat.md`。
3. 在 Winc 中打开 `.session/live-chat.md` 并切换到 Markdown 预览视图（推荐放在右侧分栏），随后在终端正常与 CLI Agent 对话即可。

### 工具栏按钮

| 按钮（中文 / English） | 命令 ID | 说明 |
| --- | --- | --- |
| **启动镜像** / `Start Mirror` | `start` | 在当前项目根目录启动后台监听，输出至 `.session/live-chat.md` |
| **切换顺序** / `Flip Order` | `order` | 按 `reverse`（倒序）→ `chronological`（正序）→ `latest`（仅最新一轮）循环切换 |
| **归档对话** / `Archive Chat` | `archive` | 将最近一次已发布内容另存到 `.session/archive/`（去掉内部管理标记），终端输出归档路径 |
| **停止镜像** / `Stop Mirror` | `stop` | 触发最后一次刷新并正常停止后台监听，保留已生成的镜像与归档 |

更多编辑器侧配置与排查（例如项目路径含中文/空格或需在独立终端托管后台进程时），请参阅 [plugin/OVERVIEW.md](plugin/OVERVIEW.md)。

## 支持的 CLI Agent

| Agent | 默认日志路径 | 支持说明 |
| --- | --- | --- |
| **Codex** | `~/.codex/sessions/**/*.jsonl` | 按 `session_meta.cwd` 归属工作区；支持 `response_item`、`event_msg` 与 `item_completed`；可通过 `CODEX_HOME` 覆盖根目录 |
| **Claude Code** | `~/.claude/projects/*/*.jsonl` | 读取主会话中的 `cwd` 与文本块，跳过工具回执；检测到主线不明确的同父分支时停止接入；支持 `CLAUDE_CONFIG_DIR` |
| **Antigravity CLI** | `~/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript_full.jsonl` | 自动发现优先读取完整日志，文件缺失或为空时回退到同目录的 `transcript.jsonl`（长消息可能被截断）。仅提取显式用户请求与模型正文。通过 `conversation_summaries.db` 判断工作区与子会话，缺少归属信息时需指定 `--session` 或 `--scope global` |
| **Gemini CLI**（实验性） | `~/.gemini/tmp/*/chats/session-*.json{,l}` | 支持 `ConversationRecord` 快照与简单追加记录；暂不支持回退、消息补丁或仅凭 `projectHash` 匹配目录；缺少 `cwd` 时需指定 `--session` 或 `--scope global` |

**兼容与刷新说明**：

- 刷新延迟取决于各客户端自身的落盘时机，不保证逐字流式刷新；JSONL 缺少末尾换行时会等待下一次写入完成。
- 已在本机核对 Codex `0.179.0`、Claude Code `2.1.352` 与 Antigravity CLI `1.6.1` 的日志结构；Gemini CLI 支持依据[上游记录格式](https://github.com/google-gemini/gemini-cli/blob/main/packages/core/src/services/chatRecordingService.ts)编写测试。

## CLI 使用与进阶配置

除通过 Winc 工具栏操作外，你也可以在终端直接调用 `winc-chat-mirror-rs` 进行精细控制或脚本集成。

### 常用命令

所有命令的 `--cwd` 默认取当前目录；请始终在同一个项目根目录运行（子目录视为独立实例），相对路径形式的 `--session`、`--initial-session` 与 `--out` 均相对于 `--cwd` 解析。

```sh
# 前台启动监听（输出绝对预览路径，按 Ctrl+C 停止）
winc-chat-mirror-rs watch

# 后台启动并与 Winc 插件共享同一输出路径
winc-chat-mirror-rs watch --cwd . --out .session/live-chat.md --background

# 查看运行状态、当前来源、输出路径、跳过记录与诊断信息
winc-chat-mirror-rs status

# 切换展示模式（reverse | chronological | latest | next）
winc-chat-mirror-rs mode latest
winc-chat-mirror-rs mode next

# 归档最近一次已发布内容（停止后也可用 archive --out <文件>）
winc-chat-mirror-rs archive

# 停止当前工作区的监听实例
winc-chat-mirror-rs stop
```

### 快速体验内置示例

构建完成后，可直接预览仓库自带的合成样本（样本内声明了虚构工作区，因此需配合 `--scope global`）：

```sh
rust/target/release/winc-chat-mirror-rs watch \
  --session tests/fixtures/codex.jsonl \
  --scope global
```

### `watch` 选项一览

| 选项 | 默认值 | 说明 |
| --- | --- | --- |
| `--cwd <DIR>` | `.` | 工作区根目录（全局参数，所有子命令可用） |
| `--out <FILE>` | `~/.cache/winc-chat-mirror-rs/<SHA-256>/live-chat.md` | 镜像输出路径；Winc 插件默认传入 `.session/live-chat.md` |
| `--scope <workspace\|global>` | `workspace` | `workspace` 仅跟随当前工作区及子目录；`global` 允许读取其他工作区会话 |
| `--session <FILE>` | 自动发现 | 锁定指定日志文件，不自动切换（日志需已存在，监听期间暂时消失会等待恢复；跨工作区时需配合 `--scope global`） |
| `--initial-session <FILE>` | 自动发现 | 启动时先接入指定本工作区日志（即使空闲超过 30 分钟），之后仍随新提问自动切换；与 `--session` 互斥 |
| `--order <reverse\|chronological\|latest>` | `reverse` | 初始展示顺序：倒序、正序或仅最新一轮 |
| `--tools <hide\|summary>` | `hide` | 默认隐藏工具调用；`summary` 仅展示工具名与执行状态 |
| `--schedule <event\|poll>` | `event` | `event` 使用 macOS `kqueue` 监听并每 2 s 补扫；`poll` 固定 200 ms 轮询、2 s 扫描与 400 ms 节流 |
| `--interval <100\|200\|400>` | `200` | 事件模式下连续写入的最小间隔（毫秒） |
| `--background` | 关闭 | 在后台运行监听进程 |

### 会话跟随、归档与退出码

- **会话跟随规则**：启动时自动匹配最近 30 分钟内有问答的本工作区主会话，之后仅在检测到新的用户提问时触发切换；暂无匹配时显示“等待会话”。修改 `watch` 启动参数前，请先执行 `stop`。
- **归档说明**：`archive` 保存最近一次已发布快照，移除管理标记并保留当时的顺序与可见范围，输出至镜像文件旁的 `archive/` 目录（同秒重名自动加序号）。直接通过 CLI 使用默认缓存目录时，重要对话请及时另存。
- **退出码**：`0` 表示成功；`2` 表示参数、配置或路径无效；`1` 表示实例冲突、控制请求或写入失败。

## 隐私、安全与文件保护

- **最小权限模型**：插件仅声明 `process` 权限以执行 `winc-chat-mirror-rs`，工作目录限定为 `${project:root}`，参数独立传递并禁用 shell 展开（`"shell": false`）。
- **只读与防误覆盖**：实时镜像文件应保持只读。若目标文件缺少本程序管理标记、或发布校验摘要不符（例如曾被手动修改），程序将拒绝覆盖并保留原文件，请先另存或更换 `--out` 路径。
- **进程与锁隔离**：状态、控制套接字、工作区锁与输出锁统一存放于私有目录 `~/.cache/winc-chat-mirror-rs/`；控制协议仅接受固定命令，超时不会按 PID 强杀进程。
- **敏感信息提示**：尽管工具输出、参数、推理过程和系统消息不作为正文输出，可见问答本身仍可能包含密钥、私有路径或外部链接，且 Markdown 预览器可能会加载外部资源，请妥善管理 `.session/` 目录。

## 开发与验证

运行 Rust 测试与 Winc 插件清单检查：

```sh
(cd rust && cargo test --release --locked)
winc plugin check plugin
```

### 相关文档

- [plugin/OVERVIEW.md](plugin/OVERVIEW.md) — 插件使用说明与[编辑器验收步骤](plugin/OVERVIEW.md#编辑器验收步骤)
- [plugin/CHANGELOG.md](plugin/CHANGELOG.md) — 插件版本变更记录
- [rust/README.md](rust/README.md) — Rust 后端构建、测试与调度细节
