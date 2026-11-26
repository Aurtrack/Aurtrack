# Aurtrack

一个免费开源的立体声数字音频工作站（GPL-3.0-or-later），以**人类桌面编曲体验优先**为出发点，同时内置**极致透明的节点组声音内核**与**人机同权的无头可编程架构（CLI / MCP 同源）**。

**当前状态：** Milestone 1（立体声 DAW 底座）已完成，正迈向 Milestone 2（可视化节点图编辑器、CLAP 插件原生窗口、应用扩展与实时录音）。

- 许可证：[GPL-3.0-or-later](LICENSE)
- 参与开发：[CONTRIBUTING.md](CONTRIBUTING.md)
- 协作红线：[AGENTS.md](AGENTS.md)
- 术语表：[docs/glossary.md](docs/glossary.md)
- 架构决策：[docs/adr/0000-conventions.md](docs/adr/0000-conventions.md)、[docs/adr/0001-architecture-foundation.md](docs/adr/0001-architecture-foundation.md)

## 核心特性（M1）

- **立体声多轨编曲与桌面交互**：
  - Tauri 2 + Svelte 5 桌面界面，配备视口裁剪 HTML5 Canvas 渲染层。
  - **时间线**：MIDI 片段预览、音频素材轨（WAV / FLAC / MP3）立体声双声道波形渲染、循环区间与拖动编排。
  - **钢琴卷帘**：交互式琴键即时试听、电脑键盘实时弹奏、音符编辑与力度条。
  - **立体声混音台**：60Hz 事件推送立体声峰值电平表、等功率声像、Mute / Solo、辅助总线发送与全图 PDC 延迟补偿；拖动推子/参数实时平滑预览，松手自动合并为单条撤销记录。
- **极致透明的统一 DSP 内核**：
  - 零黑箱内置乐器：内置合成器、8 泛音透明钢琴（`RepeatZone`）、采样器与效果器均由底层 `NodeGroup` 定义。
  - 单一纯安全 Rust（`#![forbid(unsafe_code)]`）块级 SSA 图编译器与 64 帧立体声块执行器，音频线程严格零堆分配、零堆释放。
  - 实时回放与离线 WAV 导出共用同一渲染管线（含循环与 PDC），逐位一致（bit-exact）。
- **可靠的 CLAP 插件宿主**：
  - 同时支持 CLAP 效果器与乐器，采用独立扫描子进程（`aurtrack-plugin-scanner`）隔离崩溃风险。
  - 自动生成参数面板、持久化插件状态，并纳入仓内真实 CLAP 测试夹具校验。
- **工程文件夹存储与安全 AI / MCP 协作**：
  - 文件夹式工程（`project.json` + `blake3` 去重 `media/` + 可重建波形缓存 `cache/`），支持一键导出/导入防路径穿越的 ZIP 单文件归档。
  - 桌面端、CLI 与 MCP 共用同一套 45 条高正交命令注册表与 `schemars` 自动 Schema；通过 256 位随机 Bearer 令牌本地 IPC 即时推送刷新，支持 `transaction.batch` 批量事务单步撤销、`dry_run` 预演及 Peak / RMS / ITU-R BS.1770 LUFS / 三频段客观音频分析。

## 仓库结构

```text
crates/
  aurtrack-core/          立体声音频块、强类型 ID、Tick/Frame 时钟与 BlockProcessor 契约
  aurtrack-graph/         统一节点图、校验器与 6 项透明内置预设（无黑箱乐器）
  aurtrack-media/         WAV/FLAC/MP3 解码、WAV 编码、重采样、blake3 哈希与多级波形峰值缓存
  aurtrack-doc/           工程文件夹模型、静态校验、ZIP 归档与 JSON Schema 导出
  aurtrack-dsp/           统一块级 SSA 图编译器、优化器（常量折叠/CSE/LICM）与复音执行器
  aurtrack-host/          CLAP 插件宿主（效果器/乐器）与独立防崩扫描进程
  aurtrack-clap-fixture/  仓内真实 CLAP 测试夹具（延迟增益 + 复音合成器）
  aurtrack-engine/        立体声多轨调度、总线混音、PDC 补偿、无锁热替换与离线分析
  aurtrack-io/            基于 cpal 的跨平台真实立体声音频输出流
  aurtrack-command/       45 条统一命令注册表、有界撤销/重做、手势合并、事务与路径查询
  aurtrack-ipc/           127.0.0.1 本机令牌鉴权会话服务端与自动重连客户端
  aurtrack-runtime/       运行时组合根、事件广播、桌面实时预览平面与《兰花草》E2E 回归
  aurtrack-cli/           无头命令行工具（支持桌面 IPC、`--local` 与 `--stdin` JSONL）
  aurtrack-mcp/           MCP JSON-RPC 2.0 适配器（注册表精确映射，零手工 Schema 漂移）
shells/
  desktop/                Tauri 2 桌面外壳（tauri-specta 自动绑定生成、原生对话框与 60Hz 遥测）
ui/                       Svelte 5 + TypeScript + Vite + Vitest 桌面前端（中文/英文双语）
docs/                     架构决策记录（ADR）与术语表
scripts/                  自动化工程门禁脚本
```

## 快速构建与验证

前置环境：Rust 1.89+、Node.js 24+、pnpm 11+（Linux 桌面编译需 `libasound2-dev`、`libwebkit2gtk-4.1-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`）。

```bash
# 1. 安装前端与提交钩子依赖
pnpm install

# 2. 检查工程门禁与 Rust 格式
pnpm guardrails
cargo fmt --all -- --check

# 3. 前端类型检查、Vitest 单测与生产构建
pnpm --dir ui check
pnpm --dir ui test
pnpm --dir ui build

# 4. Rust 全仓 Clippy、构建 CLAP 夹具与扫描器并运行全部测试
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p aurtrack-clap-fixture
cargo build -p aurtrack-host --bin aurtrack-plugin-scanner
cargo test --workspace
```

### 更新前后端自动绑定

当修改 `shells/desktop` 中的 Tauri 命令或事件 DTO 后，执行以下命令重新生成 `ui/src/lib/bindings.ts`（常规 `cargo test --workspace` 会自动执行逐字节漂移检测）：

```bash
AURTRACK_WRITE_BINDINGS=1 cargo test -p aurtrack-desktop ui_bindings_file_is_in_sync
```

### 运行桌面端、CLI 与 MCP

```bash
# 启动前端开发服务器与 Tauri 桌面端（或直接运行已构建的 aurtrack-desktop）
cargo run -p aurtrack-desktop

# 命令行连接运行中的桌面会话，或使用 --local 无头独立执行
cargo run -p aurtrack-cli -- --help
cargo run -p aurtrack-cli -- --local system.describe

# 启动 MCP 服务端（默认懒连接桌面端，支持 --local 独立运行）
cargo run -p aurtrack-mcp -- --help
```

## 路线图

- **M1（已完成）**：完整立体声 DAW 底座、透明节点组编译执行、真实 CLAP 效果器与乐器宿主、文件夹工程、安全 CLI / MCP 闭环与 Tauri 2 + Svelte 5 桌面端。
- **M2（规划中）**：统一高性能可视化节点图编辑器、CLAP 原生插件 GUI 窗口、应用扩展体系、麦克风 / 外接 MIDI 实时录音，以及按需在同一套块级 IR 上挂载跨平台（x86_64 / ARM64）机器码后端。
