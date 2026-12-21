use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aurtrack_command::CommandRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::builtins::{builtin_extensions, plan_builtin_action};
use crate::error::ExtensionError;
use crate::manifest::{
    DiscoveredExtension, ExtensionActionKind, ExtensionManifest, ExtensionSource,
};
use crate::process::{ProcessSpec, run_process_action};
use crate::security::{check_command_allowed, validate_manifest};
use crate::template::{render_macro_commands, resolve_params};

pub use crate::process::MAX_PROCESS_OUTPUT_BYTES;

const MAX_MANIFEST_BYTES: u64 = 1_048_576;

const fn default_time_sig_num() -> u16 {
    4
}

const fn default_time_sig_den() -> u16 {
    4
}

/// 执行扩展动作时传入的当前工程与编辑器只读上下文。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionContext {
    #[serde(default)]
    pub project_summary: Value,
    #[serde(default)]
    pub selected_track_id: Option<String>,
    #[serde(default)]
    pub selected_track_is_midi: bool,
    #[serde(default)]
    pub selected_bus_id: Option<String>,
    #[serde(default)]
    pub playhead_tick: i64,
    #[serde(default = "default_time_sig_num")]
    pub time_sig_num: u16,
    #[serde(default = "default_time_sig_den")]
    pub time_sig_den: u16,
}

impl Default for ExtensionContext {
    fn default() -> Self {
        Self {
            project_summary: Value::Null,
            selected_track_id: None,
            selected_track_is_midi: false,
            selected_bus_id: None,
            playhead_tick: 0,
            time_sig_num: default_time_sig_num(),
            time_sig_den: default_time_sig_den(),
        }
    }
}

impl ExtensionContext {
    /// 构造默认的 4/4 拍空上下文。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注入工程摘要快照。
    #[must_use]
    pub fn with_project_summary(mut self, summary: Value) -> Self {
        self.project_summary = summary;
        self
    }

    /// 设置当前选中的轨道 ID 及是否为 MIDI 轨道。
    #[must_use]
    pub fn with_selected_track(mut self, track_id: impl Into<String>, is_midi: bool) -> Self {
        self.selected_track_id = Some(track_id.into());
        self.selected_track_is_midi = is_midi;
        self
    }

    /// 设置当前选中的总线 ID。
    #[must_use]
    pub fn with_selected_bus(mut self, bus_id: impl Into<String>) -> Self {
        self.selected_bus_id = Some(bus_id.into());
        self
    }

    /// 设置当前播放头音乐刻位置。
    #[must_use]
    pub fn with_playhead_tick(mut self, tick: i64) -> Self {
        self.playhead_tick = tick;
        self
    }

    /// 设置工程拍号（分子/分母）。
    #[must_use]
    pub fn with_time_signature(mut self, num: u16, den: u16) -> Self {
        self.time_sig_num = num;
        self.time_sig_den = den;
        self
    }
}

/// 扩展动作规划产出：已通过权限门禁校验的命令序列与用户可读摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionPlan {
    pub commands: Vec<CommandRequest>,
    pub message: String,
}

impl ExtensionPlan {
    /// 构造扩展执行规划结果。
    pub fn new(commands: Vec<CommandRequest>, message: impl Into<String>) -> Self {
        Self {
            commands,
            message: message.into(),
        }
    }
}

/// 返回用户级扩展安装目录（`<local_data_dir>/Aurtrack/extensions`）。
pub fn user_extensions_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join("Aurtrack").join("extensions"))
}

/// 按 `Builtin -> User -> Project` 优先级发现全部有效扩展，安全跳过损坏或非法清单。
pub fn discover_extensions(project_root: Option<&Path>) -> Vec<DiscoveredExtension> {
    let mut extensions = builtin_extensions();
    let mut seen_ids: BTreeSet<String> = extensions
        .iter()
        .map(|ext| ext.manifest.id.clone())
        .collect();

    if let Some(user_dir) = user_extensions_dir() {
        scan_extensions_dir(
            &user_dir,
            ExtensionSource::User,
            &mut seen_ids,
            &mut extensions,
        );
    }
    if let Some(root) = project_root {
        let project_dir = root.join("extensions");
        scan_extensions_dir(
            &project_dir,
            ExtensionSource::Project,
            &mut seen_ids,
            &mut extensions,
        );
    }
    extensions
}

/// 规划执行指定扩展的某个动作：完成参数校验、分发执行并对每条产出命令做权限门禁审查。
pub fn plan_extension_action(
    ext: &DiscoveredExtension,
    action_id: &str,
    provided_params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> Result<ExtensionPlan, ExtensionError> {
    let Some(action) = ext.manifest.actions.iter().find(|a| a.id == action_id) else {
        return Err(ExtensionError::ActionNotFound(format!(
            "扩展 `{}` 中不存在动作 `{action_id}`",
            ext.manifest.id
        )));
    };

    let resolved_params = resolve_params(&action.params, provided_params)?;
    let plan = match &action.kind {
        ExtensionActionKind::Builtin => {
            plan_builtin_action(&ext.manifest.id, &action.id, &resolved_params, ctx)?
        },
        ExtensionActionKind::Macro { commands } => {
            let vars = merge_macro_context(&resolved_params, ctx);
            let rendered = render_macro_commands(commands, &vars)?;
            ExtensionPlan::new(
                rendered,
                format!(
                    "已规划扩展 `{}` 的宏动作 `{}`",
                    ext.manifest.name, action.label
                ),
            )
        },
        ExtensionActionKind::Process {
            program,
            args,
            timeout_ms,
        } => {
            let spec = ProcessSpec {
                program,
                args,
                timeout_ms: *timeout_ms,
            };
            run_process_action(ext, action, &spec, &resolved_params, ctx)?
        },
    };

    for req in &plan.commands {
        check_command_allowed(ext.manifest.permissions, &req.cmd)?;
    }
    Ok(plan)
}

fn scan_extensions_dir(
    dir: &Path,
    source: ExtensionSource,
    seen_ids: &mut BTreeSet<String>,
    out: &mut Vec<DiscoveredExtension>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };

    let mut subdirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();

    for subdir in subdirs {
        let manifest_path = subdir.join("manifest.json");
        let Ok(meta) = std::fs::metadata(&manifest_path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<ExtensionManifest>(&raw) else {
            continue;
        };
        if validate_manifest(&manifest).is_err() {
            continue;
        }
        if !seen_ids.insert(manifest.id.clone()) {
            continue;
        }
        out.push(DiscoveredExtension::new(manifest, source, Some(subdir)));
    }
}

fn merge_macro_context(
    resolved_params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> BTreeMap<String, Value> {
    let mut vars = resolved_params.clone();
    vars.entry("playhead_tick".to_owned())
        .or_insert_with(|| Value::from(ctx.playhead_tick));
    vars.entry("time_sig_num".to_owned())
        .or_insert_with(|| Value::from(ctx.time_sig_num));
    vars.entry("time_sig_den".to_owned())
        .or_insert_with(|| Value::from(ctx.time_sig_den));
    if let Some(track_id) = &ctx.selected_track_id {
        vars.entry("selected_track_id".to_owned())
            .or_insert_with(|| Value::String(track_id.clone()));
    }
    if let Some(bus_id) = &ctx.selected_bus_id {
        vars.entry("selected_bus_id".to_owned())
            .or_insert_with(|| Value::String(bus_id.clone()));
    }
    vars
}
