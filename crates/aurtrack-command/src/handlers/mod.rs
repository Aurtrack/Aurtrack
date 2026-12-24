pub(crate) mod automation;
pub(crate) mod batch;
pub(crate) mod clip;
pub(crate) mod clip_edit;
pub(crate) mod device;
pub(crate) mod device_manage;
pub(crate) mod group;
pub(crate) mod group_nodes;
pub(crate) mod group_params;
pub(crate) mod group_unwrap;
pub(crate) mod group_wires;
pub(crate) mod group_wrap;
pub(crate) mod marker;
pub(crate) mod midi_cc;
pub(crate) mod project;
pub(crate) mod query;
pub(crate) mod summary;
pub(crate) mod tempo;
pub(crate) mod track;
pub(crate) mod track_manage;

use aurtrack_doc::{MixerChannel, Project, Track, project_json_schema};
use aurtrack_graph::{NodeTypeSpec, all_node_types, find_node_type};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::args::{EmptyArgs, MixerPatch, SystemDescribeArgs, SystemNodeTypesArgs};
use crate::error::CommandError;
use crate::protocol::CommandSpec;
use crate::registry::{cmd_ids, find_by_mcp_name, find_command, registry};

const DEFAULT_SYSTEM_LIMIT: usize = 50;
const MAX_SYSTEM_LIMIT: usize = 200;

/// 统一反序列化命令参数：将缺省的 `null` 视为空对象 `{}`，便于无参或全选填命令调用。
pub(crate) fn parse_args<T: DeserializeOwned>(raw: Value) -> Result<T, CommandError> {
    let normalized = if raw.is_null() {
        Value::Object(Map::new())
    } else {
        raw
    };
    serde_json::from_value(normalized).map_err(|err| CommandError::InvalidArgs(err.to_string()))
}

/// 将响应载荷序列化为 `serde_json::Value`。
pub(crate) fn to_json<T: Serialize>(value: &T) -> Result<Value, CommandError> {
    serde_json::to_value(value)
        .map_err(|err| CommandError::InternalError(format!("序列化响应数据失败：{err}")))
}

/// 校验实体名称非空白，避免创建难以寻址的空名轨道、总线或片段。
pub(crate) fn ensure_non_empty_name(name: &str, label: &str) -> Result<(), CommandError> {
    if name.trim().is_empty() {
        return Err(CommandError::ValidationFailed(format!(
            "{label}不能为空白字符串"
        )));
    }
    Ok(())
}

/// 校验轨道未处于冻结状态；冻结轨道禁止修改片段、音符与设备链。
pub(crate) fn ensure_track_not_frozen(track: &Track) -> Result<(), CommandError> {
    if track.is_frozen() {
        return Err(CommandError::ValidationFailed(format!(
            "轨道「{}」已冻结，请先解冻后再编辑",
            track.name
        )));
    }
    Ok(())
}

/// 将局部混音补丁应用到目标通道。
pub(crate) fn apply_mixer_patch(channel: &mut MixerChannel, patch: &MixerPatch) {
    if let Some(gain) = patch.gain {
        channel.gain = gain;
    }
    if let Some(pan) = patch.pan {
        channel.pan = pan;
    }
    if let Some(muted) = patch.muted {
        channel.muted = muted;
    }
    if let Some(solo) = patch.solo {
        channel.solo = solo;
    }
}

/// 计算安全无越界的分页切片区间 `(start, end, effective_limit)`。
pub(crate) fn paginate_bounds(
    total: usize,
    offset: usize,
    limit: Option<usize>,
    default_limit: usize,
    max_limit: usize,
) -> Result<(usize, usize, usize), CommandError> {
    if matches!(limit, Some(0)) {
        return Err(CommandError::InvalidArgs(
            "分页参数 limit 必须大于 0".to_owned(),
        ));
    }
    let effective = limit.unwrap_or(default_limit).min(max_limit);
    let start = offset.min(total);
    let end = start.saturating_add(effective).min(total);
    Ok((start, end, effective))
}

