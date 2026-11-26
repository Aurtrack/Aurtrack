use thiserror::Error;

/// 基础域类型与块处理器契约的统一错误。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CoreError {
    #[error("标识不合法：{0}")]
    InvalidId(String),
    #[error("采样率不合法：{0}，请提供 8000 到 384000 之间的正整数")]
    InvalidSampleRate(u32),
    #[error("速度不合法：{0}，请提供 20 到 999 之间的有限数")]
    InvalidTempo(f64),
    #[error("拍号不合法：{numerator}/{denominator}，分母须为 1、2、4、8、16 或 32")]
    InvalidTimeSignature { numerator: u8, denominator: u8 },
    #[error("MIDI 音高超出范围：{0}，须在 0 到 127 之间")]
    InvalidMidiPitch(u8),
    #[error("音频块长度超限：{actual} > {max}")]
    BlockSizeExceeded { actual: usize, max: usize },
    #[error("左右声道长度不一致：左 {left}，右 {right}")]
    ChannelLengthMismatch { left: usize, right: usize },
    #[error("处理器执行失败：{0}")]
    Processor(String),
}
