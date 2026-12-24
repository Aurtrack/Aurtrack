use aurtrack_core::{BusId, Gain, Pan};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::track::DeviceSlot;

/// 约定的主总线稳定标识常量；轨道默认输出到此总线。
pub const MASTER_BUS_ID: &str = "bus-master";

/// 返回约定的主总线标识（`"bus-master"`）。
pub fn master_bus_id() -> BusId {
    // 常量字符串已满足 `BusId` 字符集与长度约束，此处仅做无 panic 兜底。
    BusId::new(MASTER_BUS_ID).unwrap_or_else(|_| BusId::generate())
}

/// 为 `BusId` 提供主总线便捷构造方法的扩展特征。
///
/// 因 `BusId` 定义在 `aurtrack-core`，文档层通过扩展特征暴露 `BusId::master()` 约定入口。
pub trait BusIdExt {
    /// 返回约定的主总线标识（`"bus-master"`）。
    fn master() -> Self;
}

impl BusIdExt for BusId {
    fn master() -> Self {
        master_bus_id()
    }
}

/// 轨道、总线与主输出的统一立体声混音通道参数。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MixerChannel {
    #[serde(default)]
    pub gain: Gain,
    #[serde(default)]
    pub pan: Pan,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
}

impl MixerChannel {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_gain(mut self, gain: Gain) -> Self {
        self.gain = gain;
        self
    }

    #[must_use]
    pub fn with_pan(mut self, pan: Pan) -> Self {
        self.pan = pan;
        self
    }

    #[must_use]
    pub fn with_muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    #[must_use]
    pub fn with_solo(mut self, solo: bool) -> Self {
        self.solo = solo;
        self
    }
}

impl Default for MixerChannel {
    fn default() -> Self {
        Self {
            gain: Gain::UNITY,
            pan: Pan::CENTER,
            muted: false,
            solo: false,
        }
    }
}

/// 轨道或总线指向某条混音总线的显式发送路由。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BusSend {
    pub target: BusId,
    #[serde(default)]
    pub gain: Gain,
    #[serde(default)]
    pub pre_fader: bool,
}

impl BusSend {
    pub fn new(target: BusId, gain: Gain) -> Self {
        Self {
            target,
            gain,
            pre_fader: false,
        }
    }

    #[must_use]
    pub fn with_gain(mut self, gain: Gain) -> Self {
        self.gain = gain;
        self
    }

    #[must_use]
    pub fn with_pre_fader(mut self, pre_fader: bool) -> Self {
        self.pre_fader = pre_fader;
        self
    }
}

/// 辅助/子混音总线：汇总多条轨道或上游子混音总线的输出/发送信号，串联总线级设备链并支持向下游总线路由与发送。
#[non_exhaustive]
#[allow(clippy::struct_field_names)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bus {
    pub id: BusId,
    pub name: String,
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
}

impl Bus {
    pub fn new(id: BusId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            color: None,
            mixer: MixerChannel::default(),
            output_bus: master_bus_id(),
            sends: Vec::new(),
            devices: Vec::new(),
        }
    }

    /// 返回约定的主总线标识（`"bus-master"`）。
    pub fn master_id() -> BusId {
        master_bus_id()
    }

    /// 设置总线的可选语义色标签。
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
    pub fn with_devices(mut self, devices: Vec<DeviceSlot>) -> Self {
        self.devices = devices;
        self
    }
}
