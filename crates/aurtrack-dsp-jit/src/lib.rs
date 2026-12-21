//! 职责：
//! - 将 `aurtrack-dsp::CompiledGraph`（平坦无分支块级 SSA IR）在 `x86_64` / `aarch64`
//!   上通过 Cranelift 编译为原生机器码，并实现 `aurtrack_dsp::SubblockBackend`
//! - 将纯 SSA 数学与立体声路由原语（含 `StereoWidth`）直接内联为机器码，保留除零、负数开方、
//!   非有限数归零与 `EvalRate` 标量掩码语义；有状态 DSP（含 `EnvFollower` 与 `CompressorStereo`）、
//!   超越函数（含 `Tanh`）、`IntRound`、`Pow` 与 `StereoPan` 通过 `jit_abi::jit_eval_instr`
//!   复用解释器实现以保证零漂移
//! - 提供基于环境变量 `AURTRACK_DSP_BACKEND` 的运行期后端选择策略与便捷处理器构造器
//!
//! 禁止：
//! - 在音频线程调用编译、链接（`finalize_definitions`）或释放 JIT 可执行内存（`free_memory`）
//! - 修改 `aurtrack-dsp` 的 `#![forbid(unsafe_code)]` 承诺或复制第二套 DSP 语义
//! - 编写缺少 `// SAFETY:` 说明的 `unsafe` 代码块，或在生产代码中使用 `unwrap()` / `expect()`

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod backend;
pub mod error;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod lower;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod lower_io;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod lower_math;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod lower_ops;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod lower_routing;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod validate;

use std::sync::Arc;

use aurtrack_dsp::{CompiledGraph, CompiledGroupProcessor, DspError, SubblockBackend};

pub use error::JitError;

/// 控制是否强制回退至内置解释器的环境变量名（值为 `interpreter`，忽略大小写）。
pub const BACKEND_ENV_VAR: &str = "AURTRACK_DSP_BACKEND";

/// 查询当前编译目标架构是否支持 Cranelift 原生 JIT 后端。
#[inline]
pub const fn is_jit_supported() -> bool {
    cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
}

/// 将已编译的 SSA 图 [`CompiledGraph`] 编译为线程安全的 Cranelift 原生子块后端。
///
/// 本函数会执行 IR 降级、Cranelift 优化与可执行页定型（`finalize_definitions`），
/// **必须在后台编译或控制线程调用，严禁在音频线程调用**。
pub fn compile_jit_backend(compiled: &CompiledGraph) -> Result<Arc<dyn SubblockBackend>, JitError> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        backend::compile_kernel(compiled)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = compiled;
        Err(JitError::UnsupportedTarget)
    }
}

/// 尝试为 `compiled` 编译并挂载 JIT 后端；若当前平台不支持或 JIT 编译失败，则静默回退
/// 至内置安全解释器。
///
/// 复音数 `polyphony` 直接透传给 [`CompiledGroupProcessor::from_compiled`]。
pub fn compile_processor_with_jit(
    compiled: CompiledGraph,
    polyphony: u16,
) -> Result<CompiledGroupProcessor, DspError> {
    let backend = compile_jit_backend(&compiled).ok();
    CompiledGroupProcessor::from_compiled(compiled, polyphony)
        .map(|processor| processor.with_backend(backend))
}

/// 按环境变量 [`BACKEND_ENV_VAR`] 与目标架构策略决定是否编译 JIT 后端：
/// - 若 `AURTRACK_DSP_BACKEND` 为 `interpreter`（忽略大小写与首尾空白），返回 `Ok(None)`；
/// - 若当前架构不支持 JIT，返回 `Ok(None)`；
/// - 否则调用 [`compile_jit_backend`] 并返回 `Ok(Some(backend))`。
pub fn compile_with_env_policy(
    compiled: &CompiledGraph,
) -> Result<Option<Arc<dyn SubblockBackend>>, JitError> {
    if std::env::var(BACKEND_ENV_VAR)
        .is_ok_and(|value| value.trim().eq_ignore_ascii_case("interpreter"))
    {
        return Ok(None);
    }
    if !is_jit_supported() {
        return Ok(None);
    }
    compile_jit_backend(compiled).map(Some)
}
