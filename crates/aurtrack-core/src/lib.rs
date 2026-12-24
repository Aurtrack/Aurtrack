//! 职责：
//! - 定义全工作区共享的基础时间类型（`Tick`、`Frame`、`SampleRate`、`Tempo`、`Latency`）
//! - 定义强类型实体 ID、音频物理单位、立体声音频块与客观音频分析结构
//! - 定义 `BlockProcessor` 契约，解耦引擎、内置 DSP 与第三方插件宿主
//!
//! 禁止：
//! - 依赖任何内部 crate、音频设备、插件格式或 UI
//! - 引入 `unsafe` 代码

#![forbid(unsafe_code)]

pub mod audio;
pub mod error;
pub mod event;
pub mod ids;
pub mod processor;
pub mod tempo_map;
pub mod time;
pub mod units;

pub use audio::{
    AudioAnalysis, BandEnergy, DEFAULT_BLOCK_SIZE, STEREO_CHANNELS, StereoBlock, StereoSlice,
    StereoSliceMut,
};
pub use error::CoreError;
pub use event::{EventBuffer, NoteEvent, ParamEvent};
pub use ids::{
    AssetId, AutomationLaneId, AutomationPointId, BusId, ClipId, GroupId, MarkerId,
    MidiExpressionId, NodeId, NoteId, ParamId, TempoEventId, TimeSigEventId, TrackId,
};
pub use processor::{BlockProcessor, ParameterDescriptor, ParameterUnit, ProcessContext};
pub use tempo_map::{BarBeatPosition, TempoCurve, TempoMap, TempoPoint, TimeSigPoint};
pub use time::{Frame, Latency, SampleRate, TICKS_PER_QUARTER, Tempo, Tick, TimeSignature};
pub use units::{Gain, MidiPitch, NormalizedValue, Pan, Velocity, safe_clamp_f32, safe_clamp_f64};
