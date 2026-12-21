use aurtrack_core::{MarkerId, Tick};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `marker.create` 参数：在指定音乐刻新建工程时间线段落标记。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkerCreateArgs {
    /// 可选显式段落标记 ID；缺省时自动生成 ULID。
    #[serde(default)]
    pub id: Option<MarkerId>,
    /// 段落标记显示名称（不能为空白字符串）。
    pub name: String,
    /// 段落标记所在时间刻（960 PPQ，必须非负）。
    pub tick: Tick,
    /// 可选语义色标签（如 `"accent"`、`"teal"`、`"amber"`）。
    #[serde(default)]
    pub color: Option<String>,
}

/// `marker.update` 参数：更新指定工程段落标记的名称、时间刻或语义色标签。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkerUpdateArgs {
    pub marker_id: MarkerId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub tick: Option<Tick>,
    /// 设置或替换语义色标签。
    #[serde(default)]
    pub color: Option<String>,
    /// 为 `true` 时清除已有语义色标签。
    #[serde(default)]
    pub clear_color: Option<bool>,
}

/// `marker.delete` 参数：删除指定的工程时间线段落标记。
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkerDeleteArgs {
    pub marker_id: MarkerId,
}
