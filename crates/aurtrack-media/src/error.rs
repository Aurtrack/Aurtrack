use aurtrack_core::CoreError;
use thiserror::Error;

/// 音频媒体编解码、重采样与波形缓存的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("音频核心参数不合法：{0}")]
    Core(#[from] CoreError),
    #[error("不支持的音频格式：{0}")]
    UnsupportedFormat(String),
    #[error("音频解码失败：{0}")]
    Decode(String),
    #[error("音频编码失败：{0}")]
    Encode(String),
    #[error("音频重采样失败：{0}")]
    Resample(String),
    #[error("MIDI 文件处理失败：{0}")]
    Midi(String),
    #[error("内容哈希格式不合法：{0}")]
    InvalidContentHash(String),
    #[error("波形峰值缓存已损坏或校验失败：{0}")]
    CorruptCache(String),
    #[error("参数不合法：{0}")]
    InvalidParameter(String),
    #[error("左右声道采样帧数不一致：左 {left}，右 {right}")]
    ChannelLengthMismatch { left: usize, right: usize },
    #[error("音频数据为空，无法完成处理")]
    EmptyAudio,
}
