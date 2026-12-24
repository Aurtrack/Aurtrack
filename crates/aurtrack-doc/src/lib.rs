//! 职责：
//! - 定义 Aurtrack v1 纯数据工程文档模型（`Project`、`Track`、`Bus`、`Clip`、`Note`、`DeviceSlot`、`MediaAsset`）
//! - 提供严格的工程静态校验（格式版本、循环区间、全局实体 ID 唯一性、引用完整性与节点组库合法性）
//! - 提供工程文件夹原子持久化（`project.json` + 可选 `ui_layout.json` 边车 + `blake3` 去重 `media/` + 可重建 `cache/`）与单文件 ZIP 归档导入导出
//! - 基于 `schemars` 自动生成 `Project` 的 JSON Schema 契约
//!
//! 禁止：
//! - 依赖音频引擎、音频设备 IO、插件宿主实现或 UI crate
//! - 存储任何 UI 像素坐标、颜色、缩放或折叠状态等表现层字段
//! - 引入 `unsafe` 代码

#![forbid(unsafe_code)]

pub mod automation;
mod clip;
pub mod error;
pub mod marker;
pub mod mixer;
pub mod model;
pub mod schema;
pub mod store;
pub mod tempo;
pub mod track;
pub mod validate;
mod validate_automation;
mod validate_routing;
mod validate_timeline;

#[cfg(test)]
mod tests;

pub use automation::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, automation_target_bounds,
};
pub use error::DocError;
pub use marker::Marker;
pub use mixer::{Bus, BusIdExt, BusSend, MASTER_BUS_ID, MixerChannel, master_bus_id};
pub use model::{DEFAULT_PROJECT_BARS, PROJECT_FORMAT_VERSION, Project};
pub use schema::{project_json_schema, project_schema_json};
pub use store::{
    CACHE_DIR_NAME, ImportedPresetMedia, MAX_PRESET_MANIFEST_BYTES, MAX_PRESET_MEDIA_TOTAL_BYTES,
    MAX_RECOVERY_BYTES, MAX_UI_LAYOUT_BYTES, MEDIA_DIR_NAME, PRESET_FILE_EXTENSION,
    PRESET_FORMAT_VERSION, PRESET_MANIFEST_FILE_NAME, PROJECT_FILE_NAME, PresetExportOptions,
    PresetExportReport, PresetImportReport, PresetManifest, PresetSummary, RECOVERY_FILE_NAME,
    RecoverySnapshot, RecoverySummary, UI_LAYOUT_FILE_NAME, clear_recovery_snapshot,
    default_recovery_path, export_archive, export_preset, import_archive, import_media_bytes,
    import_preset, inspect_preset_archive, inspect_recovery_snapshot, load_folder,
    load_recovery_snapshot, load_ui_layout, resolve_media_path, save_folder, save_ui_layout,
    verify_media_files, write_recovery_snapshot,
};
pub use tempo::{TempoEvent, TimeSignatureEvent};
pub use track::{
    Clip, ClipContent, DEFAULT_POLYPHONY, DeviceSlot, FadeCurve, MediaAsset, MidiExpressionKind,
    MidiExpressionPoint, Note, SidechainSource, Track, TrackFreezeState, TrackKind,
};
pub use validate::validate_project;
