use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::error::ExtensionError;
use crate::manifest::{
    ExtensionAction, ExtensionActionKind, ExtensionManifest, ExtensionParamKind,
    ExtensionParamSpec, ExtensionPermission,
};

const MAX_IDENTIFIER_LEN: usize = 64;

/// 校验扩展清单的字段完整性、标识唯一性、参数默认值范围与进程路径基本安全性。
pub fn validate_manifest(manifest: &ExtensionManifest) -> Result<(), ExtensionError> {
    validate_identifier(&manifest.id, "扩展 ID")?;
    if manifest.name.trim().is_empty() {
        return Err(ExtensionError::InvalidManifest(
            "扩展名称不能为空".to_owned(),
        ));
    }
    if manifest.version.trim().is_empty() {
        return Err(ExtensionError::InvalidManifest(
            "扩展版本号不能为空".to_owned(),
        ));
    }
    if manifest.actions.is_empty() {
        return Err(ExtensionError::InvalidManifest(
            "扩展必须至少声明一个可执行动作".to_owned(),
        ));
    }

    let mut action_ids = BTreeSet::new();
    for action in &manifest.actions {
        validate_action(action, &mut action_ids)?;
    }
    Ok(())
}

/// 校验并解析进程型扩展的可执行文件路径，严格阻断目录穿越与越权访问扩展根目录之外的文件。
///
/// - 若 `program` 包含路径分隔符（`/` 或 `\`），必须为相对于 `root_dir` 的安全路径，且规范化后仍位于 `root_dir` 内；
/// - 若 `program` 为裸可执行文件名（如 `"python3"`、`"node"`），校验无穿越与驱动器前缀后原样放行。
pub fn resolve_safe_program(root_dir: &Path, program: &str) -> Result<PathBuf, ExtensionError> {
    let trimmed = program.trim();
    if trimmed.is_empty() || program.contains('\0') {
        return Err(ExtensionError::InvalidManifest(
            "进程型扩展的 program 不能为空或包含空字符".to_owned(),
        ));
    }
    if has_parent_traversal(program) {
        return Err(ExtensionError::PermissionDenied(format!(
            "进程路径 `{program}` 禁止包含上级目录穿越片段 `..`"
        )));
    }
    if has_root_or_prefix(program) {
        return Err(ExtensionError::PermissionDenied(format!(
            "进程路径 `{program}` 禁止使用绝对路径或驱动器前缀"
        )));
    }

    if program.contains('/') || program.contains('\\') {
        let canonical_root = std::fs::canonicalize(root_dir)?;
        let candidate = root_dir.join(program);
        let canonical_prog = std::fs::canonicalize(&candidate)?;
        if !canonical_prog.starts_with(&canonical_root) {
            return Err(ExtensionError::PermissionDenied(format!(
                "进程路径 `{program}` 解析后逃逸出扩展根目录"
            )));
        }
        return Ok(canonical_prog);
    }

    Ok(PathBuf::from(program))
}

/// 校验指定权限等级的扩展是否允许生成并执行目标统一命令 ID（默认拒绝策略）。
pub fn check_command_allowed(
    permission: ExtensionPermission,
    command_id: &str,
) -> Result<(), ExtensionError> {
    if command_id.starts_with("extension.") {
        return Err(ExtensionError::PermissionDenied(format!(
            "禁止扩展递归调用扩展命令 `{command_id}`"
        )));
    }
    if !is_known_command(command_id) {
        return Err(ExtensionError::PermissionDenied(format!(
            "命令 `{command_id}` 未在命令注册表中登记，拒绝由扩展调用"
        )));
    }

    let allowed = match permission {
        ExtensionPermission::ReadOnly => is_read_only_command(command_id),
        ExtensionPermission::EditDocument => is_edit_document_command(command_id),
        ExtensionPermission::RenderExport => is_render_export_command(command_id),
    };
    if !allowed {
        return Err(ExtensionError::PermissionDenied(format!(
            "当前扩展权限 `{permission:?}` 不允许调用命令 `{command_id}`"
        )));
    }
    Ok(())
}

