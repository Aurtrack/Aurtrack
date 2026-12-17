use std::sync::Arc;

use aurtrack_dsp::{CompiledGraph, SubblockBackend};
use aurtrack_engine::DspBackendFactory;

/// 默认 Cranelift 原生 JIT 子块后端工厂。
///
/// 编译期仅在 `x86_64` / `aarch64` 启用原生机器码后端，运行期遵循环境变量
/// `AURTRACK_DSP_BACKEND=interpreter` 强制回退策略；若单张图编译失败或平台不支持，
/// 则自动返回 `None` 无感回落至 `aurtrack-dsp` 纯安全参考解释器，绝不中断音频播放。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CraneliftDspBackendFactory;

impl DspBackendFactory for CraneliftDspBackendFactory {
    fn build_backend(&self, compiled: &Arc<CompiledGraph>) -> Option<Arc<dyn SubblockBackend>> {
        match aurtrack_dsp_jit::compile_with_env_policy(compiled) {
            Ok(backend) => backend,
            Err(err) => {
                // 仅在控制/编译线程输出至 stderr，避免干扰 CLI / MCP 的 stdout JSON 协议流。
                eprintln!("[aurtrack-dsp-jit] 节点图 JIT 编译失败，已回退至内置解释器：{err}");
                None
            },
        }
    }
}
