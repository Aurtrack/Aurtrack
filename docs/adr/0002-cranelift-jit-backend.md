# ADR 0002: 基于单一 SSA IR 的 Cranelift 原生 JIT 后端

- **状态**：已采纳（2026-12-17）
- **关联**：[ADR 0001](0001-architecture-foundation.md)、[AGENTS.md](../../AGENTS.md)

## 背景

ADR 0001 预留了在同一套块级 SSA IR 上挂接跨平台机器码后端的演进路径。随着 `RepeatZone` 展开规模增大（例如 8 泛音透明钢琴叠加 6 阶多抽头混响与合唱），纯 Rust 解释器在每条纯数学与路由指令上仍需执行 `match` 分发与间接索引。

同时，`aurtrack-dsp` 必须永久维持 `#![forbid(unsafe_code)]` 与纯安全参考语义，避免 JIT 内存管理或函数指针转换污染核心 DSP 编译器与优化器。

## 决策

1. **独立隔离 crate（`crates/aurtrack-dsp-jit`）**：
   - `aurtrack-dsp` 保持 `#![forbid(unsafe_code)]`，仅暴露极小的零 `unsafe` 扩展点 `SubblockBackend` 与 `jit_abi`（`#[repr(C)]` `JitCallFrame`、`JitEvalHost` 与单一 `extern "C"` 跳板 `jit_eval_instr`）。
   - `crates/aurtrack-dsp-jit` 加入 `scripts/check-guardrails.mjs` 的 `UNSAFE_ALLOWED_CRATES` 白名单，并强制开启 `unsafe_op_in_unsafe_fn = "deny"` 与 `clippy::undocumented_unsafe_blocks = "deny"`。
2. **单一 IR 与双层执行**：
   - `aurtrack-dsp-jit` 直接消费 `aurtrack-dsp::CompiledGraph`（扁平无分支 SSA，64 帧固定块长），复用 `CompiledGroupProcessor` 的样本级事件切分、5 ms 参数平滑器与复音 `VoiceAllocator`。
   - 所有纯 SSA 数学与立体声路由原语内联为 Cranelift 原生机器码（`x86_64` 与 `aarch64`），保留除零保护、`sqrt` 负数保护与 `EvalRate::Scalar` 掩码语义。
   - 6 个有状态 DSP 原语（`OscTone`/`OscNoise`/`EnvAdsr`/`Biquad`/`DelayStereo`/`BufferSample`）、超越函数（`Sin`/`Cos`/`Exp`/`Pow`）、`IntRound` 与 `StereoPan` 通过 `jit_abi::jit_eval_instr` 直调 `aurtrack-dsp` 既有实现，确保数值精度、舍入规则、非正规数刷新与 PolyBLEP 行为零漂移。
3. **音频线程与生命周期安全**：
   - Cranelift 编译与 `JITModule::finalize_definitions` 仅发生在后台编译/控制线程，绝不在音频线程执行。
   - 每次调用 `jit_eval_instr` 后刷新 `JitCallFrame` 中的 `slots_ptr` / `is_scalar_ptr`，确保指针严格满足 Stacked Borrows / Tree Borrows。
   - `JITModule` 与 `CraneliftKernel` 同生命周期，热替换退役后经 `retired_rx` 交由控制线程释放（`free_memory`），音频线程保持零分配、零释放、零锁。
   - 不支持的架构或设置环境变量 `AURTRACK_DSP_BACKEND=interpreter` 时自动回落至纯安全参考解释器。

## 后果

- **正面**：核心 `aurtrack-dsp` 零 `unsafe` 承诺不变；全部 9 项内置透明预设与边界用例在 Windows/Linux `x86_64` 与 macOS `aarch64` CI 上持续执行与参考解释器的等价性回归测试（最大误差 `< 1e-5`）与零分配校验。
- **权衡**：新增 `cranelift-*` 依赖（`Apache-2.0 WITH LLVM-exception`，与 GPL-3.0-or-later 完全兼容），需在 CI 中持续通过 `cargo-deny` 审计并维护 MSRV 对齐。
