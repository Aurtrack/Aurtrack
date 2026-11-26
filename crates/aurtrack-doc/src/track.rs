use std::collections::BTreeMap;

use aurtrack_core::{
    AssetId, BusId, ClipId, Gain, GroupId, MidiPitch, NodeId, NoteId, SampleRate, Tick, TrackId,
    Velocity,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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

/// MIDI 片段中的单个音符事件（`start` 相对于所属片段起点，单位为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    pub id: NoteId,
    pub pitch: MidiPitch,
    pub start: Tick,
    pub duration: Tick,
    #[serde(default)]
    pub velocity: Velocity,
}

impl Note {
    pub fn new(id: NoteId, pitch: MidiPitch, start: Tick, duration: Tick) -> Self {
        Self {
            id,
            pitch,
            start,
            duration,
            velocity: Velocity::default(),
        }
    }

    #[must_use]
    pub fn with_velocity(mut self, velocity: Velocity) -> Self {
        self.velocity = velocity;
        self
    }

    /// 返回音符相对片段起点的结束刻。
    pub const fn end(&self) -> Tick {
        self.start.saturating_add(self.duration)
    }
}

/// 片段载荷：按轨道类型显式区分 MIDI 音符序列与音频素材切片。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClipContent {
    Midi {
        #[serde(default)]
        notes: Vec<Note>,
    },
    Audio {
        asset_id: AssetId,
        #[serde(default)]
        source_offset_frames: u64,
        #[serde(default)]
        gain: Gain,
    },
}

impl ClipContent {
    pub fn midi(notes: Vec<Note>) -> Self {
        Self::Midi { notes }
    }

    pub fn audio(asset_id: AssetId) -> Self {
        Self::Audio {
            asset_id,
            source_offset_frames: 0,
            gain: Gain::UNITY,
        }
    }

    #[must_use]
    pub fn with_source_offset_frames(mut self, offset: u64) -> Self {
        if let Self::Audio {
            source_offset_frames,
            ..
        } = &mut self
        {
            *source_offset_frames = offset;
        }
        self
    }

    #[must_use]
    pub fn with_gain(mut self, clip_gain: Gain) -> Self {
        if let Self::Audio { gain, .. } = &mut self {
            *gain = clip_gain;
        }
        self
    }
}

/// 时间线上的单个 MIDI 或音频片段。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    pub start: Tick,
    pub duration: Tick,
    pub content: ClipContent,
}

impl Clip {
    pub fn new(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        content: ClipContent,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            start,
            duration,
            content,
        }
    }

    pub fn new_midi(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        notes: Vec<Note>,
    ) -> Self {
        Self::new(id, name, start, duration, ClipContent::midi(notes))
    }

    pub fn new_audio(
        id: ClipId,
        name: impl Into<String>,
        start: Tick,
        duration: Tick,
        asset_id: AssetId,
    ) -> Self {
        Self::new(id, name, start, duration, ClipContent::audio(asset_id))
    }

    /// 返回片段在时间线上的结束刻。
    pub const fn end(&self) -> Tick {
        self.start.saturating_add(self.duration)
    }
}

/// 独立音轨：承载片段序列、设备处理链、混音通道与显式总线路由。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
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
}

impl Track {
    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            mixer: MixerChannel::default(),
            output_bus: master_bus_id(),
            sends: Vec::new(),
            devices: Vec::new(),
            clips: Vec::new(),
        }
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
