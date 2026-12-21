use std::fmt;

use aurtrack_core::ParameterUnit;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 重复区允许的最大静态展开迭代次数，确保编译期可控与实时预算可预测。
pub const MAX_REPEAT_ITERATIONS: u32 = 64;

/// 统一节点图中的信号与数据端口类型。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SocketType {
    /// 立体声音频流（左右双声道 f32 块）。
    AudioStereo,
    /// 单声道音频流（单通道 f32 块）。
    AudioMono,
    /// 标量控制信号或数学运算结果流。
    Control,
    /// 离散整数值（如迭代索引、音符编号、随机种子）。
    Int,
    /// 音符上下文句柄（由 `note.input` / `group.input` 引入，由 `note.separate` 拆解）。
    Note,
}

impl fmt::Display for SocketType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match *self {
            Self::AudioStereo => "立体声音频(audio_stereo)",
            Self::AudioMono => "单声道音频(audio_mono)",
            Self::Control => "控制信号(control)",
            Self::Int => "整数(int)",
            Self::Note => "音符(note)",
        };
        formatter.write_str(label)
    }
}

/// 端口数据流方向。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    Input,
    Output,
}

/// 节点功能分类，供目录浏览、编辑器分组与 AI 内省使用。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeCategory {
    Input,
    Output,
    Oscillator,
    Math,
    Envelope,
    Filter,
    Dynamics,
    Delay,
    Sampler,
    Routing,
    Group,
    Zone,
}

/// 静态只读端口元数据（用于编译期常量节点目录，避免运行期初始化开销）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortSpecRef {
    pub id: &'static str,
    pub name: &'static str,
    pub socket_type: SocketType,
    pub default_value: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: ParameterUnit,
    pub multi_input: bool,
}

impl PortSpecRef {
    /// 声明无范围约束的基础端口（如音频流、音符或普通输出）。
    pub const fn basic(id: &'static str, name: &'static str, socket_type: SocketType) -> Self {
        Self {
            id,
            name,
            socket_type,
            default_value: None,
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
            multi_input: false,
        }
    }

    /// 声明带默认值的控制信号端口（不限制上下界，用于通用数学原语）。
    pub const fn control(id: &'static str, name: &'static str, default_value: f64) -> Self {
        Self {
            id,
            name,
            socket_type: SocketType::Control,
            default_value: Some(default_value),
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
            multi_input: false,
        }
    }

    /// 声明带显式默认值、上下界与物理单位的参数化端口。
    pub const fn ranged(
        id: &'static str,
        name: &'static str,
        socket_type: SocketType,
        default_value: f64,
        min: f64,
        max: f64,
        unit: ParameterUnit,
    ) -> Self {
        Self {
            id,
            name,
            socket_type,
            default_value: Some(default_value),
            min: Some(min),
            max: Some(max),
            unit,
            multi_input: false,
        }
    }

    /// 声明仅标注物理单位（无默认静态值）的输出端口。
    pub const fn with_unit(
        id: &'static str,
        name: &'static str,
        socket_type: SocketType,
        unit: ParameterUnit,
    ) -> Self {
        Self {
            id,
            name,
            socket_type,
            default_value: None,
            min: None,
            max: None,
            unit,
            multi_input: false,
        }
    }

    /// 声明允许同时接入多条活跃连线的多路输入端口（如 `stereo.mix`）。
    pub const fn multi(id: &'static str, name: &'static str, socket_type: SocketType) -> Self {
        Self {
            id,
            name,
            socket_type,
            default_value: None,
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
            multi_input: true,
        }
    }

    /// 转换为可序列化的自有 `PortSpec`。
    pub fn to_owned_spec(self) -> PortSpec {
        PortSpec {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            socket_type: self.socket_type,
            default_value: self.default_value,
            min: self.min,
            max: self.max,
            unit: self.unit,
            multi_input: self.multi_input,
        }
    }
}

/// 可序列化的端口元数据描述，同时用于动态端口解析与 JSON Schema 导出。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PortSpec {
    pub id: String,
    pub name: String,
    pub socket_type: SocketType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default)]
    pub unit: ParameterUnit,
    #[serde(default)]
    pub multi_input: bool,
}

impl PortSpec {
    pub fn new(id: impl Into<String>, name: impl Into<String>, socket_type: SocketType) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            socket_type,
            default_value: None,
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
            multi_input: false,
        }
    }
}

/// 静态只读节点类型规范，构成统一目录的单一真相源。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeTypeSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub category: NodeCategory,
    pub inputs: &'static [PortSpecRef],
    pub outputs: &'static [PortSpecRef],
}

impl NodeTypeSpec {
    /// 查找静态输入端口定义。
    pub fn find_input(&self, port_id: &str) -> Option<&'static PortSpecRef> {
        self.inputs.iter().find(|port| port.id == port_id)
    }

    /// 查找静态输出端口定义。
    pub fn find_output(&self, port_id: &str) -> Option<&'static PortSpecRef> {
        self.outputs.iter().find(|port| port.id == port_id)
    }

    /// 导出可序列化的节点类型信息（供 CLI、UI 与 AI 内省）。
    pub fn to_info(self) -> NodeTypeInfo {
        NodeTypeInfo {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            category: self.category,
            inputs: self
                .inputs
                .iter()
                .copied()
                .map(PortSpecRef::to_owned_spec)
                .collect(),
            outputs: self
                .outputs
                .iter()
                .copied()
                .map(PortSpecRef::to_owned_spec)
                .collect(),
        }
    }
}

/// 可序列化且支持 JSON Schema 的节点类型目录条目。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeTypeInfo {
    pub id: String,
    pub name: String,
    pub category: NodeCategory,
    pub inputs: Vec<PortSpec>,
    pub outputs: Vec<PortSpec>,
}

/// 重复区跨迭代携带槽定义：每次迭代把出口值喂给下一次入口。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RepeatCarrySlot {
    pub id: String,
    pub name: String,
    pub socket_type: SocketType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<f64>,
}

impl RepeatCarrySlot {
    pub fn new(id: impl Into<String>, name: impl Into<String>, socket_type: SocketType) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            socket_type,
            default_value: None,
        }
    }

    #[must_use]
    pub fn with_default(mut self, value: f64) -> Self {
        self.default_value = Some(value);
        self
    }

    /// 转换为端口规范，供入口/出口节点动态端口解析复用。
    pub fn to_port_spec(&self) -> PortSpec {
        PortSpec {
            id: self.id.clone(),
            name: self.name.clone(),
            socket_type: self.socket_type,
            default_value: self.default_value,
            min: None,
            max: None,
            unit: ParameterUnit::Generic,
            multi_input: false,
        }
    }
}

/// 重复区（`zone.repeat.input` / `zone.repeat.output`）的显式配对规范。
///
/// 静态图上入口到出口保持无环 DAG；编译器按 `iterations`（1..=64）展开循环，
/// 并在每次迭代中将出口的 `carry_slots` 绑定到下一次入口。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RepeatZoneSpec {
    pub zone_id: String,
    pub iterations: u32,
    #[serde(default)]
    pub carry_slots: Vec<RepeatCarrySlot>,
}

impl RepeatZoneSpec {
    pub fn new(
        zone_id: impl Into<String>,
        iterations: u32,
        carry_slots: Vec<RepeatCarrySlot>,
    ) -> Self {
        Self {
            zone_id: zone_id.into(),
            iterations,
            carry_slots,
        }
    }
}

/// 节点上承载重复区配置的别名，与 `RepeatZoneSpec` 完全等价。
pub type RepeatZoneConfig = RepeatZoneSpec;
