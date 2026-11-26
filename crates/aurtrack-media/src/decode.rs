use std::ffi::OsStr;
use std::fs::File;
use std::io::{Cursor, ErrorKind};
use std::path::Path;

use aurtrack_core::SampleRate;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::default::{get_codecs, get_probe};

use crate::{ContentHash, MediaError, hash_bytes, hash_file};

/// 预分配容量上限（帧），防止畸形文件头声明超大帧数导致内存耗尽。
const MAX_PREALLOC_FRAMES: usize = 8_000_000;

/// 解码后的立体声 `f32` 音频缓冲。
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    pub sample_rate: SampleRate,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub hash: ContentHash,
}

impl DecodedAudio {
    /// 构造解码音频对象并校验左右声道长度一致。
    pub fn new(
        sample_rate: SampleRate,
        left: Vec<f32>,
        right: Vec<f32>,
        hash: ContentHash,
    ) -> Result<Self, MediaError> {
        if left.len() != right.len() {
            return Err(MediaError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }
        Ok(Self {
            sample_rate,
            left,
            right,
            hash,
        })
    }

    /// 音频总帧数（左右声道对称，每帧含左右各 1 个采样）。
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    /// 音频时长（秒），仅用于 UI 展示与外部 I/O 边界。
    pub fn duration_seconds(&self) -> f64 {
        self.frames() as f64 / self.sample_rate.as_f64()
    }

    /// 是否不包含任何采样帧。
    pub fn is_empty(&self) -> bool {
        self.frames() == 0
    }
}

/// 从磁盘文件解码 WAV / FLAC / MP3 音频并归一化为立体声 `f32`。
pub fn decode_file(path: impl AsRef<Path>) -> Result<DecodedAudio, MediaError> {
    let path = path.as_ref();
    let hash = hash_file(path)?;
    let file = File::open(path)?;
    let extension_hint = path.extension().and_then(OsStr::to_str);
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    decode_media_source(stream, extension_hint, hash)
}

/// 从内存字节解码 WAV / FLAC / MP3 音频并归一化为立体声 `f32`。
pub fn decode_bytes(
    bytes: &[u8],
    extension_hint: Option<&str>,
) -> Result<DecodedAudio, MediaError> {
    if bytes.is_empty() {
        return Err(MediaError::EmptyAudio);
    }
    let hash = hash_bytes(bytes);
    let cursor = Cursor::new(bytes.to_vec());
    let stream = MediaSourceStream::new(Box::new(cursor), MediaSourceStreamOptions::default());
    decode_media_source(stream, extension_hint, hash)
}

fn decode_media_source(
    stream: MediaSourceStream,
    extension_hint: Option<&str>,
    hash: ContentHash,
) -> Result<DecodedAudio, MediaError> {
    let mut hint = Hint::new();
    if let Some(ext) = extension_hint
        .map(|raw| raw.trim().trim_start_matches('.'))
        .filter(|ext| !ext.is_empty())
    {
        hint.with_extension(ext);
    }

    let probed = get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| map_symphonia_error(&err))?;

    let mut format = probed.format;
    let (track_id, codec_params) = select_audio_track(format.as_ref())?;
    let initial_rate = match codec_params.sample_rate {
        Some(rate) => Some(SampleRate::new(rate)?),
        None => None,
    };
    let reserve = codec_params
        .n_frames
        .map_or(0, |frames| (frames as usize).min(MAX_PREALLOC_FRAMES));
    let mut decoder = get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| map_symphonia_error(&err))?;

    let (sample_rate, left, right) = decode_track_packets(
        format.as_mut(),
        decoder.as_mut(),
        track_id,
        initial_rate,
        reserve,
    )?;

    if left.is_empty() {
        return Err(MediaError::EmptyAudio);
    }
    DecodedAudio::new(sample_rate, left, right, hash)
}

