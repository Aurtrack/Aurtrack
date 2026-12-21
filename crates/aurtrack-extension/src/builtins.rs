use std::collections::BTreeMap;

use aurtrack_command::{CommandRequest, cmd_ids};
use aurtrack_core::{BusId, NodeId};
use serde_json::{Value, json};

use crate::builtins_chords::{chord_progression_extension, plan_chord_progression};
use crate::error::ExtensionError;
use crate::manifest::{
    DiscoveredExtension, ExtensionAction, ExtensionActionKind, ExtensionManifest,
    ExtensionParamKind, ExtensionParamSpec, ExtensionPermission, ExtensionSource,
};
use crate::runner::{ExtensionContext, ExtensionPlan};

/// 内置扩展 ID：母带处理链。
pub const EXT_MASTERING_CHAIN: &str = "builtin.mastering_chain";
/// 内置动作 ID：在主总线应用母带处理链。
pub const ACTION_APPLY_MASTERING_CHAIN: &str = "apply_mastering_chain";

/// 内置扩展 ID：混音总线模板。
pub const EXT_MIX_TEMPLATE: &str = "builtin.mix_template";
/// 内置动作 ID：创建混音总线模板。
pub const ACTION_CREATE_MIX_TEMPLATE: &str = "create_mix_template";

/// 内置扩展 ID：和弦进行生成器。
pub const EXT_CHORD_PROGRESSION: &str = "builtin.chord_progression";
/// 内置动作 ID：生成四组和弦进行 MIDI 片段。
pub const ACTION_GENERATE_CHORDS: &str = "generate_chords";

const MASTER_BUS_ID: &str = "bus-master";
const PRESET_FX_EQ3: &str = "preset.fx.eq3";
const PRESET_FX_COMPRESSOR: &str = "preset.fx.compressor";
const PRESET_FX_SATURATOR: &str = "preset.fx.saturator";
const PRESET_FX_REVERB: &str = "preset.fx.reverb";

/// 返回 Aurtrack v1 全部内置扩展列表（来源均为 `ExtensionSource::Builtin`）。
pub fn builtin_extensions() -> Vec<DiscoveredExtension> {
    vec![
        mastering_chain_extension(),
        mix_template_extension(),
        chord_progression_extension(),
    ]
}

/// 分发执行内置扩展动作，生成对应的标准 `CommandRequest` 序列。
pub(crate) fn plan_builtin_action(
    extension_id: &str,
    action_id: &str,
    params: &BTreeMap<String, Value>,
    ctx: &ExtensionContext,
) -> Result<ExtensionPlan, ExtensionError> {
    match (extension_id, action_id) {
        (EXT_MASTERING_CHAIN, ACTION_APPLY_MASTERING_CHAIN) => plan_mastering_chain(params),
        (EXT_MIX_TEMPLATE, ACTION_CREATE_MIX_TEMPLATE) => plan_mix_template(params),
        (EXT_CHORD_PROGRESSION, ACTION_GENERATE_CHORDS) => plan_chord_progression(params, ctx),
        _ => Err(ExtensionError::ActionNotFound(format!(
            "未知内置扩展动作 `{extension_id}/{action_id}`"
        ))),
    }
}

fn mastering_chain_extension() -> DiscoveredExtension {
    let style_param = ExtensionParamSpec::new(
        "style",
        "母带风格",
        ExtensionParamKind::Enum {
            options: vec!["clean".to_owned(), "warm".to_owned(), "punchy".to_owned()],
            default: "clean".to_owned(),
        },
    )
    .with_description("选择主总线均衡、压缩与饱和度风格预设");

    let action = ExtensionAction::new(
        ACTION_APPLY_MASTERING_CHAIN,
        "应用母带处理链",
        ExtensionActionKind::Builtin,
    )
    .with_description("在主总线依次挂载 EQ3、胶水压缩器与温暖饱和器")
    .with_params(vec![style_param]);

    let manifest = ExtensionManifest::new(
        EXT_MASTERING_CHAIN,
        "母带处理链",
        "1.0.0",
        ExtensionPermission::EditDocument,
        vec![action],
    )
    .with_description("在主总线快速挂载透明三段均衡、胶水压缩与温暖饱和母带链")
    .with_author("Aurtrack");

    DiscoveredExtension::new(manifest, ExtensionSource::Builtin, None)
}

fn mix_template_extension() -> DiscoveredExtension {
    let reverb_param = ExtensionParamSpec::new(
        "include_reverb_fx",
        "包含混响辅助总线",
        ExtensionParamKind::Boolean { default: true },
    )
    .with_description("勾选后额外创建 FX Reverb 总线并挂载透明多抽头混响");

    let action = ExtensionAction::new(
        ACTION_CREATE_MIX_TEMPLATE,
        "创建混音总线模板",
        ExtensionActionKind::Builtin,
    )
    .with_description("创建 Drums 与 Music 子混音总线，并按需附加 FX Reverb 辅助总线")
    .with_params(vec![reverb_param]);

    let manifest = ExtensionManifest::new(
        EXT_MIX_TEMPLATE,
        "混音总线模板",
        "1.0.0",
        ExtensionPermission::EditDocument,
        vec![action],
    )
    .with_description("一键搭建常用分层子混音总线与混响效果辅助总线")
    .with_author("Aurtrack");

    DiscoveredExtension::new(manifest, ExtensionSource::Builtin, None)
}