/// 判断命令是否属于在内存 `Project` 上直接执行的文档写命令。
pub(crate) fn is_project_mutation(cmd: &str) -> bool {
    matches!(
        cmd,
        cmd_ids::PROJECT_UPDATE
            | cmd_ids::TRACK_CREATE
            | cmd_ids::TRACK_DELETE
            | cmd_ids::TRACK_UPDATE
            | cmd_ids::TRACK_DUPLICATE
            | cmd_ids::TRACK_REORDER
            | cmd_ids::TRACK_SEND_SET
            | cmd_ids::TRACK_UNFREEZE
            | cmd_ids::BUS_CREATE
            | cmd_ids::BUS_DELETE
            | cmd_ids::BUS_UPDATE
            | cmd_ids::BUS_SEND_SET
            | cmd_ids::DEVICE_ADD_GROUP
            | cmd_ids::DEVICE_ADD_CLAP
            | cmd_ids::DEVICE_REMOVE
            | cmd_ids::DEVICE_SET_PARAM
            | cmd_ids::DEVICE_SET_BYPASS
            | cmd_ids::DEVICE_SET_POLYPHONY
            | cmd_ids::DEVICE_REBIND_GROUP
            | cmd_ids::DEVICE_REORDER
            | cmd_ids::DEVICE_SET_SIDECHAIN
            | cmd_ids::GROUP_DUPLICATE
            | cmd_ids::GROUP_SET_GRAPH
            | cmd_ids::GROUP_ADD_NODE
            | cmd_ids::GROUP_ADD_REPEAT_ZONE
            | cmd_ids::GROUP_REMOVE_NODES
            | cmd_ids::GROUP_DUPLICATE_NODES
            | cmd_ids::GROUP_SET_NODE_PARAM
            | cmd_ids::GROUP_SET_NODE_BYPASS
            | cmd_ids::GROUP_CONNECT
            | cmd_ids::GROUP_DISCONNECT
            | cmd_ids::GROUP_SET_CONNECTION_MUTED
            | cmd_ids::GROUP_SET_INTERFACE
            | cmd_ids::GROUP_WRAP_SELECTION
            | cmd_ids::GROUP_UNWRAP_NODE
            | cmd_ids::GROUP_RESET_BUILTIN
            | cmd_ids::CLIP_CREATE
            | cmd_ids::CLIP_DELETE
            | cmd_ids::CLIP_UPDATE
            | cmd_ids::CLIP_SPLIT
            | cmd_ids::CLIP_DUPLICATE
            | cmd_ids::NOTE_ADD
            | cmd_ids::NOTE_UPDATE
            | cmd_ids::NOTE_DELETE
            | cmd_ids::NOTE_QUANTIZE
            | cmd_ids::MIDI_CC_ADD
            | cmd_ids::MIDI_CC_UPDATE
            | cmd_ids::MIDI_CC_DELETE
            | cmd_ids::MARKER_CREATE
            | cmd_ids::MARKER_UPDATE
            | cmd_ids::MARKER_DELETE
            | cmd_ids::TEMPO_CREATE
            | cmd_ids::TEMPO_UPDATE
            | cmd_ids::TEMPO_DELETE
            | cmd_ids::TIMESIG_SET
            | cmd_ids::AUTOMATION_LANE_CREATE
            | cmd_ids::AUTOMATION_LANE_DELETE
            | cmd_ids::AUTOMATION_LANE_SET_ENABLED
            | cmd_ids::AUTOMATION_POINT_ADD
            | cmd_ids::AUTOMATION_POINT_UPDATE
            | cmd_ids::AUTOMATION_POINT_DELETE
    )
}

