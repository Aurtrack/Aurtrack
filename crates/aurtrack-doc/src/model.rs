use std::collections::BTreeMap;

use aurtrack_core::{
    AssetId, AutomationLaneId, BusId, GroupId, MarkerId, SampleRate, Tempo, Tick, TimeSignature,
    TrackId,
};
use aurtrack_graph::{NodeGroup, builtin_groups};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::automation::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, automation_target_bounds,
};
pub use crate::marker::Marker;
pub use crate::mixer::{Bus, BusIdExt, BusSend, MASTER_BUS_ID, MixerChannel, master_bus_id};
pub use crate::track::{
    Clip, ClipContent, DEFAULT_POLYPHONY, DeviceSlot, FadeCurve, MediaAsset, Note, Track,
    TrackFreezeState, TrackKind,
};

/// Aurtrack v1 工程文档格式版本号。
pub const PROJECT_FORMAT_VERSION: u32 = 1;

/// 新建工程的默认小节数。
pub const DEFAULT_PROJECT_BARS: u32 = 4;

/// 完整音乐工程的纯数据根文档模型（不包含任何 UI 坐标、颜色或运行态）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub format_version: u32,
    pub name: String,
    #[serde(default)]
    pub sample_rate: SampleRate,
    #[serde(default)]
    pub tempo: Tempo,
    #[serde(default)]
    pub time_signature: TimeSignature,
    pub length_bars: u32,
    #[serde(default)]
    pub loop_enabled: bool,
    #[serde(default)]
    pub loop_start: Tick,
    pub loop_end: Tick,
    #[serde(default)]
    pub master: MixerChannel,
    #[serde(default)]
    pub master_devices: Vec<DeviceSlot>,
    #[serde(default)]
    pub buses: Vec<Bus>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub groups: BTreeMap<GroupId, NodeGroup>,
    #[serde(default)]
    pub assets: BTreeMap<AssetId, MediaAsset>,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
    #[serde(default)]
    pub markers: Vec<Marker>,
}

impl Project {
    /// 创建默认工程：装入全部内置透明节点组预设，默认 4 小节且循环区间覆盖 0..4 小节（未启用）。
    pub fn new(name: impl Into<String>) -> Self {
        let time_signature = TimeSignature::default();
        let default_length = Tick(
            time_signature
                .ticks_per_bar()
                .as_i64()
                .saturating_mul(i64::from(DEFAULT_PROJECT_BARS)),
        );
        Self {
            format_version: PROJECT_FORMAT_VERSION,
            name: name.into(),
            sample_rate: SampleRate::DEFAULT,
            tempo: Tempo::DEFAULT,
            time_signature,
            length_bars: DEFAULT_PROJECT_BARS,
            loop_enabled: false,
            loop_start: Tick::ZERO,
            loop_end: default_length,
            master: MixerChannel::default(),
            master_devices: Vec::new(),
            buses: Vec::new(),
            tracks: Vec::new(),
            groups: builtin_groups(),
            assets: BTreeMap::new(),
            automation: Vec::new(),
            markers: Vec::new(),
        }
    }

    /// 计算工程总音乐刻数（按当前拍号与 `length_bars` 换算）。
    pub const fn total_ticks(&self) -> Tick {
        Tick(
            self.time_signature
                .ticks_per_bar()
                .as_i64()
                .saturating_mul(self.length_bars as i64),
        )
    }

    #[must_use]
    pub fn with_sample_rate(mut self, sample_rate: SampleRate) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    #[must_use]
    pub fn with_tempo(mut self, tempo: Tempo) -> Self {
        self.tempo = tempo;
        self
    }

    #[must_use]
    pub fn with_time_signature(mut self, time_signature: TimeSignature) -> Self {
        self.time_signature = time_signature;
        self
    }

    #[must_use]
    pub fn with_length_bars(mut self, length_bars: u32) -> Self {
        self.length_bars = length_bars;
        self
    }

    #[must_use]
    pub fn with_loop_range(mut self, enabled: bool, start: Tick, end: Tick) -> Self {
        self.loop_enabled = enabled;
        self.loop_start = start;
        self.loop_end = end;
        self
    }

    #[must_use]
    pub fn with_master(mut self, master: MixerChannel) -> Self {
        self.master = master;
        self
    }

    #[must_use]
    pub fn with_master_device(mut self, device: DeviceSlot) -> Self {
        self.master_devices.push(device);
        self
    }

    #[must_use]
    pub fn with_bus(mut self, bus: Bus) -> Self {
        self.buses.push(bus);
        self
    }

    #[must_use]
    pub fn with_track(mut self, track: Track) -> Self {
        self.tracks.push(track);
        self
    }

    #[must_use]
    pub fn with_group(mut self, group: NodeGroup) -> Self {
        self.groups.insert(group.id.clone(), group);
        self
    }

    #[must_use]
    pub fn with_asset(mut self, asset: MediaAsset) -> Self {
        self.assets.insert(asset.id.clone(), asset);
        self
    }

    #[must_use]
    pub fn with_automation_lane(mut self, lane: AutomationLane) -> Self {
        self.automation.push(lane);
        self
    }

    #[must_use]
    pub fn with_marker(mut self, marker: Marker) -> Self {
        self.markers.push(marker);
        self.sort_markers();
        self
    }

    /// 将工程段落标记按时间 `tick` 升序排列（同刻保持 `id` 稳定序）。
    pub fn sort_markers(&mut self) {
        self.markers
            .sort_by(|a, b| a.tick.cmp(&b.tick).then_with(|| a.id.cmp(&b.id)));
    }

    pub fn find_track(&self, id: &TrackId) -> Option<&Track> {
        self.tracks.iter().find(|track| track.id == *id)
    }

    pub fn find_track_mut(&mut self, id: &TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|track| track.id == *id)
    }

    pub fn find_bus(&self, id: &BusId) -> Option<&Bus> {
        self.buses.iter().find(|bus| bus.id == *id)
    }

    pub fn find_bus_mut(&mut self, id: &BusId) -> Option<&mut Bus> {
        self.buses.iter_mut().find(|bus| bus.id == *id)
    }

    pub fn find_automation_lane(&self, id: &AutomationLaneId) -> Option<&AutomationLane> {
        self.automation.iter().find(|lane| lane.id == *id)
    }

    pub fn find_automation_lane_mut(
        &mut self,
        id: &AutomationLaneId,
    ) -> Option<&mut AutomationLane> {
        self.automation.iter_mut().find(|lane| lane.id == *id)
    }

    pub fn find_marker(&self, id: &MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|marker| marker.id == *id)
    }

    pub fn find_marker_mut(&mut self, id: &MarkerId) -> Option<&mut Marker> {
        self.markers.iter_mut().find(|marker| marker.id == *id)
    }

    /// 按 `blake3` 内容哈希查找已登记的媒体素材。
    pub fn find_asset_by_blake3(&self, hash: &str) -> Option<&MediaAsset> {
        self.assets.values().find(|asset| asset.blake3 == hash)
    }
}
