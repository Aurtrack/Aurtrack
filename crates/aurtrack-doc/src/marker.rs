use aurtrack_core::{MarkerId, Tick};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 工程时间线段落标记（如 Intro / Verse / Chorus / Bridge），用于导航与命令寻址。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    pub id: MarkerId,
    pub name: String,
    pub tick: Tick,
    /// 可选语义色标签（如 `"accent"` / `"teal"` / `"amber"` / `"rose"` / `"violet"`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Marker {
    pub fn new(id: MarkerId, name: impl Into<String>, tick: Tick) -> Self {
        Self {
            id,
            name: name.into(),
            tick,
            color: None,
        }
    }

    #[must_use]
    pub fn with_color(mut self, color: impl Into<String>) -> Self {
        self.color = Some(color.into());
        self
    }
}
