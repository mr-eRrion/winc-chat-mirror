# Winc Chat Mirror · Rust 0.1.0

支持 macOS 上的 Codex、Claude Code、Antigravity 和 Gemini。详见[使用说明](../README.md)。以下命令从项目根目录执行。

## 构建和试用

```sh
(cd rust && cargo build --release --locked)
bin="$PWD/rust/target/release/winc-chat-mirror-rs"
"$bin" watch --help
```

可执行文件可单独使用，运行时无需 Python。以下示例只读仓库自带的合成样本，使用新的临时工作区。样本声明的工作区是 `/work/a`，因此仅对这份指定样本使用 `--scope global`。

```sh
work=$(mktemp -d)
log="$PWD/tests/fixtures/codex.jsonl"
HOME="$work" "$bin" watch --cwd "$work" --session "$log" --scope global \
  --out .session/live-chat.md --background
HOME="$work" "$bin" status --cwd "$work"
cat "$work/.session/live-chat.md"
HOME="$work" "$bin" mode next --cwd "$work"
HOME="$work" "$bin" archive --cwd "$work"
HOME="$work" "$bin" stop --cwd "$work"
```

去掉 `--background` 可在前台运行。去掉 `--session` 后自动发现四类来源。实际试用请用独立工作区并保留默认的 `--scope workspace`，它只接入工作区及下级目录。启动时检查最近 30 分钟的会话，之后只有新提问能触发切换。显式指定会话可锁定来源。不能识别的完整日志和子会话会报错。

- `--schedule event --interval 200` 为默认值。macOS kqueue 监听目录、近期日志和当前日志，每 2 秒补扫一次。连续发布间隔可选 100、200、400 ms。通知不可用时退回轮询，并在 `status` 说明原因。
- `--schedule poll` 固定为 200 ms 轮询、2 秒扫描和 400 ms 节流。两种调度均独立处理未闭合块的 2 秒等待，切换模式和停止时强制发布。
- `--order reverse` 默认倒序。运行中用 `mode next` 在倒序、正序和仅最新一轮间循环，也可直接传 `reverse`、`chronological` 或 `latest`。默认隐藏工具，`--tools summary` 只列名称和状态。
- `--out` 相对工作区解析。省略时写入独立缓存中的 `live-chat.md`。归档保存在镜像旁的 `archive/`，去掉管理标记。退出码 0 表示命令成功，2 表示参数或输入不适用，其他运行错误通常返回 1。运行中的降级信息见 `status`。

状态、控制套接字、锁和发布记录放在 `~/.cache/winc-chat-mirror-rs/`。如有旧版缓存，程序还会尝试取得旧版的输出锁。不同 HOME 无法共享这把锁，请勿让两个实例写入同一文件。若已有镜像缺少 Rust 发布记录或被手动修改，程序会保留文件并报错。

## 测试与插件检查

```sh
(cd rust && cargo test --release --locked)
winc plugin check plugin
```

Rust 测试从 `tests/fixtures/` 读取合成日志和预期的 Markdown。工具栏、预览和多工作区控制按[编辑器验收步骤](../plugin/OVERVIEW.md#编辑器验收步骤)复验。
