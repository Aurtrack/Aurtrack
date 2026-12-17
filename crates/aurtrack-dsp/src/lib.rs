//! 职责：
//! - 提供 Aurtrack v1 唯一一套统一的块级透明节点图编译器与立体声块执行器
//! - 将任意合法 `NodeGroup` / `NodeGraph`（含节点组内联与 `RepeatZone` 循环展开）编译为平坦拓扑 SSA IR
//! - 执行编译期常量折叠、公共子表达式消除（CSE）、死代码消除（DCE）、`RepeatZone` 循环不变式提升（LICM）与标量速率提升
//! - 通过预分配的 `EvalBuffers`、`InstanceState` 与确定性 `VoiceAllocator` 实现实时零分配、零锁、零 panic 的 `BlockProcessor`
//! - 通过零 `unsafe` 的 `SubblockBackend` 与 `jit_abi` 暴露最小子块执行边界，供外部 JIT 后端复用有状态内核
//!
//! 禁止：
//! - 引入任何 `unsafe` 代码、平台汇编、JIT（如 Cranelift）或多套互斥回退解释器
//! - 在音频线程路径（`BlockProcessor::process` / `reset`）触发堆分配、锁争用、日志输出或 panic
//! - 使用 `UnsafeCell` + `unsafe impl Sync` 跨线程共享可变 DSP 运行态

#![forbid(unsafe_code)]

mod compiler;
mod error;
mod eval;
mod ir;
pub mod jit_abi;
mod math;
mod optimize;
mod processor;
mod sample_bank;
mod state;

#[cfg(test)]
mod tests;

pub use compiler::{compile_graph_ir, compile_group_ir};
pub use error::DspError;
pub use ir::{
    BinaryOp, BiquadMode, CompileOptions, CompiledGraph, EvalRate, IrInstr, IrOp, NoteField,
    OptimizationStats, OscKind, StateLayout, UnaryOp, ValId, ValType,
};
pub use jit_abi::SubblockBackend;
pub use processor::{
    CompiledGroupProcessor, compile_graph, compile_graph_with_options, compile_group,
    compile_group_with_options,
};
pub use sample_bank::{SampleBank, SampleData};
pub use state::{DEFAULT_POLYPHONY, EvalBuffers, MAX_POLYPHONY, MIN_POLYPHONY};
