use aurtrack_core::{BusId, Gain, Pan, TrackId};
use aurtrack_doc::TrackKind;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::MixerPatch;

/// `track.create` 参数：创建一条新的 MIDI 或音频轨道。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackCreateArgs {
    /// 可选显式轨道 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<TrackId>,
    pub name: String,
    pub kind: TrackKind,
    /// 输出目标总线；缺省为主总线 `"bus-master"`。
    #[serde(default)]
    pub output_bus: Option<BusId>,
    /// 可选语义色标签（如 `"accent"`、`"teal"`、`"amber"`）。
    #[serde(default)]
    pub color: Option<String>,
    /// 可选初始混音通道参数。
    #[serde(default)]
    pub mixer: Option<MixerPatch>,
}

/// `track.delete` 参数：删除指定轨道及其包含的片段与设备槽。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackDeleteArgs {
    pub track_id: TrackId,
}

/// `track.update` 参数：更新轨道名称、语义色标签、输出路由与混音通道参数（支持 `gesture_id` 合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackUpdateArgs {
    pub track_id: TrackId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub output_bus: Option<BusId>,
    #[serde(default)]
    pub gain: Option<Gain>,
    #[serde(default)]
    pub pan: Option<Pan>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub solo: Option<bool>,
    /// 设置或替换轨道语义色标签。
    #[serde(default)]
    pub color: Option<String>,
    /// 为 `true` 时清除已有轨道语义色标签。
    #[serde(default)]
    pub clear_color: Option<bool>,
}

/// `track.duplicate` 参数：克隆指定轨道（含路由、标签色、设备链与可选片段），紧接原轨道之后插入。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackDuplicateArgs {
    pub track_id: TrackId,
    /// 是否一并深拷贝源轨道上的全部片段；缺省为 `true`。
    #[serde(default)]
    pub include_clips: Option<bool>,
    /// 可选显式副本轨道 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub new_track_id: Option<TrackId>,
    /// 可选副本轨道显示名称；缺省为 `"{原名} 副本"`。
    #[serde(default)]
    pub name: Option<String>,
}

/// `track.reorder` 参数：调整指定轨道在工程轨道列表中的排列顺序。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackReorderArgs {
    pub track_id: TrackId,
    /// 目标轨道下标（从 `0` 起算，必须严格小于当前轨道总数）。
    pub to_index: usize,
}

/// `track.send_set` 参数：新增、更新或移除轨道指向指定总线的发送路由。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackSendSetArgs {
    pub track_id: TrackId,
    pub target_bus: BusId,
    /// 发送线性增益（新增时缺省为 `1.0`；`remove = true` 时忽略）。
    #[serde(default)]
    pub gain: Option<Gain>,
    /// 是否推子前发送（新增时缺省为 `false`）。
    #[serde(default)]
    pub pre_fader: Option<bool>,
    /// 为 `true` 时移除该轨道指向 `target_bus` 的发送路由。
    #[serde(default)]
    pub remove: bool,
}

/// `track.unfreeze` 参数：解除指定轨道的冻结状态，保留预渲染素材以便撤销恢复。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackUnfreezeArgs {
    pub track_id: TrackId,
}

/// `bus.create` 参数：创建一条新的辅助或子混音总线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusCreateArgs {
    /// 可选显式总线 ID；缺省时自动生成 ULID（不可使用保留的 `"bus-master"`）。
    #[serde(default)]
    pub id: Option<BusId>,
    pub name: String,
    /// 可选语义色标签（如 `"accent"`、`"teal"`、`"amber"`）。
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub mixer: Option<MixerPatch>,
}

/// `bus.delete` 参数：删除指定自定义总线。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusDeleteArgs {
    pub bus_id: BusId,
    /// 若仍有轨道或其他总线输出/发送指向该总线，为 `true` 时自动重定向到主总线并移除对应发送；默认 `false` 拒绝删除。
    #[serde(default)]
    pub reassign_to_master: bool,
}

/// `bus.update` 参数：更新总线名称、语义色标签、输出路由或混音通道参数（支持 `"bus-master"` 与 `gesture_id` 合并撤销）。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusUpdateArgs {
    pub bus_id: BusId,
    #[serde(default)]
    pub name: Option<String>,
    /// 目标输出总线（仅自定义总线可修改，主总线不可设置外部输出总线）。
    #[serde(default)]
    pub output_bus: Option<BusId>,
    #[serde(default)]
    pub gain: Option<Gain>,
    #[serde(default)]
    pub pan: Option<Pan>,
    #[serde(default)]
    pub muted: Option<bool>,
    #[serde(default)]
    pub solo: Option<bool>,
    /// 设置或替换自定义总线语义色标签（主总线不支持）。
    #[serde(default)]
    pub color: Option<String>,
    /// 为 `true` 时清除自定义总线已有语义色标签（主总线不支持）。
    #[serde(default)]
    pub clear_color: Option<bool>,
}

/// `bus.send_set` 参数：新增、更新或移除自定义混音总线指向另一总线的发送路由。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BusSendSetArgs {
    pub bus_id: BusId,
    pub target_bus_id: BusId,
    /// 发送线性增益（新增时缺省为 `1.0`；`remove = true` 时忽略）。
    #[serde(default)]
    pub gain: Option<Gain>,
    /// 是否推子前发送（新增时缺省为 `false`）。
    #[serde(default)]
    pub pre_fader: Option<bool>,
    /// 为 `true` 时移除该总线指向 `target_bus_id` 的发送路由。
    #[serde(default)]
    pub remove: bool,
}
