use std::fs;
use std::path::Path;

use aurtrack_core::{STEREO_CHANNELS, SampleRate, safe_clamp_f32};

use crate::MediaError;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const PCM_I16_BITS_PER_SAMPLE: u16 = 16;
const FLOAT_F32_BITS_PER_SAMPLE: u16 = 32;
const PCM_HEADER_BYTES: usize = 44;
const FLOAT_HEADER_BYTES: usize = 58;

/// 将立体声 `f32` 缓冲编码为标准 16-bit PCM RIFF/WAVE 字节流（样本安全钳制在 `-1.0..=1.0`）。
pub fn encode_wav_i16_bytes(
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
) -> Result<Vec<u8>, MediaError> {
    let frames = validate_stereo_lengths(left, right)?;
    let bytes_per_frame = STEREO_CHANNELS * usize::from(PCM_I16_BITS_PER_SAMPLE / 8);
    let data_bytes = checked_data_bytes(frames, bytes_per_frame)?;
    let riff_size = checked_riff_size(PCM_HEADER_BYTES, data_bytes)?;

    let mut out = Vec::with_capacity(PCM_HEADER_BYTES + data_bytes as usize);
    let block_align = (STEREO_CHANNELS as u16) * (PCM_I16_BITS_PER_SAMPLE / 8);
    let byte_rate = sample_rate
        .as_u32()
        .checked_mul(u32::from(block_align))
        .ok_or_else(|| MediaError::Encode("计算 WAV 字节率发生整数溢出".to_owned()))?;

    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
    out.extend_from_slice(&(STEREO_CHANNELS as u16).to_le_bytes());
    out.extend_from_slice(&sample_rate.as_u32().to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&PCM_I16_BITS_PER_SAMPLE.to_le_bytes());

    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for (&sample_l, &sample_r) in left.iter().zip(right) {
        out.extend_from_slice(&f32_to_pcm_i16(sample_l).to_le_bytes());
        out.extend_from_slice(&f32_to_pcm_i16(sample_r).to_le_bytes());
    }
    Ok(out)
}

/// 将立体声 `f32` 缓冲写入标准 16-bit PCM WAV 文件。
pub fn write_wav_i16(
    path: impl AsRef<Path>,
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
) -> Result<(), MediaError> {
    let bytes = encode_wav_i16_bytes(sample_rate, left, right)?;
    fs::write(path, bytes)?;
    Ok(())
}

/// 将立体声 `f32` 缓冲编码为 IEEE Float 32-bit RIFF/WAVE 字节流（附带规范 `fact` 块）。
pub fn encode_wav_f32_bytes(
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
) -> Result<Vec<u8>, MediaError> {
    let frames = validate_stereo_lengths(left, right)?;
    let bytes_per_frame = STEREO_CHANNELS * usize::from(FLOAT_F32_BITS_PER_SAMPLE / 8);
    let data_bytes = checked_data_bytes(frames, bytes_per_frame)?;
    let riff_size = checked_riff_size(FLOAT_HEADER_BYTES, data_bytes)?;
    let frames_u32 = u32::try_from(frames)
        .map_err(|_| MediaError::Encode("帧数超出 RIFF/WAVE fact 块 32 位上限".to_owned()))?;

    let mut out = Vec::with_capacity(FLOAT_HEADER_BYTES + data_bytes as usize);
    let block_align = (STEREO_CHANNELS as u16) * (FLOAT_F32_BITS_PER_SAMPLE / 8);
    let byte_rate = sample_rate
        .as_u32()
        .checked_mul(u32::from(block_align))
        .ok_or_else(|| MediaError::Encode("计算 WAV 字节率发生整数溢出".to_owned()))?;

    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    // Microsoft 非 PCM 规范要求 fmt 块扩展字段 cbSize = 0 并包含 fact 块。
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&18_u32.to_le_bytes());
    out.extend_from_slice(&WAVE_FORMAT_IEEE_FLOAT.to_le_bytes());
    out.extend_from_slice(&(STEREO_CHANNELS as u16).to_le_bytes());
    out.extend_from_slice(&sample_rate.as_u32().to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&FLOAT_F32_BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());

    out.extend_from_slice(b"fact");
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.extend_from_slice(&frames_u32.to_le_bytes());

    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for (&sample_l, &sample_r) in left.iter().zip(right) {
        out.extend_from_slice(&sanitize_float_sample(sample_l).to_le_bytes());
        out.extend_from_slice(&sanitize_float_sample(sample_r).to_le_bytes());
    }
    Ok(out)
}