fn decode_track_packets(
    format: &mut dyn FormatReader,
    decoder: &mut dyn symphonia::core::codecs::Decoder,
    track_id: u32,
    mut resolved_rate: Option<SampleRate>,
    reserve: usize,
) -> Result<(SampleRate, Vec<f32>, Vec<f32>), MediaError> {
    let mut left = Vec::with_capacity(reserve);
    let mut right = Vec::with_capacity(reserve);
    let mut sample_buf: Option<(usize, u32, usize, SampleBuffer<f32>)> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => break,
            Err(SymphoniaError::ResetRequired) => {
                return Err(MediaError::Decode(
                    "检测到流内参数重置，暂不支持变参音频流".to_owned(),
                ));
            },
            Err(err) => return Err(map_symphonia_error(&err)),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = decoder
            .decode(&packet)
            .map_err(|err| map_symphonia_error(&err))?;
        let needed_frames = decoded.frames();
        if needed_frames == 0 {
            continue;
        }

        let spec = *decoded.spec();
        let packet_rate = SampleRate::new(spec.rate)?;
        resolved_rate = verify_consistent_rate(resolved_rate, packet_rate)?;

        let channels = spec.channels.count();
        if channels == 0 {
            return Err(MediaError::Decode("解码得到 0 声道音频帧".to_owned()));
        }

        let needs_realloc = sample_buf.as_ref().is_none_or(|(cap, rate, ch, _)| {
            *cap < needed_frames || *rate != spec.rate || *ch != channels
        });
        if needs_realloc {
            let cap_frames = decoded.capacity().max(needed_frames);
            sample_buf = Some((
                cap_frames,
                spec.rate,
                channels,
                SampleBuffer::<f32>::new(cap_frames as u64, spec),
            ));
        }

        if let Some((_, _, _, buf)) = &mut sample_buf {
            buf.copy_interleaved_ref(decoded);
            append_interleaved_stereo(buf.samples(), channels, &mut left, &mut right)?;
        }
    }

    let sample_rate =
        resolved_rate.ok_or_else(|| MediaError::Decode("音频文件缺少有效采样率信息".to_owned()))?;
    Ok((sample_rate, left, right))
}

fn select_audio_track(
    format: &dyn FormatReader,
) -> Result<(u32, symphonia::core::codecs::CodecParameters), MediaError> {
    let track = format
        .default_track()
        .filter(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        })
        .ok_or_else(|| MediaError::UnsupportedFormat("未找到可解码的音频轨道".to_owned()))?;

    Ok((track.id, track.codec_params.clone()))
}

fn verify_consistent_rate(
    existing: Option<SampleRate>,
    incoming: SampleRate,
) -> Result<Option<SampleRate>, MediaError> {
    if let Some(prev) = existing
        && prev != incoming
    {
        return Err(MediaError::Decode(format!(
            "音频流采样率在解码中途发生变化：{} Hz -> {} Hz",
            prev.as_u32(),
            incoming.as_u32()
        )));
    }
    Ok(Some(incoming))
}

fn append_interleaved_stereo(
    samples: &[f32],
    channels: usize,
    left: &mut Vec<f32>,
    right: &mut Vec<f32>,
) -> Result<(), MediaError> {
    if channels == 1 {
        left.reserve(samples.len());
        right.reserve(samples.len());
        for &sample in samples {
            let clean = sanitize_decoded_sample(sample);
            left.push(clean);
            right.push(clean);
        }
        return Ok(());
    }

    if !samples.len().is_multiple_of(channels) {
        return Err(MediaError::Decode(
            "交错采样缓冲区长度与声道数不对齐".to_owned(),
        ));
    }

    let frame_count = samples.len() / channels;
    left.reserve(frame_count);
    right.reserve(frame_count);
    for frame in samples.chunks_exact(channels) {
        left.push(sanitize_decoded_sample(frame[0]));
        right.push(sanitize_decoded_sample(frame[1]));
    }
    Ok(())
}

fn sanitize_decoded_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

