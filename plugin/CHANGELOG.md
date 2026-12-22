# 0.1.1

- 修复 Antigravity CLI 长回答在镜像中被截断的问题。自动发现优先读取 `transcript_full.jsonl`，完整日志晚到时也会自动切换。
- 修复部分 macOS 环境下 Antigravity CLI 退出后，重新启动镜像无法识别会话所属工作区的问题。

# 0.1.0

Rust 版插件 `winc-chat-mirror-rs` 与同名命令统一从 0.1.0 开始编号。支持启动、停止、切换阅读顺序和归档。预览保存到 `.session/live-chat.md`，归档保存到 `.session/archive/`。
