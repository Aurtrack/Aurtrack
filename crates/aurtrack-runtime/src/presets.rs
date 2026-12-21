use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use aurtrack_command::CommandError;
use aurtrack_command::args::PresetExportArgs;
use aurtrack_core::{AssetId, BusId, GroupId, NodeId, TrackId};
use aurtrack_doc::{
    DEFAULT_POLYPHONY, DeviceSlot, MASTER_BUS_ID, PRESET_FILE_EXTENSION, PresetExportOptions,
    PresetSummary, Project, inspect_preset_archive, load_ui_layout,
};

/// 用户预设库在配置根目录下的子目录名。
const PRESETS_DIR_NAME: &str = "presets";

/// 从透明节点组设备槽提取的默认参数、复音数与可选采样引用。
pub(crate) type SlotDefaults = (BTreeMap<String, f64>, u16, Option<AssetId>);

/// `preset.import` 解析后的有效挂载目标（轨道、自定义混音总线或主总线）。
pub(crate) enum MountTarget {
    Track(TrackId),
    Bus(BusId),
    Master,
}

/// 跨平台默认用户预设目录：优先读取 `AURTRACK_CONFIG_DIR/presets`，
/// 否则使用平台标准配置目录 `<config_dir>/Aurtrack/presets`。
///
/// 复用 `aurtrack_host::default_plugin_directory()` 的根目录解析约定，确保与插件目录完全一致。
pub fn default_preset_directory() -> Option<PathBuf> {
    aurtrack_host::default_plugin_directory()
        .and_then(|dir| dir.parent().map(|parent| parent.join(PRESETS_DIR_NAME)))
}

/// 扫描指定目录下的 `.aurpreset` 用户预设包并返回轻量摘要列表。
///
/// - 目录不存在、非目录或无法读取时返回空列表。
/// - 仅扫描常规非符号链接且扩展名（不区分大小写）为 `.aurpreset` 的文件。
/// - 自动跳过无法读取或结构损坏的归档，避免单个坏文件破坏预设浏览器。
/// - 结果按 `(name.to_lowercase(), path)` 确定性排序。
pub fn list_user_presets_in(dir: &Path) -> Vec<PresetSummary> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut summaries = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let file_type = metadata.file_type();
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        let is_preset = path
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(PRESET_FILE_EXTENSION));
        if is_preset && let Ok(summary) = inspect_preset_archive(&path) {
            summaries.push(summary);
        }
    }

    summaries.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.path.cmp(&right.path))
    });
    summaries
}

/// 扫描默认用户预设目录中的全部有效 `.aurpreset` 预设包；目录无法解析或不存在时返回空列表。
pub fn list_user_presets() -> Vec<PresetSummary> {
    default_preset_directory().map_or_else(Vec::new, |dir| list_user_presets_in(&dir))
}

/// 将 `preset.export` 命令参数、可选设备槽默认值与工程边车布局组装为 `PresetExportOptions`。
pub(crate) fn build_export_options(
    args: PresetExportArgs,
    slot_defaults: Option<SlotDefaults>,
    project_dir: Option<&Path>,
) -> PresetExportOptions {
    let mut options = PresetExportOptions::new(args.group_id)
        .with_include_samples(args.include_samples)
        .with_tags(args.tags);
    if let Some(name) = args.name {
        options = options.with_name(name);
    }
    if let Some(description) = args.description {
        options = options.with_description(description);
    }
    if let Some(author) = args.author {
        options = options.with_author(author);
    }
    if let Some((params, polyphony, asset_ref)) = slot_defaults {
        options = options
            .with_default_params(params)
            .with_default_polyphony(polyphony);
        if let Some(asset_id) = asset_ref {
            options = options.with_default_asset_id(asset_id);
        }
    }
    let layout = args
        .ui_layout_json
        .or_else(|| project_dir.and_then(|dir| load_ui_layout(dir).ok().flatten()));
    if let Some(layout_json) = layout {
        options = options.with_ui_layout_json(layout_json);
    }
    options
}

