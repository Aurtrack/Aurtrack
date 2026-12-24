use std::collections::BTreeMap;

use aurtrack_core::{AssetId, BusId, GroupId, NodeId, SampleRate, TrackId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::clip::{
    Clip, ClipContent, FadeCurve, MidiExpressionKind, MidiExpressionPoint, Note,
};
use crate::mixer::{BusSend, MixerChannel, master_bus_id};

/// 节点组乐器设备槽的默认复音上限。
pub const DEFAULT_POLYPHONY: u16 = 16;

const fn default_polyphony() -> u16 {
    DEFAULT_POLYPHONY
}

/// 内部标签枚举反序列化会先缓存在 `Value` 中，JSON 对象键均为字符串，
/// 因此对 `BTreeMap<u32, f64>` 做显式字符串键转换以保证往返一致。
mod serde_u32_map {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

    pub(super) fn serialize<S>(map: &BTreeMap<u32, f64>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let string_map: BTreeMap<String, f64> = map
            .iter()
            .map(|(key, value)| (key.to_string(), *value))
            .collect();
        string_map.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D>(deserializer: D) -> Result<BTreeMap<u32, f64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let string_map = BTreeMap::<String, f64>::deserialize(deserializer)?;
        let mut parsed = BTreeMap::new();
        for (key, value) in string_map {
            let id = key.parse::<u32>().map_err(|_| {
                de::Error::custom(format!("CLAP 参数 ID 必须是非负整数字符串：{key}"))
            })?;
            parsed.insert(id, value);
        }
        Ok(parsed)
    }
}

/// 轨道类型：显式区分 MIDI 音符轨道与音频素材轨道。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Midi,
    Audio,
}

/// 设备槽的侧链调制输入源（引用其他轨道或自定义混音总线，不支持主总线）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SidechainSource {
    /// 以指定轨道的输出或推子前抽头作为侧链输入。
    Track {
        track_id: TrackId,
        #[serde(default)]
        pre_fader: bool,
    },
    /// 以指定自定义混音总线的输出作为侧链输入。
    Bus { bus_id: BusId },
}

impl SidechainSource {
    /// 构造指向指定轨道的侧链输入源。
    pub fn track(track_id: TrackId, pre_fader: bool) -> Self {
        Self::Track {
            track_id,
            pre_fader,
        }
    }

    /// 构造指向指定自定义混音总线的侧链输入源。
    pub fn bus(bus_id: BusId) -> Self {
        Self::Bus { bus_id }
    }
}

/// 轨道或总线设备链上的单个处理槽位（统一透明节点组与第三方 CLAP 插件）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceSlot {
    /// 引用工程节点组库中的透明 `NodeGroup`（内置乐器/效果器或用户自定义子图）。
    NodeGroup {
        id: NodeId,
        group_id: GroupId,
        #[serde(default)]
        params: BTreeMap<String, f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset_ref: Option<AssetId>,
        #[serde(default = "default_polyphony")]
        polyphony: u16,
        #[serde(default)]
        bypassed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_source: Option<SidechainSource>,
    },
    /// 第三方 CLAP 乐器或效果器插件槽位，保存参数覆盖与可选的不透明二进制状态。
    ClapPlugin {
        id: NodeId,
        plugin_id: String,
        plugin_path: String,
        name: String,
        #[serde(default, with = "serde_u32_map")]
        #[schemars(with = "BTreeMap<String, f64>")]
        params: BTreeMap<u32, f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state_base64: Option<String>,
        #[serde(default)]
        bypassed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_source: Option<SidechainSource>,
    },
}

impl DeviceSlot {
    /// 构造一个透明节点组设备槽。
    pub fn node_group(id: NodeId, group_id: GroupId) -> Self {
        Self::NodeGroup {
            id,
            group_id,
            params: BTreeMap::new(),
            asset_ref: None,
            polyphony: DEFAULT_POLYPHONY,
            bypassed: false,
            sidechain_source: None,
        }
    }

    /// 构造一个 CLAP 插件设备槽。
    pub fn clap_plugin(
        id: NodeId,
        plugin_id: impl Into<String>,
        plugin_path: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self::ClapPlugin {
            id,
            plugin_id: plugin_id.into(),
            plugin_path: plugin_path.into(),
            name: name.into(),
            params: BTreeMap::new(),
            state_base64: None,
            bypassed: false,
            sidechain_source: None,
        }
    }

    /// 返回设备槽的全局稳定节点标识（供音频线程热更新保活运行态）。
    pub fn id(&self) -> &NodeId {
        match self {
            Self::NodeGroup { id, .. } | Self::ClapPlugin { id, .. } => id,
        }
    }

    /// 返回设备槽是否处于旁通状态。
    pub const fn bypassed(&self) -> bool {
        match self {
            Self::NodeGroup { bypassed, .. } | Self::ClapPlugin { bypassed, .. } => *bypassed,
        }
    }

    /// 返回设备槽绑定的侧链输入源（未配置时返回 `None`）。
    pub fn sidechain_source(&self) -> Option<&SidechainSource> {
        match self {
            Self::NodeGroup {
                sidechain_source, ..
            }
            | Self::ClapPlugin {
                sidechain_source, ..
            } => sidechain_source.as_ref(),
        }
    }

