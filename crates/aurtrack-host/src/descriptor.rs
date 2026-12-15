use aurtrack_core::{Latency, ParameterDescriptor};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 根据 CLAP `features` 推导出的插件大类，供轨道插槽校验与 AI 内省使用。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    AudioEffect,
    Instrument,
    NoteEffect,
    Analyzer,
    #[default]
    Unknown,
}

impl PluginKind {
    /// 按标准 CLAP feature 标签顺序推断插件类型；乐器优先于通用音频标签。
    pub fn from_features(features: &[String]) -> Self {
        let has = |tag: &str| features.iter().any(|item| item.eq_ignore_ascii_case(tag));
        if has("instrument") {
            Self::Instrument
        } else if has("audio-effect") {
            Self::AudioEffect
        } else if has("note-effect") {
            Self::NoteEffect
        } else if has("analyzer") {
            Self::Analyzer
        } else {
            Self::Unknown
        }
    }
}

/// 扫描得到的单个 CLAP 插件描述信息。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub description: String,
    pub features: Vec<String>,
    pub kind: PluginKind,
    pub path: String,
    #[serde(default)]
    pub has_gui: bool,
}

impl PluginInfo {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        vendor: impl Into<String>,
        version: impl Into<String>,
        description: impl Into<String>,
        features: Vec<String>,
        path: impl Into<String>,
    ) -> Self {
        let kind = PluginKind::from_features(&features);
        Self {
            id: id.into(),
            name: name.into(),
            vendor: vendor.into(),
            version: version.into(),
            description: description.into(),
            features,
            kind,
            path: path.into(),
            has_gui: false,
        }
    }

    #[must_use]
    pub const fn with_has_gui(mut self, has_gui: bool) -> Self {
        self.has_gui = has_gui;
        self
    }
}

/// 单个 CLAP 音频端口摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AudioPortSummary {
    pub id: u32,
    pub name: String,
    pub channel_count: u32,
    pub is_main: bool,
}

impl AudioPortSummary {
    pub fn new(id: u32, name: impl Into<String>, channel_count: u32, is_main: bool) -> Self {
        Self {
            id,
            name: name.into(),
            channel_count,
            is_main,
        }
    }
}

/// 单个 CLAP 音符端口摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotePortSummary {
    pub id: u32,
    pub name: String,
    pub supports_clap: bool,
    pub supports_midi: bool,
}

impl NotePortSummary {
    pub fn new(id: u32, name: impl Into<String>, supports_clap: bool, supports_midi: bool) -> Self {
        Self {
            id,
            name: name.into(),
            supports_clap,
            supports_midi,
        }
    }
}

/// 插件实例的端口、参数、延迟与状态扩展能力快照。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PluginCapabilities {
    pub parameters: Vec<ParameterDescriptor>,
    pub audio_inputs: Vec<AudioPortSummary>,
    pub audio_outputs: Vec<AudioPortSummary>,
    pub note_inputs: Vec<NotePortSummary>,
    pub note_outputs: Vec<NotePortSummary>,
    pub has_state: bool,
    #[serde(default)]
    pub has_gui: bool,
    pub latency: Latency,
}

/// 单个插件文件的扫描失败记录；单个坏插件绝不会中断整批扫描。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScanFailure {
    pub path: String,
    pub reason: String,
}

impl ScanFailure {
    pub fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

/// 一次目录扫描的汇总报告。
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScanReport {
    pub plugins: Vec<PluginInfo>,
    pub failures: Vec<ScanFailure>,
}

/// 隔离扫描子进程通过 stdout 输出的结构化 JSON 协议。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ScannerPayload {
    Ok { plugins: Vec<PluginInfo> },
    Err { reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_plugin_kind_from_clap_features() {
        let synth = vec!["instrument".to_string(), "stereo".to_string()];
        let fx = vec!["audio-effect".to_string(), "utility".to_string()];
        let unknown = vec!["stereo".to_string()];
        assert_eq!(PluginKind::from_features(&synth), PluginKind::Instrument);
        assert_eq!(PluginKind::from_features(&fx), PluginKind::AudioEffect);
        assert_eq!(PluginKind::from_features(&unknown), PluginKind::Unknown);
    }
}