/// 在全工程轨道、总线与主总线设备链中查找透明节点组槽位并复制其默认值；缺失或为 CLAP 槽位时返回明确错误。
pub(crate) fn extract_slot_defaults(
    project: &Project,
    slot_id: &NodeId,
) -> Result<SlotDefaults, CommandError> {
    let found = project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .find(|slot| slot.id() == slot_id);
    match found {
        Some(DeviceSlot::NodeGroup {
            params,
            polyphony,
            asset_ref,
            ..
        }) => Ok((params.clone(), *polyphony, asset_ref.clone())),
        Some(DeviceSlot::ClapPlugin { .. }) => Err(CommandError::ValidationFailed(format!(
            "设备槽 `{slot_id}` 为 CLAP 插件，无法作为透明节点组预设默认值来源"
        ))),
        Some(_) => Err(CommandError::InternalError(
            "遇到未支持的设备槽变体".to_owned(),
        )),
        None => Err(CommandError::NotFound(format!("设备槽 `{slot_id}` 不存在"))),
    }
}

/// 校验并返回预设导入后的挂载目标（轨道、自定义混音总线或 `"bus-master"` 主总线）。
pub(crate) fn resolve_mount_target(
    project: &Project,
    raw_id: &str,
) -> Result<MountTarget, CommandError> {
    if raw_id.trim().is_empty() {
        return Err(CommandError::InvalidArgs("挂载目标 ID 不能为空".to_owned()));
    }
    if raw_id == MASTER_BUS_ID {
        return Ok(MountTarget::Master);
    }
    if let Some(track) = project.tracks.iter().find(|t| t.id.as_str() == raw_id) {
        return Ok(MountTarget::Track(track.id.clone()));
    }
    if let Some(bus) = project.buses.iter().find(|b| b.id.as_str() == raw_id) {
        return Ok(MountTarget::Bus(bus.id.clone()));
    }
    Err(CommandError::NotFound(format!(
        "挂载目标轨道或总线 `{raw_id}` 不存在"
    )))
}

/// 在目标轨道或总线末尾追加新创建的透明节点组设备槽，返回分配的稳定 `NodeId`。
pub(crate) fn attach_mounted_device(
    project: &mut Project,
    target: &MountTarget,
    group_id: &GroupId,
    defaults: (BTreeMap<String, f64>, Option<u16>, Option<AssetId>),
) -> Result<NodeId, CommandError> {
    let device_id = allocate_fresh_device_id(project);
    let (default_params, default_polyphony, default_asset_id) = defaults;
    let mut slot = DeviceSlot::node_group(device_id.clone(), group_id.clone())
        .with_polyphony(default_polyphony.unwrap_or(DEFAULT_POLYPHONY))
        .with_bypassed(false);
    if let Some(asset_id) = default_asset_id {
        slot = slot.with_asset_ref(asset_id);
    }
    for (key, value) in default_params {
        slot = slot.with_node_param(key, value);
    }

    match target {
        MountTarget::Track(id) => project
            .find_track_mut(id)
            .ok_or_else(|| CommandError::NotFound(format!("轨道 `{id}` 不存在")))?
            .devices
            .push(slot),
        MountTarget::Bus(id) => project
            .find_bus_mut(id)
            .ok_or_else(|| CommandError::NotFound(format!("总线 `{id}` 不存在")))?
            .devices
            .push(slot),
        MountTarget::Master => project.master_devices.push(slot),
    }
    Ok(device_id)
}

fn allocate_fresh_device_id(project: &Project) -> NodeId {
    loop {
        let candidate = NodeId::generate();
        let exists = project
            .tracks
            .iter()
            .flat_map(|track| track.devices.iter())
            .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
            .chain(project.master_devices.iter())
            .any(|slot| slot.id() == &candidate);
        if !exists {
            return candidate;
        }
    }
}