fn mastering_style_params(style: &str) -> Result<(Value, Value, Value), ExtensionError> {
    match style {
        "warm" => Ok((
            json!({
                "low_freq": 110.0, "low_gain_db": 1.8,
                "mid_freq": 800.0, "mid_gain_db": 0.5,
                "high_freq": 8000.0, "high_gain_db": -0.5,
            }),
            json!({
                "threshold_db": -16.0, "ratio": 2.5,
                "attack_ms": 20.0, "release_ms": 220.0,
                "knee_db": 10.0, "makeup_db": 1.5, "mix": 0.9,
            }),
            json!({ "drive": 2.2, "tone": 7500.0, "mix": 0.35, "output": 0.94 }),
        )),
        "punchy" => Ok((
            json!({
                "low_freq": 85.0, "low_gain_db": 1.5,
                "mid_freq": 1800.0, "mid_gain_db": 1.0,
                "high_freq": 9500.0, "high_gain_db": 1.5,
            }),
            json!({
                "threshold_db": -18.0, "ratio": 3.5,
                "attack_ms": 12.0, "release_ms": 100.0,
                "knee_db": 6.0, "makeup_db": 2.5, "mix": 1.0,
            }),
            json!({ "drive": 2.8, "tone": 11_000.0, "mix": 0.28, "output": 0.96 }),
        )),
        "clean" => Ok((
            json!({
                "low_freq": 90.0, "low_gain_db": 0.5,
                "mid_freq": 2500.0, "mid_gain_db": 0.0,
                "high_freq": 10_000.0, "high_gain_db": 1.0,
            }),
            json!({
                "threshold_db": -14.0, "ratio": 2.0,
                "attack_ms": 25.0, "release_ms": 160.0,
                "knee_db": 8.0, "makeup_db": 1.0, "mix": 0.85,
            }),
            json!({ "drive": 1.1, "tone": 14_000.0, "mix": 0.15, "output": 0.98 }),
        )),
        other => Err(ExtensionError::InvalidParam(format!(
            "不支持的母带风格 `{other}`"
        ))),
    }
}

fn plan_mastering_chain(params: &BTreeMap<String, Value>) -> Result<ExtensionPlan, ExtensionError> {
    let style = param_str(params, "style")?;
    let (eq_params, comp_params, sat_params) = mastering_style_params(style)?;

    let commands = vec![
        CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "id": NodeId::generate().as_str(),
                "bus_id": MASTER_BUS_ID,
                "group_id": PRESET_FX_EQ3,
                "params": eq_params,
            }),
        ),
        CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "id": NodeId::generate().as_str(),
                "bus_id": MASTER_BUS_ID,
                "group_id": PRESET_FX_COMPRESSOR,
                "params": comp_params,
            }),
        ),
        CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "id": NodeId::generate().as_str(),
                "bus_id": MASTER_BUS_ID,
                "group_id": PRESET_FX_SATURATOR,
                "params": sat_params,
            }),
        ),
    ];

    Ok(ExtensionPlan::new(
        commands,
        format!("已在主总线规划 `{style}` 风格母带处理链（EQ3 → Compressor → Saturator）"),
    ))
}

fn plan_mix_template(params: &BTreeMap<String, Value>) -> Result<ExtensionPlan, ExtensionError> {
    let include_reverb = param_bool(params, "include_reverb_fx")?;
    let drums_bus_id = BusId::generate();
    let music_bus_id = BusId::generate();

    let mut commands = vec![
        CommandRequest::new(
            cmd_ids::BUS_CREATE,
            json!({ "id": drums_bus_id.as_str(), "name": "Drums" }),
        ),
        CommandRequest::new(
            cmd_ids::BUS_CREATE,
            json!({ "id": music_bus_id.as_str(), "name": "Music" }),
        ),
    ];

    if include_reverb {
        let fx_bus_id = BusId::generate();
        commands.push(CommandRequest::new(
            cmd_ids::BUS_CREATE,
            json!({ "id": fx_bus_id.as_str(), "name": "FX Reverb" }),
        ));
        commands.push(CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "id": NodeId::generate().as_str(),
                "bus_id": fx_bus_id.as_str(),
                "group_id": PRESET_FX_REVERB,
                "params": {
                    "room_ms": 58.0,
                    "decay": 0.68,
                    "damping": 4800.0,
                    "mix": 1.0,
                },
            }),
        ));
    }

    let message = if include_reverb {
        "已规划混音总线模板：Drums、Music 与带透明混响的 FX Reverb 总线"
    } else {
        "已规划混音总线模板：Drums 与 Music 总线"
    };
    Ok(ExtensionPlan::new(commands, message))
}

pub(crate) fn param_str<'a>(
    params: &'a BTreeMap<String, Value>,
    key: &str,
) -> Result<&'a str, ExtensionError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ExtensionError::InvalidParam(format!("缺少字符串参数 `{key}`")))
}

fn param_bool(params: &BTreeMap<String, Value>, key: &str) -> Result<bool, ExtensionError> {
    params
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| ExtensionError::InvalidParam(format!("缺少布尔参数 `{key}`")))
}