fn map_symphonia_error(err: &SymphoniaError) -> MediaError {
    match err {
        SymphoniaError::Unsupported(reason) => MediaError::UnsupportedFormat((*reason).to_owned()),
        _ => MediaError::Decode(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::encode::{encode_wav_f32_bytes, encode_wav_i16_bytes, write_wav_f32, write_wav_i16};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_wav(tag: &str) -> std::path::PathBuf {
        let seq = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "aurtrack-media-decode-{}-{seq}-{tag}.wav",
            std::process::id()
        ))
    }

    fn synth_stereo_sines(rate: SampleRate, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let sr = rate.as_f32();
        let left = (0..frames)
            .map(|idx| 0.75 * (TAU * 440.0 * idx as f32 / sr).sin())
            .collect();
        let right = (0..frames)
            .map(|idx| 0.5 * (TAU * 880.0 * idx as f32 / sr).sin())
            .collect();
        (left, right)
    }

    fn build_custom_pcm_i16_wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data_bytes = (samples.len() * 2) as u32;
        let block_align = channels * 2;
        let byte_rate = rate * u32::from(block_align);
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &sample in samples {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    #[test]
    fn round_trip_stereo_440hz_880hz_wav_i16_and_f32() -> Result<(), MediaError> {
        let rate = SampleRate::new(48_000)?;
        let frames = 4_800;
        let (left, right) = synth_stereo_sines(rate, frames);

        let wav_i16 = encode_wav_i16_bytes(rate, &left, &right)?;
        let dec_i16 = decode_bytes(&wav_i16, Some("wav"))?;
        assert_eq!(dec_i16.sample_rate, rate);
        assert_eq!(dec_i16.frames(), frames);
        assert!(!dec_i16.is_empty());
        assert!((dec_i16.duration_seconds() - 0.1).abs() < 1e-6);
        assert_eq!(dec_i16.hash, hash_bytes(&wav_i16));

        let max_err_l = left
            .iter()
            .zip(&dec_i16.left)
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        let max_err_r = right
            .iter()
            .zip(&dec_i16.right)
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        assert!(max_err_l < 1e-4, "i16 左声道量化误差偏大: {max_err_l}");
        assert!(max_err_r < 1e-4, "i16 右声道量化误差偏大: {max_err_r}");

        // 确认左右声道完全独立，未串音或合并。
        let channel_diff = dec_i16
            .left
            .iter()
            .zip(&dec_i16.right)
            .fold(0.0_f32, |acc, (&l, &r)| acc.max((l - r).abs()));
        assert!(channel_diff > 0.5);

        let wav_f32 = encode_wav_f32_bytes(rate, &left, &right)?;
        let dec_f32 = decode_bytes(&wav_f32, Some("wav"))?;
        assert_eq!(dec_f32.sample_rate, rate);
        assert_eq!(dec_f32.frames(), frames);
        assert_eq!(dec_f32.hash, hash_bytes(&wav_f32));

        let f32_err_l = left
            .iter()
            .zip(&dec_f32.left)
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        let f32_err_r = right
            .iter()
            .zip(&dec_f32.right)
            .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
        assert!(f32_err_l < 1e-6, "f32 左声道误差偏大: {f32_err_l}");
        assert!(f32_err_r < 1e-6, "f32 右声道误差偏大: {f32_err_r}");
        Ok(())
    }

    #[test]
    fn mono_duplicates_to_stereo_and_multichannel_takes_first_two() -> Result<(), MediaError> {
        let mono_wav = build_custom_pcm_i16_wav(44_100, 1, &[8_192, -16_384, 4_096, 0]);
        let mono = decode_bytes(&mono_wav, Some("wav"))?;
        assert_eq!(mono.sample_rate, SampleRate::new(44_100)?);
        assert_eq!(mono.frames(), 4);
        assert_eq!(mono.left, mono.right);
        assert!((mono.left[0] - 0.25).abs() < 1e-4);
        assert!((mono.left[1] + 0.5).abs() < 1e-4);

        // 3 声道交错：[L, R, C, L, R, C]，应仅取前两声道并丢弃第 3 声道。
        let tri_wav =
            build_custom_pcm_i16_wav(48_000, 3, &[16_384, -8_192, 32_767, 0, 8_192, -32_768]);
        let tri = decode_bytes(&tri_wav, Some("wav"))?;
        assert_eq!(tri.frames(), 2);
        assert!((tri.left[0] - 0.5).abs() < 1e-4);
        assert!((tri.right[0] + 0.25).abs() < 1e-4);
        assert!(tri.left[1].abs() < 1e-4);
        assert!((tri.right[1] - 0.25).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn file_round_trip_and_invalid_input_rejection() -> Result<(), MediaError> {
        let rate = SampleRate::new(44_100)?;
        let (left, right) = synth_stereo_sines(rate, 512);

        let path_i16 = unique_temp_wav("i16");
        let path_f32 = unique_temp_wav("f32");
        write_wav_i16(&path_i16, rate, &left, &right)?;
        write_wav_f32(&path_f32, rate, &left, &right)?;

        let decoded_i16 = decode_file(&path_i16);
        let decoded_f32 = decode_file(&path_f32);
        let _ = fs::remove_file(&path_i16);
        let _ = fs::remove_file(&path_f32);

        let decoded_i16 = decoded_i16?;
        let decoded_f32 = decoded_f32?;
        assert_eq!(decoded_i16.frames(), 512);
        assert_eq!(decoded_f32.frames(), 512);

        assert!(decode_bytes(&[], Some("wav")).is_err());
        assert!(decode_bytes(b"not a valid audio file", Some("wav")).is_err());
        Ok(())
    }
}
