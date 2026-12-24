# Aurtrack

**简体中文** | [English](README_EN.md)

[![CI](https://github.com/Aurtrack/Aurtrack/actions/workflows/ci.yml/badge.svg)](https://github.com/Aurtrack/Aurtrack/actions/workflows/ci.yml)
[![License: GPL v3+](https://img.shields.io/badge/License-GPLv3%2B-blue.svg)](LICENSE)

一个免费开源的立体声数字音频工作站（GPL-3.0-or-later），将**蓝图制图模块化桌面编曲体验**、**极致透明的统一节点图声音内核（Audio Blender）**与**人机同权的无头可编程架构（Desktop / CLI / MCP 同源）**融为一体。

**当前状态：** Milestone 1–8 基础能力与 Milestone 9（非破坏性 MIDI/音频片段循环平铺、单片段静音、同轨音频自动等功率交叉淡化、原地并轨 `clip.consolidate` 与复制 `clip.duplicate`、母带砖墙限制器 / 侧链噪声门 / 四级全通移相器 / Lo-Fi 降采样破碎器 / 拨弦合成器、轨道与总线 8 色蓝图色标 / 轨道复制与排序、音频一键适配小节 Fit-to-Bars 及 `?` 快捷键总览弹窗；共 **55 项公开原语 / 22 项零黑箱透明预设 / 100 条高正交统一命令**）均已完成，Linux / macOS / Windows 跨平台 CI 全绿通过。

- 许可证：[GPL-3.0-or-later](LICENSE)
- 参与开发：[CONTRIBUTING.md](CONTRIBUTING.md)
- 协作红线：[AGENTS.md](AGENTS.md)
- 术语表：[docs/glossary.md](docs/glossary.md)
- 架构决策：[docs/adr/0000-conventions.md](docs/adr/0000-conventions.md)、[docs/adr/0001-architecture-foundation.md](docs/adr/0001-architecture-foundation.md)、[docs/adr/0002-cranelift-jit-backend.md](docs/adr/0002-cranelift-jit-backend.md)

## 核心特性

### 蓝图制图模块化桌面端（Tauri 2 + Svelte 5）
- **Blender 风格递归二分多工作区**：内置 5 套工作区预设（`布局 / 编曲 / 混音 / 设备 / 节点`）与 9 个可任意左右/上下拆分及切换的独立面板（`[01] 时间线`、`[02] 轨道`、`[03] 片段`、`[04] 混音台`、`[05] 设备链`、`[06] 走带`、`[07] 钢琴窗`、`[08] 命令日志`、`[09] 节点图`），内置中英双语切换。
- **立体声多轨编曲、片段循环/自动交叉淡化/原地并轨、瞬态切片、变速拍号轨与全栈 MIDI 表情**：时间线支持 MIDI 片段与音频素材轨（WAV / FLAC / MP3）双声道波形渲染、**非破坏性片段循环平铺（Loop）与单片段静音（`0`）**、**同轨重叠音频自动等功率交叉淡化（X 型可视化）**、片段复制（`Ctrl+D`）与**原地并轨合并（`clip.consolidate`）**、音频片段原地倒放（`REV` 镜像波形）、实时 4 点 Hermite 变速变调与纯安全 WSOLA 保调时间拉伸、一键**适配小节数（Fit-to-Bars）**、纯安全高频内容（HFC）音频瞬态检测切分与 MIDI 鼓组律动提取（`clip.slice_transients`，单步撤销）、可折叠**速度/拍号事件轨（Tempo Map）**、播放头精确片段切割（`S`）、可拖拽工程段落标记（`M`）、轨道/总线 8 色蓝图语义色标与轨道复制/排序、标准 SMF MIDI（`.mid`）完整 CC/弯音导入导出、4 曲线淡入淡出、无损轨道冻结/解冻、参数自动化子轨及 `?` 全局快捷键速查弹窗；钢琴卷帘支持琴键试听、电脑键盘弹奏、12 根音 × 8 模式音阶高亮吸附、量化/摇摆/人性化、移调、`Ctrl+C/V/D` 剪贴板及多通道 **MIDI 表情编辑器**（力度 / 弯音 / CC1 / CC11 / CC64 延音阶跃 / CC74）。
- **实时录音、外接 MIDI 键盘与原生节拍器**：内置引擎原生零分配节拍器（1200 Hz 重音 / 800 Hz 轻音，支持 `0 / 1 / 2` 小节非阻塞预备拍，离线导出绝不泄漏）；支持通过 `cpal` 录制麦克风/声卡音频（零分配环缓冲、自动重采样、WAV 编码与 `blake3` 去重落盘）及通过 `midir` 接入外接 MIDI 键盘（完整透传并同步录制音符、延音踏板 CC64、调制轮与弯音事件，兼容电脑键盘/钢琴窗），每条轨道支持 `R` 武装与实时输入电平表，整次录音一键单步撤销。
- **低延迟混音台、母带设备链、多级编组/真侧链路由与实时频谱/LUFS 监测**：60Hz 轨道/自定义总线/主总线全通道立体声峰值电平表、母带主总线完整透明节点组与 CLAP 设备链、统一 Track+Bus+Sidechain DAG 无环路由与多跳 PDC 延迟补偿（支持轨道推子前/推子后及自定义总线作为侧链源，导出分轨同步保活侧链抽吸）、零音频线程开销的 24 段 ISO 对数实时频谱分析仪（31.5 Hz – 16 kHz）、ITU-R BS.1770-4 瞬时/短时/门控综合 LUFS 与立体声相位相关监测表；拖动推子/旋钮走无锁实时控制通道，松手自动按手势合并为单条撤销记录。
- **母带级多格式导出与批量分轨（Stems）**：支持 `16-bit PCM` / `24-bit PCM` / `32-bit Float` 立体声 WAV 导出、峰值（dBFS）与 ITU-R BS.1770 LUFS 流媒体响度归一化（带安全防削波天花板）、全工程/循环/段落标记快捷区间，以及 `render.stems` 一键按推子前/推子后批量导出轨道、总线与主输出分轨。

### 统一可视化节点图编辑器（Audio Blender）
- **双层贯通视图（Geometry Nodes 模式）**：顶层画布直观展示当前轨道/总线的设备链信号流（输入 → 透明节点组 / CLAP 插件 → 总线/主输出）；双击或按 `Tab` 即可钻入任意透明 `NodeGroup` 内部查看与改线，支持嵌套子组面包屑导航。
- **55 项公开原语（12 分类）与 22 个零黑箱透明内置预设**：涵盖 `io.sidechain_in`、`io.pitch_bend`、`io.midi_cc`、PolyBLEP 方波/PWM、PolyBLAMP 三角波、全 8 模式 RBJ 均衡/全通/滤波器、`math.tanh`、包络跟随器、立体声软拐点压缩器、砖墙峰值限制器、侧链噪声门、立体声降采样破碎器与 M/S 立体声宽度，全部内置预设均由公开原语拼装，打开即可透视、改造与学习：
  - 乐器（9 项）：透明多泛音钢琴（`RepeatZone` 8 阶泛音）、基础合成器、双算子音频速率 FM 合成器、透明减法方波主音、透明宽声场铺底（`RepeatZone` 4 阶失谐 + M/S 宽度）、透明合成底鼓、透明 GM 鼓组套件（`preset.drum.kit`，4 键区实时合成）、透明物理感拨弦合成器（`preset.synth.pluck`，拨片噪声瞬态 + `RepeatZone` 5 阶指数泛音滚降）、基础采样器。
  - 效果器（13 项）：透明三段参数均衡器、透明立体声压缩器、透明侧链压缩器、透明母带砖墙限制器（`preset.fx.limiter`）、透明侧链噪声门（`preset.fx.gate`）、透明温暖饱和器、透明 Lo-Fi 降采样破碎器（`preset.fx.bitcrusher`）、立体声低通滤波器、立体声反馈延迟、多抽头立体声混响（`RepeatZone` 6 阶）、立体声合唱、透明四级全通立体声移相器（`preset.fx.phaser`，`RepeatZone` 4 阶全通 + 反相立体声 LFO）、立体声增益。
- **完整 Blender 节点交互与安全预设编辑**：
  - 支持 `Shift+A` 分类模糊搜索添加、类型校验贝塞尔连线（单输入自动替换、拖空断线）、框选多选、`Shift+D` 复制、`Del`/`X` 删除、`M` 节点旁路/连线静音、`Ctrl+G` 选中成组、`Ctrl+Alt+G` 节点组解组、`Tab` 进出组、`N` 检视器与 `NodeGroupInterface` 公开端口编辑器、`Home`/`F` 视角适配、`RepeatZone` 虚线框体可视化与迭代/携带槽编辑，以及未连线控制端口的内联可拖 `NumberField`。
  - 工程内可直接编辑内置预设，并提供一键 **「独立为副本 (`Make Single-User`)」** 与 **「恢复预设默认」**；节点坐标与视角存入伴随文件 `ui_layout.json`（配确定性拓扑自动排版），不污染 `project.json` 与音乐撤销栈。
  - **可分享透明预设包（`.aurpreset`）与预设浏览器**：支持一键打包导出任意节点组及其全部传递嵌套子组、可选采样与 `ui_layout.json` 坐标为防路径穿越的 `.aurpreset` 单文件（导入时自动重映射 `GroupId` / 采样 `blake3` 去重并保护内置 `preset.*` 标识），内置统一预设浏览器检索 22 项内置预设、工程自定义组与用户本地预设目录，支持一键挂载。

### 单一 IR DSP 内核、Cranelift JIT 与可靠 CLAP 插件宿主
- **零堆分配实时执行器与跨平台原生 JIT**：核心 `aurtrack-dsp` 永久维持纯安全 Rust（`#![forbid(unsafe_code)]`）块级 SSA 图编译器（常量折叠 / CSE / LICM）与 64 帧立体声块参考执行器；独立隔离 crate `aurtrack-dsp-jit` 在 `x86_64` 与 `aarch64` 上直接消费同一套 `CompiledGraph` IR，通过 Cranelift 将纯 SSA 数学与立体声路由内联为原生机器码，有状态原语经零 `unsafe` 跳板复用参考实现（音频线程严格零堆分配/零释放，实时回放、轨道冻结与离线 WAV 渲染共用同一后端且逐位一致，支持 `AURTRACK_DSP_BACKEND=interpreter` 一键回退，其余架构自动回落至解释器）。
- **隔离防崩 CLAP 宿主与原生 GUI 窗口**：同时支持 CLAP 效果器与乐器，采用独立子进程（`aurtrack-plugin-scanner`）隔离第三方插件扫描崩溃风险并自动探测 GUI 能力；支持在纯净无 WebView 遮挡的原生 OS 窗口中嵌入第三方 CLAP 插件界面（严格绑定 OS 主线程、支持 DPI 缩放与 `HostTimer` 重绘），并通过无锁 `rtrb` 通道实现插件界面 ↔ DAW 的双向参数实时同步与手势撤销合并，同时保留自动参数面板与仓内无头可测 CLAP GUI 测试夹具。

### 文件夹工程与人机同权（CLI / MCP）
- **文件夹工程、崩溃自动恢复、开箱模板库与安全归档**：`project.json`（纯音乐/DSP 数据）+ `ui_layout.json`（可选节点排版伴随文件）+ `blake3` 去重 `media/` + 可重建波形峰值 `cache/`，支持一键导出/导入防路径穿越（Zip Slip）的 `.aurtrack.zip` 单文件归档；内置 **30 秒原子落盘崩溃自动恢复**（`autosave.json`，正常保存或优雅退出自动清理，异常重开顶部一键恢复或放弃）与 **4 套可立即回放的透明工程模板**（`Ctrl+N` 启动模板向导：空白钢琴、128 BPM 电子侧链律动、82 BPM Lo-Fi 爵士钢琴与 110 BPM 四轨乐队子混音母带模板）。
- **100 条高正交统一命令与纯安全应用扩展层（`aurtrack-extension` + `Ctrl+K`）**：桌面 UI、CLI 与 MCP 共用同一套静态命令注册表与 `schemars` 自动 JSON Schema，经 256 位随机 Bearer 令牌本地 IPC 即时推送同步，支持 `transaction.batch` 原子批处理单步撤销、`dry_run` 预演及客观音频分析；内置纯安全扩展引擎支持声明式命令宏（`macro`）与带超时/防逃逸/三档权限白名单（`read_only` / `edit_document` / `render_export`）的隔离外部脚本（`process`），随仓附带母带三件套、混音编组模板与和弦进行生成器三大开箱扩展，桌面端按 `Ctrl+K` 随时模糊检索并自动生成参数表单一键执行（单步撤销）。

## 仓库结构

```text
crates/
  aurtrack-core/          立体声音频块、强类型 ID、MIDI 表情事件、Tick/Frame/TempoMap 解析时钟与侧链契约
  aurtrack-graph/         统一节点图、55 项公开原语目录（12 分类）、校验器与 22 项零黑箱透明内置预设
  aurtrack-media/         WAV/FLAC/MP3 解码、16/24/32-bit WAV 编码、Hermite/WSOLA 拉伸、瞬态检测、SMF MIDI 与波形缓存
  aurtrack-doc/           工程文件夹模型、循环/静音/自动交叉淡化、轨道色标、MIDI 表情、原子崩溃恢复与 .aurpreset
  aurtrack-dsp/           统一块级 SSA 图编译器、优化器、复音延音/弯音/CC/限制器/噪声门/破碎器与零 unsafe JIT ABI
  aurtrack-dsp-jit/       基于 Cranelift 的跨平台原生 JIT 后端（x86_64 / aarch64，独立 unsafe 隔离，全 22 预设同步）
  aurtrack-host/          CLAP 插件宿主（原生 GUI 嵌入、MIDI CC/弯音透传、参数回流）与多安装目录自适应隔离扫描器
  aurtrack-clap-fixture/  仓内真实 CLAP 测试夹具（含纯安全 GUI 夹具 + 复音合成器）
  aurtrack-engine/        立体声多轨调度、循环平铺/自动交叉淡化、倒放/拉伸、表情/侧链与多跳 PDC、分轨与 24 段 FFT/LUFS
  aurtrack-io/            基于 cpal 的跨平台音频输入/输出流与基于 midir 的外接 MIDI（音符/CC/弯音）输入
  aurtrack-command/       100 条高正交统一命令注册表、有界撤销/重做、手势合并、事务与路径查询
  aurtrack-extension/     纯安全应用扩展引擎（extension.json 清单校验、权限白名单、Macro/Process 双执行器与三大内置扩展）
  aurtrack-ipc/           127.0.0.1 本机令牌鉴权会话服务端与自动重连客户端
  aurtrack-runtime/       运行时组合根、片段并轨、瞬态切分、4 套内置模板、分轨导出、扩展调度、实时预览平面与 E2E 回归
  aurtrack-cli/           无头命令行工具（支持桌面 IPC、`--local` 与 `--stdin` JSONL）
  aurtrack-mcp/           MCP JSON-RPC 2.0 适配器（注册表精确映射，零手工 Schema 漂移）
shells/
  desktop/                Tauri 2 桌面外壳（tauri-specta 自动绑定、30 秒原子崩溃恢复、原生对话框与 60Hz 遥测）
ui/                       Svelte 5 + TypeScript + Vite + Vitest 蓝图模块化桌面前端（中/英双语）
docs/                     架构决策记录（ADR）与术语表
scripts/                  工程门禁校验脚本与 Windows 一键启动脚本
```

## 快速开始与构建验证

前置环境：Rust 1.89+、Node.js 24+、pnpm 11+（Linux 桌面编译需 `libasound2-dev`、`libwebkit2gtk-4.1-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`、`patchelf`）。

### Windows 一键启动桌面端

双击运行 [scripts/start-desktop.bat](scripts/start-desktop.bat)（首次运行自动构建前端与 Release 独立可执行文件，之后秒开）；开发热更新可使用：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/start-desktop.ps1 -Dev
```

### 全量构建与测试验证

```bash
# 1. 安装前端与提交钩子依赖
pnpm install

# 2. 校验工程门禁与 Rust 代码格式
pnpm guardrails
cargo fmt --all -- --check

# 3. 前端类型检查、Vitest 单测与生产构建
pnpm --dir ui check
pnpm --dir ui test
pnpm --dir ui build

# 4. Rust 全仓 Clippy、构建 CLAP 夹具与隔离扫描器并运行全部测试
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
# 构建前端并直接运行桌面端（默认内嵌 ui/dist，无需常驻开发服务器）
pnpm --dir ui build
cargo run --release -p aurtrack-desktop

# 命令行连接运行中的桌面会话，或使用 --local 无头独立执行
cargo run -p aurtrack-cli -- --help
cargo run -p aurtrack-cli -- --local system.describe

# 启动 MCP 服务端（默认懒连接桌面端，支持 --local 独立运行）
cargo run -p aurtrack-mcp -- --help
```

## 路线图

- **M1（已完成）**：完整立体声 DAW 底座、透明节点组编译执行、真实 CLAP 效果器与乐器宿主、文件夹工程、安全 CLI / MCP 闭环与 Tauri 2 + Svelte 5 桌面端。
- **M2.1（已完成）**：蓝图制图模块化多工作区、双层贯通统一可视化节点图编辑器（全套 Blender 核心交互、`RepeatZone` 框体、`ui_layout.json` 伴随排版）、9 项透明内置预设与 60 条细粒度正交命令。
- **M2.2（已完成）**：时间线参数自动化曲线（逐位一致、`Linear/Smooth/Step`、6 条命令）、实时音频/外接 MIDI 录制与引擎原生节拍器（含预备拍与单步撤销）、CLAP 插件原生 GUI 窗口（OS 主线程亲和、无锁双向参数回流与无头 CI 夹具）。
- **M3（已完成）**：`.aurpreset` 透明预设包与统一预设浏览器、标准 SMF MIDI（`.mid`）导入导出、音频剪辑 4 曲线淡入淡出、原地无损轨道冻结/解冻（32-bit float + PDC 对齐）、以及基于同一套块级 SSA IR 的跨平台 Cranelift 原生 JIT 后端（`aurtrack-dsp-jit`，`x86_64` / `aarch64`，76 条统一命令）。
- **M4（已完成）**：48 项公开 DSP 原语（新增 PolyBLEP 方波/PWM、PolyBLAMP 三角波、全 7 模式 RBJ 均衡/滤波、`math.tanh`、包络跟随器、立体声软拐点压缩器与 M/S 立体声宽度及 `Dynamics` 分类）、15 项零黑箱内置透明预设（新增三段 EQ、平行压缩器、温暖饱和器、PWM 主音、4 阶 `RepeatZone` 宽声场铺底与合成底鼓）、旧工程内置预设自动补全与 Cranelift JIT 全量同步回归。
- **M5（已完成）**：时间线片段精确切割（`clip.split`）与工程段落标记（`marker.*` + `/markers` 查询）、钢琴窗专业编曲工具（`note.quantize` 量化/摇摆/确定性人性化、12 根音 × 8 模式音阶参考高亮与调内吸附、移调与 `Ctrl+C/V/D` 多选剪贴板）、以及零音频线程开销的 24 段 ISO 对数实时频谱分析仪与 ITU-R BS.1770-4 LUFS / 立体声相位相关监测表（81 条统一命令）。
- **M6（已完成）**：母带主总线设备链（`master_devices`）、多级编组总线路由（Bus→Bus DAG + 环路检测 + 多跳 PDC + `bus.send_set` + 60Hz 总线实时电平表）、母带级多格式与批量分轨导出（16/24/32-bit WAV、Peak / BS.1770 LUFS 归一化与 `render.stems`），以及纯安全应用扩展层 `aurtrack-extension`（清单/权限白名单、Macro & 超时隔离 Process、三大内置开箱扩展、`extension.list/run` 与全局 `Ctrl+K` 快捷指令面板，85 条统一命令）。
- **M7（已完成）**：音频片段倒放 / 4 点 Hermite 实时变速变调 / 纯安全 WSOLA 保调时间拉伸、多轨/总线真侧链路由（第 49 原语 `io.sidechain_in`、第 16 预设 `preset.fx.sidechain_compressor`、统一 Track+Bus+Sidechain DAG 与多跳 PDC、`device.set_sidechain` 与 Cranelift JIT `0.000e0` 同步）、解析高精度 `TempoMap` 变速与拍号事件轨（`Step / Linear`、`tempo.*`、`timesig.set`、时间线可折叠速度/拍号子轨与零分配节拍器同步，90 条统一命令），以及跨平台原生桌面安装器打包（Windows NSIS/MSI、macOS DMG、Linux DEB/AppImage 与多安装路径自适应 CLAP 扫描器）。
- **M8（已完成）**：全栈 MIDI CC / 弯音 / 延音踏板表情系统（第 50–51 原语 `io.pitch_bend` 与 `io.midi_cc`、复音引擎原生 CC64 延音与 ±2 半音弯音 + Cranelift JIT `0.000e0`、CLAP `MidiEvent` 零分配透传、SMF `.mid` CC/弯音导入导出、`midir` 实时表情录制与多通道钢琴窗表情编辑器）、纯安全音频瞬态检测切分与第 17 个透明内置预设 `preset.drum.kit`（GM 4 键区透明合成鼓组、`clip.slice_transients` 音频切分与鼓组律动提取单步撤销），以及 30 秒原子落盘崩溃自动恢复（`autosave.json` + 启动恢复横幅）与 4 套开箱即用可回放工程模板（`project.templates` / `project.create_from_template` + `Ctrl+N` 模板向导，96 条统一命令）。
- **M9（已完成）**：非破坏性 MIDI/音频片段循环平铺（`loop_enabled` / `loop_length`、2 ms 循环接缝微淡变）、单片段静音（`0`）、同轨音频自动等功率交叉淡化（`auto_crossfade` + X 型可视化）、`clip.duplicate`（`Ctrl+D`）与 `clip.consolidate`（MIDI 展平与音频离线原地并轨单步撤销）；55 项公开原语（新增 `filter.biquad.allpass`、`dynamics.limiter`、`dynamics.gate`、`dynamics.bitcrush`）与 22 项零黑箱透明预设（新增母带限制器、侧链噪声门、四级全通移相器、Lo-Fi 破碎器与物理感拨弦合成器，Cranelift JIT 全量 `0.000e0` + 0 RT 分配）；轨道/总线 8 色蓝图语义色标、`track.duplicate`、`track.reorder`（达成 **100 条统一命令**）、音频 Fit-to-Bars 一键贴合小节数与 `?` 交互式快捷键速查弹窗。
