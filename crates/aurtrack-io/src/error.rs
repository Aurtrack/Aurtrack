use thiserror::Error;

/// 音频设备枚举与输出流生命周期错误。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum IoError {
    #[error("找不到可用的音频输出设备")]
    NoOutputDevice,
    #[error("找不到指定名称的音频输出设备：{0}")]
    DeviceNotFound(String),
    #[error("枚举音频设备失败：{0}")]
    Enumerate(String),
    #[error("读取设备配置失败：{0}")]
    Config(String),
    #[error("设备采样率不合法：{0}")]
    InvalidSampleRate(u32),
    #[error("不支持的设备采样格式：{0}")]
    UnsupportedFormat(String),
    #[error("创建音频输出流失败：{0}")]
    BuildStream(String),
    #[error("启动音频输出流失败：{0}")]
    PlayStream(String),
}
