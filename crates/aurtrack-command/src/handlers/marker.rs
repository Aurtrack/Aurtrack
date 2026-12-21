use aurtrack_core::{MarkerId, Tick};
use aurtrack_doc::{Marker, Project};
use serde_json::{Value, json};

use crate::args::{MarkerCreateArgs, MarkerDeleteArgs, MarkerUpdateArgs};
use crate::error::CommandError;

use super::{ensure_non_empty_name, parse_args};

/// 处理 `marker.create`：在指定音乐刻新建工程时间线段落标记并保持有序。
pub(crate) fn handle_marker_create(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: MarkerCreateArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "段落标记名称")?;
    ensure_non_negative_tick(args.tick)?;

    let marker_id = match args.id {
        Some(explicit) => MarkerId::new(explicit.as_str())?,
        None => MarkerId::generate(),
    };
    if project.find_marker(&marker_id).is_some() {
        return Err(CommandError::ValidationFailed(format!(
            "段落标记标识 `{marker_id}` 已存在"
        )));
    }
    let color = args
        .color
        .as_deref()
        .map(validate_marker_color)
        .transpose()?;

    let mut marker = Marker::new(marker_id, args.name, args.tick);
    if let Some(tag) = color {
        marker = marker.with_color(tag);
    }

    let response = json!({
        "marker_id": marker.id,
        "name": marker.name,
        "tick": marker.tick,
        "color": marker.color,
    });
    project.markers.push(marker);
    project.sort_markers();
    Ok(response)
}

/// 处理 `marker.update`：更新段落标记的名称、时间刻或语义标签色并重新排序。
pub(crate) fn handle_marker_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: MarkerUpdateArgs = parse_args(raw)?;
    if args.clear_color == Some(true) && args.color.is_some() {
        return Err(CommandError::InvalidArgs(
            "请勿同时传入 color 与 clear_color: true".to_owned(),
        ));
    }
    if let Some(name) = &args.name {
        ensure_non_empty_name(name, "段落标记名称")?;
    }
    if let Some(tick) = args.tick {
        ensure_non_negative_tick(tick)?;
    }
    let validated_color = args
        .color
        .as_deref()
        .map(validate_marker_color)
        .transpose()?;

    let Some(marker) = project.find_marker_mut(&args.marker_id) else {
        return Err(marker_not_found(&args.marker_id));
    };

    if let Some(name) = args.name {
        marker.name = name;
    }
    if let Some(tick) = args.tick {
        marker.tick = tick;
    }
    if args.clear_color == Some(true) {
        marker.color = None;
    } else if let Some(tag) = validated_color {
        marker.color = Some(tag);
    }

    let response = json!({
        "marker_id": marker.id,
        "name": marker.name,
        "tick": marker.tick,
        "color": marker.color,
    });
    project.sort_markers();
    Ok(response)
}

/// 处理 `marker.delete`：按 ID 删除工程时间线段落标记。
pub(crate) fn handle_marker_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: MarkerDeleteArgs = parse_args(raw)?;
    let Some(pos) = project
        .markers
        .iter()
        .position(|marker| marker.id == args.marker_id)
    else {
        return Err(marker_not_found(&args.marker_id));
    };
    project.markers.remove(pos);

    Ok(json!({
        "marker_id": args.marker_id,
        "deleted": true,
    }))
}

fn ensure_non_negative_tick(tick: Tick) -> Result<(), CommandError> {
    if tick < Tick::ZERO {
        return Err(CommandError::ValidationFailed(format!(
            "段落标记时间刻不能为负数：{}",
            tick.as_i64()
        )));
    }
    Ok(())
}

fn validate_marker_color(raw: &str) -> Result<String, CommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 32
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err(CommandError::ValidationFailed(format!(
            "段落标记语义标签色 `{raw}` 非法（仅允许 1..=32 位 ASCII 字母、数字、`-` 或 `_`）"
        )));
    }
    Ok(trimmed.to_owned())
}

fn marker_not_found(marker_id: &MarkerId) -> CommandError {
    CommandError::NotFound(format!("段落标记 `{marker_id}` 不存在"))
}
