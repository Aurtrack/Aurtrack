//! 职责：
//! - 提供 WAV / FLAC / MP3 音频解码与 16-bit / 24-bit PCM 及 32-bit Float WAV 编码
//! - 提供标准 MIDI 文件（`.mid`，SMF Format 0 / 1）的导入与导出
//! - 提供基于 `blake3` 的素材内容哈希与完整性标识
//! - 提供高质量立体声重采样、4 点 Hermite 变速、WSOLA 保调时间伸缩、瞬态起始点检测与多级波形峰值缓存
//!
//! 禁止：
//! - 在实时音频回调线程中调用本 crate 的编解码、重采样或磁盘 I/O（`hermite4_sample` 零分配除外）
//! - 引入 `unsafe` 代码或依赖工程文档、插件宿主与 UI 层

#![forbid(unsafe_code)]

pub mod decode;
pub mod encode;
pub mod error;
pub mod hash;
pub mod midi_file;
pub mod peaks;
pub mod resample;
pub mod stretch;
pub mod transients;

pub use decode::{DecodedAudio, decode_bytes, decode_file};
pub use encode::{
    encode_wav_f32_bytes, encode_wav_i16_bytes, encode_wav_i24_bytes, write_wav_f32, write_wav_i16,
    write_wav_i24,
};
pub use error::MediaError;
pub use hash::{ContentHash, hash_bytes, hash_file};
pub use midi_file::{
    ImportedMidiFile, MidiFileExpression, MidiFileExpressionKind, MidiFileNote, MidiFileTrack,
    export_midi_bytes, import_midi_bytes,
};
pub use peaks::{DEFAULT_PEAK_BUCKETS, PeakLevel, PeakPair, PeakSlice, WaveformPeaks};
pub use resample::resample_stereo;
pub use stretch::{
    MAX_PITCH_SEMITONES, MAX_PLAYBACK_RATE, MIN_PITCH_SEMITONES, MIN_PLAYBACK_RATE,
    hermite4_sample, resample_hermite_stereo, time_stretch_wsola_stereo,
    transform_audio_preserve_pitch,
};
pub use transients::{TransientSlice, detect_transients};
