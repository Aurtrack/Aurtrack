//! 职责：
//! - 定义 Aurtrack v1 统一的音频与声部节点图纯数据模型（`NodeGraph`、`NodeGroup`、`Node`、`Connection`）
//! - 维护单套节点类型目录（`registry`）与透明底层原语规范，支持 JSON Schema 内省导出
//! - 提供严格的图合法性校验（环检测、端口类型兼容、单输入互斥、参数范围、组递归环、`RepeatZone` 配对）
//! - 提供完全由公开原语拼装的内置乐器与效果器透明预设（`builtin_groups`）
//!
//! 禁止：
//! - 存储任何 UI 像素坐标、颜色、缩放或折叠状态等表现层字段
//! - 包含 DSP 运行时状态、音频线程缓冲、插件宿主或文件 IO
//! - 引入 `unsafe` 代码

#![forbid(unsafe_code)]

pub mod error;
pub mod graph;
pub mod presets;
pub mod registry;
pub mod types;
pub mod validate;

#[cfg(test)]
mod tests;

pub use error::GraphError;
pub use graph::{Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PortRef};
pub use presets::{
    PRESET_DRUM_KICK, PRESET_DRUM_KIT, PRESET_FX_BITCRUSHER, PRESET_FX_CHORUS,
    PRESET_FX_COMPRESSOR, PRESET_FX_DELAY, PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_GATE,
    PRESET_FX_LIMITER, PRESET_FX_LOWPASS, PRESET_FX_PHASER, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC,
    PRESET_SYNTH_BASIC, PRESET_SYNTH_FM, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, PRESET_SYNTH_PLUCK,
    builtin_groups,
};
pub use registry::node_types::{IO_MIDI_CC, IO_PITCH_BEND};
pub use registry::{
    REPEAT_ITERATION_PORT, all_node_type_infos, all_node_types, find_node_type, node_types,
};
pub use types::{
    MAX_REPEAT_ITERATIONS, NodeCategory, NodeTypeInfo, NodeTypeSpec, PortDirection, PortSpec,
    PortSpecRef, RepeatCarrySlot, RepeatZoneConfig, RepeatZoneSpec, SocketType,
};
pub use validate::{
    is_socket_compatible, resolve_node_ports, validate_graph, validate_group,
    validate_group_library,
};
