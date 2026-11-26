use aurtrack_core::{BlockProcessor, CoreError, SampleRate};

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
