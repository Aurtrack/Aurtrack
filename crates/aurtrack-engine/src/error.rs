use aurtrack_core::{AssetId, CoreError, NodeId};
use aurtrack_doc::DocError;
use aurtrack_dsp::DspError;
use aurtrack_media::MediaError;
use thiserror::Error;

/// 音频引擎准备、无锁控制、插件装配与离线渲染的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("基础音频类型或处理器错误：{0}")]
    Core(#[from] CoreError),

    #[error("工程文档校验失败：{0}")]
    Doc(#[from] DocError),

    #[error("透明节点图编译或运行配置失败：{0}")]
    Dsp(#[from] DspError),

    #[error("媒体解码或重采样失败：{0}")]
    Media(#[from] MediaError),

    #[error("引擎配置不合法：{0}")]
    InvalidConfig(String),

    #[error("无锁控制通道已满，无法发送：{0}")]
    ChannelFull(&'static str),

    #[error("引用的音频素材尚未加载到媒体仓库：{0}")]
    MissingAsset(AssetId),

    #[error("加载设备 `{node_id}` 的 CLAP 插件 `{plugin_id}` 失败：{reason}")]
    PluginLoad {
        node_id: NodeId,
        plugin_id: String,
        reason: String,
    },

    #[error("音频渲染失败：{0}")]
    Render(String),
}