/// 执行单条工程文档写命令（供单命令提交与 `transaction.batch` 共享，外层统一校验与提交）。
pub(crate) fn execute_project_mutation(
    cmd: &str,
    args: Value,
    project: &mut Project,
) -> Result<Value, CommandError> {
    match cmd {
        cmd_ids::PROJECT_UPDATE => project::handle_project_update(project, args),
        cmd_ids::TRACK_CREATE => track::handle_track_create(project, args),
        cmd_ids::TRACK_DELETE => track::handle_track_delete(project, args),
        cmd_ids::TRACK_UPDATE => track::handle_track_update(project, args),
        cmd_ids::TRACK_DUPLICATE => track_manage::handle_track_duplicate(project, args),
        cmd_ids::TRACK_REORDER => track_manage::handle_track_reorder(project, args),
        cmd_ids::TRACK_SEND_SET => track::handle_track_send_set(project, args),
        cmd_ids::TRACK_UNFREEZE => track::handle_track_unfreeze(project, args),
        cmd_ids::BUS_CREATE => track::handle_bus_create(project, args),
        cmd_ids::BUS_DELETE => track::handle_bus_delete(project, args),
        cmd_ids::BUS_UPDATE => track::handle_bus_update(project, args),
        cmd_ids::BUS_SEND_SET => track::handle_bus_send_set(project, args),
        cmd_ids::DEVICE_ADD_GROUP => device::handle_device_add_group(project, args),
        cmd_ids::DEVICE_ADD_CLAP => device::handle_device_add_clap(project, args),
        cmd_ids::DEVICE_REMOVE => device::handle_device_remove(project, args),
        cmd_ids::DEVICE_SET_PARAM => device::handle_device_set_param(project, args),
        cmd_ids::DEVICE_SET_BYPASS => device::handle_device_set_bypass(project, args),
        cmd_ids::DEVICE_SET_POLYPHONY => device::handle_device_set_polyphony(project, args),
        cmd_ids::DEVICE_REBIND_GROUP => device_manage::handle_device_rebind_group(project, args),
        cmd_ids::DEVICE_REORDER => device_manage::handle_device_reorder(project, args),
        cmd_ids::DEVICE_SET_SIDECHAIN => device_manage::handle_device_set_sidechain(project, args),
        cmd_ids::GROUP_DUPLICATE => group::handle_group_duplicate(project, args),
        cmd_ids::GROUP_SET_GRAPH => group::handle_group_set_graph(project, args),
        cmd_ids::GROUP_ADD_NODE => group_nodes::handle_group_add_node(project, args),
        cmd_ids::GROUP_ADD_REPEAT_ZONE => group_nodes::handle_group_add_repeat_zone(project, args),
        cmd_ids::GROUP_REMOVE_NODES => group_nodes::handle_group_remove_nodes(project, args),
        cmd_ids::GROUP_DUPLICATE_NODES => group_nodes::handle_group_duplicate_nodes(project, args),
        cmd_ids::GROUP_SET_NODE_PARAM => group_params::handle_group_set_node_param(project, args),
        cmd_ids::GROUP_SET_NODE_BYPASS => group_params::handle_group_set_node_bypass(project, args),
        cmd_ids::GROUP_CONNECT => group_wires::handle_group_connect(project, args),
        cmd_ids::GROUP_DISCONNECT => group_wires::handle_group_disconnect(project, args),
        cmd_ids::GROUP_SET_CONNECTION_MUTED => {
            group_wires::handle_group_set_connection_muted(project, args)
        },
        cmd_ids::GROUP_SET_INTERFACE => group_wires::handle_group_set_interface(project, args),
        cmd_ids::GROUP_WRAP_SELECTION => group_wrap::handle_group_wrap_selection(project, args),
        cmd_ids::GROUP_UNWRAP_NODE => group_unwrap::handle_group_unwrap_node(project, args),
        cmd_ids::GROUP_RESET_BUILTIN => group::handle_group_reset_builtin(project, args),
        cmd_ids::CLIP_CREATE => clip::handle_clip_create(project, args),
        cmd_ids::CLIP_DELETE => clip::handle_clip_delete(project, args),
        cmd_ids::CLIP_UPDATE => clip::handle_clip_update(project, args),
        cmd_ids::CLIP_SPLIT => clip_edit::handle_clip_split(project, args),
        cmd_ids::CLIP_DUPLICATE => clip::handle_clip_duplicate(project, args),
        cmd_ids::NOTE_ADD => clip::handle_note_add(project, args),
        cmd_ids::NOTE_UPDATE => clip::handle_note_update(project, args),
        cmd_ids::NOTE_DELETE => clip::handle_note_delete(project, args),
        cmd_ids::NOTE_QUANTIZE => clip_edit::handle_note_quantize(project, args),
        cmd_ids::MIDI_CC_ADD => midi_cc::handle_midi_cc_add(project, args),
        cmd_ids::MIDI_CC_UPDATE => midi_cc::handle_midi_cc_update(project, args),
        cmd_ids::MIDI_CC_DELETE => midi_cc::handle_midi_cc_delete(project, args),
        cmd_ids::MARKER_CREATE => marker::handle_marker_create(project, args),
        cmd_ids::MARKER_UPDATE => marker::handle_marker_update(project, args),
        cmd_ids::MARKER_DELETE => marker::handle_marker_delete(project, args),
        cmd_ids::TEMPO_CREATE => tempo::handle_tempo_create(project, args),
        cmd_ids::TEMPO_UPDATE => tempo::handle_tempo_update(project, args),
        cmd_ids::TEMPO_DELETE => tempo::handle_tempo_delete(project, args),
        cmd_ids::TIMESIG_SET => tempo::handle_timesig_set(project, args),
        cmd_ids::AUTOMATION_LANE_CREATE => automation::handle_automation_lane_create(project, args),
        cmd_ids::AUTOMATION_LANE_DELETE => automation::handle_automation_lane_delete(project, args),
        cmd_ids::AUTOMATION_LANE_SET_ENABLED => {
            automation::handle_automation_lane_set_enabled(project, args)
        },
        cmd_ids::AUTOMATION_POINT_ADD => automation::handle_automation_point_add(project, args),
        cmd_ids::AUTOMATION_POINT_UPDATE => {
            automation::handle_automation_point_update(project, args)
        },
        cmd_ids::AUTOMATION_POINT_DELETE => {
            automation::handle_automation_point_delete(project, args)
        },
        other => Err(CommandError::UnknownCommand(other.to_owned())),
    }
}

