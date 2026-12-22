# Winc 对话镜像

需要 Winc 0.3.798 以上版本。按[安装说明](../README.md)构建 Rust 版，确认 Winc 终端可以运行 `winc-chat-mirror-rs --help`。先停用旧插件，另存旧镜像。

在 Winc 打开作业目录，从 Settings → Plugins → Add Plugin → Load Development Plugin 选择包含 `plugin.json` 的 `plugin/`。插件只请求执行 `winc-chat-mirror-rs` 的权限，使用 `${project:root}` 作为工作目录，参数独立传递，关闭 shell 展开。

| 工具栏按钮 | 操作 |
| --- | --- |
| Start Mirror | 启动后台监听，自动创建项目根目录下的 `.session/live-chat.md`。首次请打开该文件并切换到 Markdown 预览 |
| Flip Order | 倒序、正序、仅最新一轮循环 |
| Archive Chat | 将当前已发布的内容另存到 `.session/archive/`，终端显示路径 |
| Stop Mirror | 触发最后一次发布并退出，保留镜像和归档 |

升级后，先停止旧实例，再重新启动并打开新文件。旧缓存不会迁移。对话可能包含敏感内容，建议在项目的 `.gitignore` 中加入 `/.session/`。

## 编辑器验收步骤

1. 在含中文和空格的项目路径中启动镜像。连续提两轮问题，回答中包含中文、行内公式、块公式、align、反引号代码和反斜线公式分隔符。确认无需重开，Q2 在 Q1 前，可用大纲回到 Q1，公式和代码显示正确。
2. 在项目文件和镜像标签间切换，分别执行命令。关闭启动终端后在项目根目录运行 `winc-chat-mirror-rs status`，检查 PID 与输出路径。切换顺序，再归档并核对可见范围。换一个工作区启动并停止，确认没有影响第一个实例。
3. 若 Winc 传入的目录不符或无法保留后台任务，改在独立终端运行 `winc-chat-mirror-rs watch --cwd "/绝对路径/作业 14" --out .session/live-chat.md`，所有控制命令也显式传同一路径。

Winc 0.3.978 的四个工具栏按钮、预览热重载、大纲与多工作区控制已实测。
