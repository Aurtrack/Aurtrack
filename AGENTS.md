# AGENTS.md

给人类贡献者与 AI 编码代理的硬性协作规则。改动代码前必须先读本文件。

## 项目定位

Aurtrack 是一个免费开源的数字音频工作站（GPL-3.0-or-later），核心理念由三条支柱构成：

1. **人类体验优先，无头内核共享**：桌面端首先是给创作者顺手使用的现代立体声 DAW；所有持久文档操作同时经由单一命令总线暴露给脚本、CLI 与 MCP，绝不为了迁就无头接口阉割桌面交互，也绝不允许后端新增能力而桌面 UI 掉队。
2. **设备即透明节点组**：拒绝黑箱内置乐器。自带乐器与效果器均由底层节点图和可复用 `NodeGroup` 数据块定义；性能通过**唯一一套**块级图编译器解决，而非硬编码黑箱或堆叠多套回退路径。
3. **显式数据流与严格隔离**：声音来源、连线、路由与状态必须显式表达；禁止任何隐式上下文猜测。

## 架构红线（不可协商）

- **依赖方向**：
  - `aurtrack-core` 不依赖任何内部 crate，承载时间、ID、立体声音频块与 `BlockProcessor` 契约。
  - `aurtrack-graph`、`aurtrack-doc`、`aurtrack-dsp`、`aurtrack-media`、`aurtrack-host` 均不得依赖 `aurtrack-engine`、`aurtrack-io` 或 UI crate。
  - 引擎与文档层绝不出现 UI 概念（无像素坐标、颜色、面板布局）。
- **严格二分两类通道**：
  - **文档命令面**（UI / CLI / MCP 共用）：轨道、片段、音符、节点图、混音、存取、撤销、渲染分析。
  - **实时交互与数据面**（服务桌面丝滑体验）：手势实时预览 + 松手合并为单条撤销、即时试听/键盘弹奏、高频立体声电平表/播放头/波形事件推送、纯 UI 视口与选择态。
- **音频线程铁律**：
  - 音频回调路径禁止堆分配、加锁、日志、阻塞和系统调用；
  - 可变 DSP 运行态归音频线程独占（按稳定 `NodeId` 保活），禁止用 `UnsafeCell` + `unsafe impl Sync` 把可变状态塞进跨线程共享的不可变计划；
  - 实时播放与离线导出共用同一条 `Engine::process_block` 管线，逐位一致。
- **单一 IR 契约**：全引擎只保留一套统一的块级 SSA IR（`aurtrack-dsp::CompiledGraph`），禁止堆积互不兼容的多套图语义或死代码路径；可选的 Cranelift 原生机器码后端（`aurtrack-dsp-jit`，见 ADR 0002）必须直接消费同一份 `CompiledGraph` 并受全预设等价性回归测试约束。
- **自动生成跨边界契约**：命令与文档 Schema 由 `schemars` 生成，前后端类型与调用签名由 `tauri-specta` 生成，MCP 工具表从命令注册表精确双向映射，禁止手写漂移副本。
- **双向交付红线**：面向创作者的核心功能，必须同步交付后端命令、可用桌面 UI 与自动化测试；禁止只交 CLI 命令或用原始 JSON 文本框糊弄界面。

## 代码与文件规模红线（由 CI 自动强制）

- 除 `aurtrack-host`（CLAP FFI）与 `aurtrack-dsp-jit`（Cranelift JIT 机器码入口，见 ADR 0002）外，所有纯 Rust crate 必须开启 `#![forbid(unsafe_code)]`；每个 `unsafe` 块必须附带 `// SAFETY:` 不变量说明。
- 每个 workspace crate 的 `Cargo.toml` 必须包含 `[lints]` 与 `workspace = true`。
- 禁止在 crate 顶层屏蔽 `clippy::too_many_lines`。
- 单个源码文件（`.rs` / `.ts` / `.svelte`）上限 **600 行**，超出前必须按职责拆分子模块。
- 生产代码禁止 `unwrap()` / `expect()`；库错误用 `thiserror`，二进制入口可用 `anyhow`。
- 公开枚举和可扩展结构体加 `#[non_exhaustive]`。
- 时间严格分层：音乐编排用 `Tick(i64)`（960 PPQ），音频时钟用 `Frame(i64)`，秒只出现在 UI 与文件/IO 边界；物理单位和实体 ID 一律使用 newtype。
- 禁止静默跳过的假测试（找不到夹具直接 `return` 标绿），禁止提交 `#[ignore = "已知不一致"]` 的悬空测试。

## 语言与注释规则

- **散文、注释、提交标题/正文、面向用户的错误信息**：简体中文。
- **标识符、JSON 字段、路径、CLI 参数、协议键、许可证**：英文。
- 用户可见 UI 字符串统一走 i18n key（源语言 `zh-CN`），禁止硬编码。
- 注释只写「为什么」，不复述代码；只使用 `SAFETY`、`PERF`、`NOTE`、`TODO(#123)`、`HACK` 五个英文标签。
- 每个 crate 的 `lib.rs` 顶部写明 `//! 职责：` 与 `//! 禁止：`。

## 提交规则

Conventional Commits：`type(scope): 中文标题`

- `type`：`feat fix perf refactor docs test build ci chore revert`
- `scope`：`core graph doc dsp media engine io host cmd runtime ipc cli mcp ui desktop ci deps repo docs release`
- 标题用中文、祈使语气、结尾不加中英文句号，整行不超过 60 字符；正文每行不超过 100 字符。
- 每次提交只做一件事，且必须能独立通过全量检查。

## 说「完成」之前

```sh
node scripts/check-guardrails.mjs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

前端存在改动时额外执行：

```sh
pnpm --dir ui check
pnpm --dir ui test
pnpm --dir ui build
```

任何未运行或失败的检查必须如实说明，禁止假装通过。
