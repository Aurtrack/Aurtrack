use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use aurtrack_core::{AssetId, GroupId};
use aurtrack_graph::NodeGroup;
use serde::{Deserialize, Serialize};

use crate::error::DocError;
use crate::store::MEDIA_DIR_NAME;
use crate::store::zip_util::path_to_posix_string;
use crate::track::MediaAsset;

/// `.aurpreset` 可分享透明预设包格式版本号。
pub const PRESET_FORMAT_VERSION: u32 = 1;

/// 预设包内清单 JSON 文件名。
pub const PRESET_MANIFEST_FILE_NAME: &str = "preset.json";

/// 预设包标准文件扩展名（不含前导点）。
pub const PRESET_FILE_EXTENSION: &str = "aurpreset";

/// `preset.json` 清单文件的最大允许字节数（8 MiB 安全上限）。
pub const MAX_PRESET_MANIFEST_BYTES: usize = 8 * 1024 * 1024;

/// 单个预设包内打包媒体文件的累计最大允许字节数（128 MiB 安全上限）。
pub const MAX_PRESET_MEDIA_TOTAL_BYTES: u64 = 128 * 1024 * 1024;

/// 内置透明预设保留的 `GroupId` 前缀；外部预设不得冒用该前缀覆盖或抢占内置组标识。
pub(super) const BUILTIN_PRESET_GROUP_PREFIX: &str = "preset.";

/// `.aurpreset` 包内的纯数据清单模型（包含根组、全部传递依赖节点组与可选采样元数据）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetManifest {
    pub format_version: u32,
    pub root_group_id: GroupId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub is_instrument: bool,
    #[serde(default)]
    pub default_params: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_polyphony: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_asset_id: Option<AssetId>,
    pub groups: BTreeMap<GroupId, NodeGroup>,
    #[serde(default)]
    pub assets: BTreeMap<AssetId, MediaAsset>,
}

/// 供预设浏览器快速扫描使用的轻量摘要（仅读取并校验 `preset.json`，不解压采样）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSummary {
    pub path: PathBuf,
    pub name: String,
    pub description: String,
    pub author: String,
    pub tags: Vec<String>,
    pub is_instrument: bool,
    pub node_count: usize,
    pub group_count: usize,
    pub has_repeat_zone: bool,
    pub has_samples: bool,
}

/// 导出 `.aurpreset` 预设包的可选配置与元信息。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetExportOptions {
    pub root_group_id: GroupId,
    pub name: Option<String>,
    pub description: String,
    pub author: String,
    pub tags: Vec<String>,
    pub include_samples: bool,
    pub default_params: BTreeMap<String, f64>,
    pub default_polyphony: Option<u16>,
    pub default_asset_id: Option<AssetId>,
    pub ui_layout_json: Option<String>,
}

impl PresetExportOptions {
    /// 构造默认导出配置（默认打包引用的采样素材）。
    pub fn new(root_group_id: GroupId) -> Self {
        Self {
            root_group_id,
            name: None,
            description: String::new(),
            author: String::new(),
            tags: Vec::new(),
            include_samples: true,
            default_params: BTreeMap::new(),
            default_polyphony: None,
            default_asset_id: None,
            ui_layout_json: None,
        }
    }

    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    #[must_use]
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    #[must_use]
    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    #[must_use]
    pub const fn with_include_samples(mut self, include_samples: bool) -> Self {
        self.include_samples = include_samples;
        self
    }

    #[must_use]
    pub fn with_default_params(mut self, default_params: BTreeMap<String, f64>) -> Self {
        self.default_params = default_params;
        self
    }

    #[must_use]
    pub fn with_default_param(mut self, key: impl Into<String>, value: f64) -> Self {
        self.default_params.insert(key.into(), value);
        self
    }

    #[must_use]
    pub const fn with_default_polyphony(mut self, polyphony: u16) -> Self {
        self.default_polyphony = Some(polyphony);
        self
    }

    #[must_use]
    pub fn with_default_asset_id(mut self, asset_id: AssetId) -> Self {
        self.default_asset_id = Some(asset_id);
        self
    }

    #[must_use]
    pub fn with_ui_layout_json(mut self, ui_layout_json: impl Into<String>) -> Self {
        self.ui_layout_json = Some(ui_layout_json.into());
        self
    }
}

/// 预设包导出完成后的统计报告。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetExportReport {
    pub root_group_id: GroupId,
    pub group_count: usize,
    pub asset_count: usize,
    pub total_bytes: u64,
    pub has_ui_layout: bool,
}

/// 导入预设时新登记的媒体素材原始字节，供运行态解码装载或在未保存工程中暂存待落盘。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedPresetMedia {
    pub asset_id: AssetId,
    pub blake3: String,
    pub relative_path: String,
    pub bytes: Vec<u8>,
}

/// 预设包导入完成后的结果报告（含 ID 重映射、新增媒体、可选布局与非致命告警）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetImportReport {
    pub root_group_id: GroupId,
    pub original_root_group_id: GroupId,
    pub name: String,
    pub is_instrument: bool,
    pub group_count: usize,
    pub renamed_groups: BTreeMap<GroupId, GroupId>,
    pub asset_count: usize,
    pub renamed_assets: BTreeMap<AssetId, AssetId>,
    pub imported_media: Vec<ImportedPresetMedia>,
    pub default_params: BTreeMap<String, f64>,
    pub default_polyphony: Option<u16>,
    pub default_asset_id: Option<AssetId>,
    pub ui_layout_json: Option<String>,
    pub warnings: Vec<String>,
}

/// 校验预设默认参数表中所有数值均为有限浮点数。
pub(super) fn validate_default_params(params: &BTreeMap<String, f64>) -> Result<(), DocError> {
    for (key, &value) in params {
        if !value.is_finite() {
            return Err(DocError::Validation(format!(
                "预设默认参数 `{key}` 不是有限数：{value}"
            )));
        }
    }
    Ok(())
}

/// 将已规整的媒体相对路径转换为 `media/...` 形式的 POSIX 归档条目名，拒绝越出 `media/` 的路径。
pub(super) fn normalize_media_entry_name(clean_rel: &Path, raw: &str) -> Result<String, DocError> {
    let posix = path_to_posix_string(clean_rel)?;
    let prefix = format!("{MEDIA_DIR_NAME}/");
    if !posix.starts_with(&prefix) || posix.len() <= prefix.len() {
        return Err(DocError::PathTraversal(raw.to_owned()));
    }
    Ok(posix)
}