fn validate_identifier(value: &str, field_label: &str) -> Result<(), ExtensionError> {
    let valid = !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_LEN
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));
    if !valid {
        return Err(ExtensionError::InvalidManifest(format!(
            "{field_label} `{value}` 非法：须为 1..={MAX_IDENTIFIER_LEN} 位 ASCII 字母、数字或 `._-`"
        )));
    }
    Ok(())
}

fn validate_action<'a>(
    action: &'a ExtensionAction,
    action_ids: &mut BTreeSet<&'a str>,
) -> Result<(), ExtensionError> {
    validate_identifier(&action.id, "动作 ID")?;
    if !action_ids.insert(action.id.as_str()) {
        return Err(ExtensionError::InvalidManifest(format!(
            "存在重复的动作 ID `{}`",
            action.id
        )));
    }
    if action.label.trim().is_empty() {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{}` 的显示标签不能为空",
            action.id
        )));
    }

    validate_action_kind(&action.id, &action.kind)?;

    let mut param_keys = BTreeSet::new();
    for param in &action.params {
        validate_param_spec(&action.id, param, &mut param_keys)?;
    }
    Ok(())
}

fn validate_action_kind(action_id: &str, kind: &ExtensionActionKind) -> Result<(), ExtensionError> {
    match kind {
        ExtensionActionKind::Builtin => Ok(()),
        ExtensionActionKind::Macro { commands } => {
            if commands.is_empty() {
                return Err(ExtensionError::InvalidManifest(format!(
                    "宏动作 `{action_id}` 的命令列表不能为空"
                )));
            }
            for item in commands {
                if item.command.trim().is_empty() {
                    return Err(ExtensionError::InvalidManifest(format!(
                        "宏动作 `{action_id}` 包含空白命令 ID"
                    )));
                }
            }
            Ok(())
        },
        ExtensionActionKind::Process { program, .. } => {
            if program.trim().is_empty() || program.contains('\0') {
                return Err(ExtensionError::InvalidManifest(format!(
                    "进程动作 `{action_id}` 的 program 不能为空或包含空字符"
                )));
            }
            if has_parent_traversal(program) {
                return Err(ExtensionError::InvalidManifest(format!(
                    "进程动作 `{action_id}` 的 program `{program}` 禁止包含目录穿越 `..`"
                )));
            }
            Ok(())
        },
    }
}

fn validate_param_spec<'a>(
    action_id: &str,
    param: &'a ExtensionParamSpec,
    param_keys: &mut BTreeSet<&'a str>,
) -> Result<(), ExtensionError> {
    validate_identifier(&param.key, "参数键名")?;
    if !param_keys.insert(param.key.as_str()) {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 存在重复参数键名 `{}`",
            param.key
        )));
    }
    if param.label.trim().is_empty() {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 的参数 `{}` 缺少显示标签",
            param.key
        )));
    }
    validate_param_kind(action_id, &param.key, &param.kind)
}

fn validate_param_kind(
    action_id: &str,
    key: &str,
    kind: &ExtensionParamKind,
) -> Result<(), ExtensionError> {
    match kind {
        ExtensionParamKind::Number {
            min,
            max,
            step,
            default,
        } => validate_number_param(action_id, key, *min, *max, *step, *default),
        ExtensionParamKind::Integer { min, max, default } => {
            if let (Some(lo), Some(hi)) = (*min, *max)
                && lo > hi
            {
                return Err(ExtensionError::InvalidManifest(format!(
                    "动作 `{action_id}` 参数 `{key}` 下限 {lo} 大于上限 {hi}"
                )));
            }
            if min.is_some_and(|lo| *default < lo) || max.is_some_and(|hi| *default > hi) {
                return Err(ExtensionError::InvalidManifest(format!(
                    "动作 `{action_id}` 参数 `{key}` 默认值 {default} 超出声明范围"
                )));
            }
            Ok(())
        },
        ExtensionParamKind::Boolean { .. } | ExtensionParamKind::String { .. } => Ok(()),
        ExtensionParamKind::Enum { options, default } => {
            if options.is_empty() {
                return Err(ExtensionError::InvalidManifest(format!(
                    "动作 `{action_id}` 枚举参数 `{key}` 的 options 不能为空"
                )));
            }
            let mut seen = BTreeSet::new();
            for opt in options {
                if opt.trim().is_empty() {
                    return Err(ExtensionError::InvalidManifest(format!(
                        "动作 `{action_id}` 枚举参数 `{key}` 包含空白可选项"
                    )));
                }
                if !seen.insert(opt.as_str()) {
                    return Err(ExtensionError::InvalidManifest(format!(
                        "动作 `{action_id}` 枚举参数 `{key}` 存在重复选项 `{opt}`"
                    )));
                }
            }
            if !seen.contains(default.as_str()) {
                return Err(ExtensionError::InvalidManifest(format!(
                    "动作 `{action_id}` 枚举参数 `{key}` 默认值 `{default}` 不在 options 列表中"
                )));
            }
            Ok(())
        },
    }
}

fn validate_number_param(
    action_id: &str,
    key: &str,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    default: f64,
) -> Result<(), ExtensionError> {
    if !default.is_finite() {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 参数 `{key}` 默认值必须为有限实数"
        )));
    }
    if min.is_some_and(|lo| !lo.is_finite()) || max.is_some_and(|hi| !hi.is_finite()) {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 参数 `{key}` 的上下限必须为有限实数"
        )));
    }
    if let (Some(lo), Some(hi)) = (min, max)
        && lo > hi
    {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 参数 `{key}` 下限 {lo} 大于上限 {hi}"
        )));
    }
    if step.is_some_and(|s| !s.is_finite() || s <= 0.0) {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 参数 `{key}` 的步长 step 必须为有限正数"
        )));
    }
    if min.is_some_and(|lo| default < lo) || max.is_some_and(|hi| default > hi) {
        return Err(ExtensionError::InvalidManifest(format!(
            "动作 `{action_id}` 参数 `{key}` 默认值 {default} 超出声明范围"
        )));
    }
    Ok(())
}

fn has_parent_traversal(program: &str) -> bool {
    program.split(['/', '\\']).any(|segment| segment == "..")
        || Path::new(program)
            .components()
            .any(|component| matches!(component, Component::ParentDir))
}

fn has_root_or_prefix(program: &str) -> bool {
    let bytes = program.as_bytes();
    let has_windows_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    program.starts_with('/')
        || program.starts_with('\\')
        || has_windows_drive
        || Path::new(program)
            .components()
            .any(|component| matches!(component, Component::RootDir | Component::Prefix(_)))
}

fn is_known_command(command_id: &str) -> bool {
    aurtrack_command::find_command(command_id).is_some()
}

fn is_read_only_command(command_id: &str) -> bool {
    command_id.starts_with("system.")
        || matches!(
            command_id,
            "project.summary"
                | "project.query"
                | "project.templates"
                | "history.status"
                | "transport.state"
                | "record.state"
        )
}

fn is_edit_document_command(command_id: &str) -> bool {
    is_read_only_command(command_id)
        || command_id == "project.update"
        || command_id.starts_with("track.")
        || command_id.starts_with("bus.")
        || command_id.starts_with("device.")
        || command_id.starts_with("group.")
        || command_id.starts_with("clip.")
        || command_id.starts_with("note.")
        || command_id.starts_with("midi_cc.")
        || command_id.starts_with("marker.")
        || command_id.starts_with("automation.")
        || command_id.starts_with("tempo.")
        || command_id.starts_with("timesig.")
}

fn is_render_export_command(command_id: &str) -> bool {
    is_edit_document_command(command_id)
        || matches!(command_id, "render.wav" | "render.stems" | "midi.export")
}