/// 处理 `system.describe`：按前缀或精确标识检索命令，默认返回省 token 的紧凑条目。
pub(crate) fn handle_system_describe(raw: Value) -> Result<Value, CommandError> {
    let args: SystemDescribeArgs = parse_args(raw)?;
    let matched: Vec<&'static CommandSpec> = if let Some(target_id) = &args.id {
        let Some(spec) = find_command(target_id).or_else(|| find_by_mcp_name(target_id)) else {
            return Err(CommandError::NotFound(format!("未找到命令 `{target_id}`")));
        };
        vec![spec]
    } else {
        registry()
            .iter()
            .filter(|spec| {
                args.prefix
                    .as_deref()
                    .is_none_or(|prefix| spec.id.starts_with(prefix))
            })
            .collect()
    };

    let total = matched.len();
    let (start, end, limit) = paginate_bounds(
        total,
        args.offset,
        args.limit,
        DEFAULT_SYSTEM_LIMIT,
        MAX_SYSTEM_LIMIT,
    )?;

    let mut commands = Vec::with_capacity(end - start);
    for spec in &matched[start..end] {
        commands.push(serialize_command_spec(spec, args.include_schema)?);
    }

    Ok(json!({
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "include_schema": args.include_schema,
        "commands": commands,
    }))
}

fn serialize_command_spec(spec: &CommandSpec, include_schema: bool) -> Result<Value, CommandError> {
    let mut obj = Map::new();
    obj.insert("id".to_owned(), Value::String(spec.id.to_owned()));
    obj.insert(
        "mcp_name".to_owned(),
        Value::String(spec.mcp_name.to_owned()),
    );
    obj.insert("summary".to_owned(), Value::String(spec.summary.to_owned()));
    obj.insert("route".to_owned(), to_json(&spec.route)?);
    obj.insert("undo".to_owned(), to_json(&spec.undo)?);
    if include_schema {
        obj.insert("args_schema".to_owned(), to_json(&spec.args_schema())?);
    }
    Ok(Value::Object(obj))
}

/// 处理 `system.node_types`：按分类或精确类型 ID 内省统一节点原语目录。
pub(crate) fn handle_system_node_types(raw: Value) -> Result<Value, CommandError> {
    let args: SystemNodeTypesArgs = parse_args(raw)?;
    let matched: Vec<&'static NodeTypeSpec> = if let Some(type_id) = &args.type_id {
        let Some(spec) = find_node_type(type_id) else {
            return Err(CommandError::NotFound(format!(
                "未找到节点类型 `{type_id}`"
            )));
        };
        vec![spec]
    } else {
        all_node_types()
            .iter()
            .filter(|spec| args.category.is_none_or(|cat| spec.category == cat))
            .collect()
    };

    let total = matched.len();
    let (start, end, limit) = paginate_bounds(
        total,
        args.offset,
        args.limit,
        DEFAULT_SYSTEM_LIMIT,
        MAX_SYSTEM_LIMIT,
    )?;

    let mut items = Vec::with_capacity(end - start);
    for spec in &matched[start..end] {
        if args.include_ports {
            items.push(to_json(&spec.to_info())?);
        } else {
            items.push(json!({
                "id": spec.id,
                "name": spec.name,
                "category": spec.category,
                "input_count": spec.inputs.len(),
                "output_count": spec.outputs.len(),
            }));
        }
    }

    Ok(json!({
        "total": total,
        "offset": args.offset,
        "limit": limit,
        "node_types": items,
    }))
}

/// 处理 `system.project_schema`：返回 `Project` 根工程文档的 JSON Schema。
pub(crate) fn handle_system_project_schema(raw: Value) -> Result<Value, CommandError> {
    let _: EmptyArgs = parse_args(raw)?;
    to_json(&project_json_schema())
}
