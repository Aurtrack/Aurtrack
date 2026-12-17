use std::fmt;
use std::sync::Arc;

use aurtrack_core::{BlockProcessor, CoreError, NodeId, SampleRate};
use aurtrack_dsp::{CompiledGraph, SubblockBackend};

/// 第三方插件实例化抽象工厂，用于向引擎注入真实 CLAP 宿主并保持依赖单向。
///
/// `aurtrack-engine` 不直接依赖 `aurtrack-host`，而是由上层运行时实现本特征。
pub trait PluginFactory: Send + Sync {
    /// 按路径、插件标识与可选 Base64 状态实例化并准备好一个立体声 `BlockProcessor`。
    fn load_clap(
        &self,
        path: &str,
        plugin_id: &str,
        state_base64: Option<&str>,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError>;

    /// 按设备槽位 ID 实例化并准备一个立体声 CLAP `BlockProcessor`（默认转发至 `load_clap`）。
    ///
    /// 桌面运行时可覆写本方法以将活体插件句柄按 `NodeId` 登记到 GUI 与参数回流注册表。
    fn load_clap_for_slot(
        &self,
        _slot_id: &NodeId,
        path: &str,
        plugin_id: &str,
        state_base64: Option<&str>,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError> {
        self.load_clap(path, plugin_id, state_base64, sample_rate, max_block_frames)
    }
}

/// 空插件工厂：用于无第三方插件或纯内置透明节点图测试与离线渲染场景。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoopPluginFactory;

impl PluginFactory for NoopPluginFactory {
    fn load_clap(
        &self,
        path: &str,
        plugin_id: &str,
        _state_base64: Option<&str>,
        _sample_rate: SampleRate,
        _max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError> {
        Err(CoreError::Processor(format!(
            "当前未挂载 CLAP 插件宿主，无法加载插件 `{plugin_id}`（路径：{path}）"
        )))
    }
}

/// 透明节点图子块求值后端抽象工厂，用于向引擎注入可选原生 JIT 后端并保持依赖单向。
///
/// `aurtrack-engine` 不直接依赖 `aurtrack-dsp-jit`，而是由上层运行时按需实现本特征。
pub trait DspBackendFactory: Send + Sync + fmt::Debug {
    /// 为已编译的 SSA 节点图构建可选自定义子块求值后端；返回 `None` 时回退至纯安全解释器。
    fn build_backend(&self, compiled: &Arc<CompiledGraph>) -> Option<Arc<dyn SubblockBackend>>;
}

/// 空 DSP 后端工厂：始终返回 `None`，强制使用 `aurtrack-dsp` 内置纯安全参考解释器。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoopDspBackendFactory;

impl DspBackendFactory for NoopDspBackendFactory {
    fn build_backend(&self, _compiled: &Arc<CompiledGraph>) -> Option<Arc<dyn SubblockBackend>> {
        None
    }
}