/// 将立体声 `f32` 缓冲写入 IEEE Float 32-bit WAV 文件。
pub fn write_wav_f32(
    path: impl AsRef<Path>,
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
) -> Result<(), MediaError> {
    let bytes = encode_wav_f32_bytes(sample_rate, left, right)?;
    fs::write(path, bytes)?;
    Ok(())
}

fn validate_stereo_lengths(left: &[f32], right: &[f32]) -> Result<usize, MediaError> {
    if left.len() != right.len() {
        return Err(MediaError::ChannelLengthMismatch {
            left: left.len(),
            right: right.len(),
        });
    }
    Ok(left.len())
}

fn checked_data_bytes(frames: usize, bytes_per_frame: usize) -> Result<u32, MediaError> {
    let total = frames
        .checked_mul(bytes_per_frame)
        .ok_or_else(|| MediaError::Encode("音频数据字节数溢出".to_owned()))?;
    u32::try_from(total)
        .map_err(|_| MediaError::Encode("音频数据超出标准 RIFF/WAVE 4 GiB 上限".to_owned()))
}

fn checked_riff_size(header_bytes: usize, data_bytes: u32) -> Result<u32, MediaError> {
    let header_after_riff = u32::try_from(header_bytes.saturating_sub(8))
        .map_err(|_| MediaError::Encode("WAV 文件头大小异常".to_owned()))?;
    header_after_riff
        .checked_add(data_bytes)
        .ok_or_else(|| MediaError::Encode("RIFF 容器尺寸超出 4 GiB 上限".to_owned()))
}

/// 将 `f32` 钳制到 `-1.0..=1.0` 并按 32768 比例映射到有符号 16 位 PCM，对齐标准解码尺度。
fn f32_to_pcm_i16(sample: f32) -> i16 {
    let clamped = safe_clamp_f32(sample, -1.0, 1.0);
    let scaled = (clamped * 32_768.0).round();
    safe_clamp_f32(scaled, f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

/// 过滤非有限浮点数，防止 `NaN`/`Inf` 污染导出的 IEEE Float WAV 文件。
fn sanitize_float_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_i16_clamps_extremes_and_sanitizes_non_finite() {
        assert_eq!(f32_to_pcm_i16(0.0), 0);
        assert_eq!(f32_to_pcm_i16(0.5), 16_384);
        assert_eq!(f32_to_pcm_i16(-0.5), -16_384);
        assert_eq!(f32_to_pcm_i16(1.0), i16::MAX);
        assert_eq!(f32_to_pcm_i16(3.5), i16::MAX);
        assert_eq!(f32_to_pcm_i16(-1.0), i16::MIN);
        assert_eq!(f32_to_pcm_i16(-3.5), i16::MIN);
        assert_eq!(f32_to_pcm_i16(f32::NAN), 0);
        assert_eq!(f32_to_pcm_i16(f32::INFINITY), 0);
    }

    #[test]
    fn rejects_mismatched_channel_lengths() {
        let rate = SampleRate::DEFAULT;
        assert!(matches!(
            encode_wav_i16_bytes(rate, &[0.0, 0.1], &[0.0]),
            Err(MediaError::ChannelLengthMismatch { left: 2, right: 1 })
        ));
        assert!(matches!(
            encode_wav_f32_bytes(rate, &[0.0], &[0.0, 0.2]),
            Err(MediaError::ChannelLengthMismatch { left: 1, right: 2 })
        ));
    }

    #[test]
    fn encodes_valid_riff_headers_for_i16_and_f32() -> Result<(), MediaError> {
        let rate = SampleRate::new(48_000)?;
        let left = [0.0_f32, 0.25, -0.5, 1.0];
        let right = [0.0_f32, -0.25, 0.5, -1.0];

        let pcm = encode_wav_i16_bytes(rate, &left, &right)?;
        assert_eq!(&pcm[0..4], b"RIFF");
        assert_eq!(&pcm[8..12], b"WAVE");
        assert_eq!(pcm.len(), PCM_HEADER_BYTES + 4 * 4);

        let float_wav = encode_wav_f32_bytes(rate, &left, &right)?;
        assert_eq!(&float_wav[0..4], b"RIFF");
        assert_eq!(&float_wav[8..12], b"WAVE");
        assert_eq!(&float_wav[38..42], b"fact");
        assert_eq!(float_wav.len(), FLOAT_HEADER_BYTES + 4 * 8);
        Ok(())
    }
}
