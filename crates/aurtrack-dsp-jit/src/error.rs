//! `aurtrack-dsp-jit` 的编译与目标平台错误类型。

use thiserror::Error;

/// Cranelift JIT 后端编译期错误。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JitError {
    /// 当前目标 CPU 架构尚未启用 Cranelift 原生 JIT（仅支持 `x86_64` 与 `aarch64`）。
    #[error("当前目标架构不支持 Cranelift JIT 后端，请回退至内置安全解释器")]
    UnsupportedTarget,

    /// 输入的 `CompiledGraph` 违反 SSA 拓扑、类型、参数或槽位边界契约。
    #[error("无法将非法的 CompiledGraph 编译为 JIT 机器码：{0}")]
    InvalidGraph(String),

    /// Cranelift ISA 初始化、IR 校验、函数编译或链接阶段失败。
    #[error("Cranelift JIT 编译失败：{0}")]
    Cranelift(String),
}
