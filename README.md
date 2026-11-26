# Aurtrack

一个免费开源的立体声数字音频工作站（GPL-3.0-or-later），面向创作者提供顺手的桌面编曲体验，以**透明节点组（拒绝黑箱内置乐器）**与**无头可编程内核（CLI / MCP 同源）**作为核心架构。

**当前状态：** M1 架构搭建中（pre-alpha）。

- 许可证：[GPL-3.0-or-later](LICENSE)
- 参与开发：[CONTRIBUTING.md](CONTRIBUTING.md)
- 协作红线：[AGENTS.md](AGENTS.md)
- 术语表：[docs/glossary.md](docs/glossary.md)
- 架构决策：[docs/adr/0000-conventions.md](docs/adr/0000-conventions.md)、[docs/adr/0001-architecture-foundation.md](docs/adr/0001-architecture-foundation.md)

## 设计目标

- **立体声多轨编曲**：MIDI 钢琴卷帘（支持即时试听与电脑键盘弹奏）与音频素材轨（WAV/MP3/FLAC 波形剪辑）、混音台（音量/声像/Mute/Solo/实时立体声电平表）。
- **极致透明的声音内核**：内置乐器与效果器均由底层节点图和可复用 `NodeGroup` 定义，由一套统一的纯 Rust 块级图编译器驱动，实时播放与离线导出共用同一管线、逐位一致。
- **可靠的外部插件宿主**：支持 CLAP 效果器与乐器，扫描运行在独立进程中防止崩溃拖垮宿主，实时与离线渲染保持一致。
- **人机同权的协作体验**：桌面 UI（Tauri 2 + Svelte 5 + 高性能画布）拥有独立的手势预览与高频数据通道；CLI 与 MCP 经由同一命令注册表操作工程，支持批量事务一键撤销与客观音频分析。

## 仓库结构

```text
crates/     Rust workspace 成员（核心类型、节点图、文档、DSP 编译、媒体、引擎、IO、插件宿主、命令、运行时、IPC、CLI、MCP）
shells/     桌面应用外壳（Tauri 2）
ui/         桌面前端（Svelte 5 + TypeScript + Canvas）
docs/       架构决策记录（ADR）与术语表
scripts/    自动化工程门禁脚本
```