    /// 设置或清除设备槽的侧链输入源。
    #[must_use]
    pub fn with_sidechain_source(mut self, source: Option<SidechainSource>) -> Self {
        match &mut self {
            Self::NodeGroup {
                sidechain_source, ..
            }
            | Self::ClapPlugin {
                sidechain_source, ..
            } => {
                *sidechain_source = source;
            },
        }
        self
    }

    #[must_use]
    pub fn with_bypassed(mut self, value: bool) -> Self {
        match &mut self {
            Self::NodeGroup { bypassed, .. } | Self::ClapPlugin { bypassed, .. } => {
                *bypassed = value;
            },
        }
        self
    }

    #[must_use]
    pub fn with_polyphony(mut self, voices: u16) -> Self {
        if let Self::NodeGroup { polyphony, .. } = &mut self {
            *polyphony = voices;
        }
        self
    }

    #[must_use]
    pub fn with_asset_ref(mut self, asset_id: AssetId) -> Self {
        if let Self::NodeGroup { asset_ref, .. } = &mut self {
            *asset_ref = Some(asset_id);
        }
        self
    }

    #[must_use]
    pub fn with_node_param(mut self, key: impl Into<String>, value: f64) -> Self {
        if let Self::NodeGroup { params, .. } = &mut self {
            params.insert(key.into(), value);
        }
        self
    }

    #[must_use]
    pub fn with_clap_param(mut self, param_id: u32, value: f64) -> Self {
        if let Self::ClapPlugin { params, .. } = &mut self {
            params.insert(param_id, value);
        }
        self
    }

    #[must_use]
    pub fn with_state_base64(mut self, state: impl Into<String>) -> Self {
        if let Self::ClapPlugin { state_base64, .. } = &mut self {
            *state_base64 = Some(state.into());
        }
        self
    }
}

/// 轨道冻结（离线预渲染）快照状态。
///
/// 冻结时保持轨道的 `kind`、`clips`、`devices` 与工程 `automation` 完整不变，
/// 仅记录已登记到 `project.assets` 的预渲染音频素材与采样元数据。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrackFreezeState {
    pub asset_id: AssetId,
    pub frames: u64,
    pub sample_rate: SampleRate,
    #[serde(default)]
    pub tail_frames: u64,
}

impl TrackFreezeState {
    /// 构造轨道冻结快照状态。
    pub fn new(asset_id: AssetId, frames: u64, sample_rate: SampleRate, tail_frames: u64) -> Self {
        Self {
            asset_id,
            frames,
            sample_rate,
            tail_frames,
        }
    }
}

/// 独立音轨：承载片段序列、设备处理链、混音通道与显式总线路由。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    /// 可选语义色标签（如 `"accent"` / `"teal"` / `"amber"` / `"rose"` / `"violet"`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub mixer: MixerChannel,
    #[serde(default = "master_bus_id")]
    pub output_bus: BusId,
    #[serde(default)]
    pub sends: Vec<BusSend>,
    #[serde(default)]
    pub devices: Vec<DeviceSlot>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze: Option<TrackFreezeState>,
}

impl Track {
    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            color: None,
            mixer: MixerChannel::default(),
            output_bus: master_bus_id(),
            sends: Vec::new(),
            devices: Vec::new(),
            clips: Vec::new(),
            freeze: None,
        }
    }

    /// 设置轨道的可选语义色标签。
    #[must_use]
    pub fn with_color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }

    #[must_use]
    pub fn with_mixer(mut self, mixer: MixerChannel) -> Self {
        self.mixer = mixer;
        self
    }

    #[must_use]
    pub fn with_output_bus(mut self, bus_id: BusId) -> Self {
        self.output_bus = bus_id;
        self
    }

    #[must_use]
    pub fn with_send(mut self, send: BusSend) -> Self {
        self.sends.push(send);
        self
    }

    #[must_use]
    pub fn with_device(mut self, device: DeviceSlot) -> Self {
        self.devices.push(device);
        self
    }

    #[must_use]
    pub fn with_clip(mut self, clip: Clip) -> Self {
        self.clips.push(clip);
        self
    }

    /// 返回轨道当前是否处于冻结状态。
    pub const fn is_frozen(&self) -> bool {
        self.freeze.is_some()
    }

    /// 设置轨道冻结快照状态（不修改 `kind`、`clips` 与 `devices`）。
    #[must_use]
    pub fn with_freeze(mut self, freeze: TrackFreezeState) -> Self {
        self.freeze = Some(freeze);
        self
    }
}

/// 工程内登记的音频媒体素材元数据（内容按 `blake3` 哈希去重存储在 `media/`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MediaAsset {
    pub id: AssetId,
    pub name: String,
    pub relative_path: String,
    pub blake3: String,
    pub sample_rate: SampleRate,
    pub frames: u64,
    pub channels: u16,
}

impl MediaAsset {
    pub fn new(
        id: AssetId,
        name: impl Into<String>,
        relative_path: impl Into<String>,
        blake3: impl Into<String>,
        sample_rate: SampleRate,
        frames: u64,
        channels: u16,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            relative_path: relative_path.into(),
            blake3: blake3.into(),
            sample_rate,
            frames,
            channels,
        }
    }
}
