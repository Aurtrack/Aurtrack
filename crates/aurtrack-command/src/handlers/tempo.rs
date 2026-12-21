use aurtrack_core::{TempoEventId, TimeSigEventId, TimeSignature};
use aurtrack_doc::{Project, TempoEvent, TimeSignatureEvent};
use serde_json::{Value, json};

use crate::args::{TempoCreateArgs, TempoDeleteArgs, TempoUpdateArgs, TimeSigSetArgs};
use crate::error::CommandError;

use super::parse_args;

/// 处理 `tempo.create`：在指定音乐刻新建工程速度变更事件并按时间刻排序。
pub(crate) fn handle_tempo_create(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TempoCreateArgs = parse_args(raw)?;
    let event_id = match args.id {
        Some(explicit) => TempoEventId::new(explicit.as_str())?,
        None => TempoEventId::generate(),
    };
    let curve = args.curve.unwrap_or_default();
    let event = TempoEvent::new(event_id, args.tick, args.bpm).with_curve(curve);

    let response = json!({
        "event_id": event.id,
        "tick": event.tick,
        "bpm": event.bpm,
        "curve": event.curve,
    });
    project.tempo_events.push(event);
    project.sort_tempo_events();
    Ok(response)
}

/// 处理 `tempo.update`：更新指定速度事件的时间刻、速度或过渡曲线并重新排序。
pub(crate) fn handle_tempo_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TempoUpdateArgs = parse_args(raw)?;
    let Some(event) = project.find_tempo_event_mut(&args.event_id) else {
        return Err(CommandError::NotFound(format!(
            "速度事件 `{}` 不存在",
            args.event_id
        )));
    };

    if let Some(tick) = args.tick {
        event.tick = tick;
    }
    if let Some(bpm) = args.bpm {
        event.bpm = bpm;
    }
    if let Some(curve) = args.curve {
        event.curve = curve;
    }

    let response = json!({
        "event_id": event.id,
        "tick": event.tick,
        "bpm": event.bpm,
        "curve": event.curve,
    });
    project.sort_tempo_events();
    Ok(response)
}

/// 处理 `tempo.delete`：按 ID 删除指定的速度变更事件。
pub(crate) fn handle_tempo_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TempoDeleteArgs = parse_args(raw)?;
    let Some(pos) = project
        .tempo_events
        .iter()
        .position(|event| event.id == args.event_id)
    else {
        return Err(CommandError::NotFound(format!(
            "速度事件 `{}` 不存在",
            args.event_id
        )));
    };
    project.tempo_events.remove(pos);

    Ok(json!({
        "deleted_event_id": args.event_id,
    }))
}

/// 处理 `timesig.set`：在指定音乐刻新增、原地更新或移除拍号变更事件。
pub(crate) fn handle_timesig_set(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: TimeSigSetArgs = parse_args(raw)?;
    if args.remove {
        let pos = if let Some(target_id) = &args.id {
            project
                .time_sig_events
                .iter()
                .position(|event| event.id == *target_id)
                .ok_or_else(|| CommandError::NotFound(format!("拍号事件 `{target_id}` 不存在")))?
        } else {
            project
                .time_sig_events
                .iter()
                .position(|event| event.tick == args.tick)
                .ok_or_else(|| {
                    CommandError::NotFound(format!(
                        "时间刻 {} 处不存在拍号事件",
                        args.tick.as_i64()
                    ))
                })?
        };
        let removed = project.time_sig_events.remove(pos);
        return Ok(json!({
            "removed": true,
            "tick": removed.tick,
        }));
    }

    let (Some(numerator), Some(denominator)) = (args.numerator, args.denominator) else {
        return Err(CommandError::InvalidArgs(
            "设置拍号事件时必须同时提供 numerator 与 denominator".to_owned(),
        ));
    };
    let signature = TimeSignature::new(numerator, denominator)?;
    let explicit_id = args
        .id
        .map(|explicit| TimeSigEventId::new(explicit.as_str()))
        .transpose()?;

    let existing_pos = explicit_id
        .as_ref()
        .and_then(|id| project.time_sig_events.iter().position(|ev| ev.id == *id))
        .or_else(|| {
            project
                .time_sig_events
                .iter()
                .position(|ev| ev.tick == args.tick)
        });

    let event_id = if let Some(pos) = existing_pos {
        let event = &mut project.time_sig_events[pos];
        event.tick = args.tick;
        event.signature = signature;
        event.id.clone()
    } else {
        let id = explicit_id.unwrap_or_else(TimeSigEventId::generate);
        project
            .time_sig_events
            .push(TimeSignatureEvent::new(id.clone(), args.tick, signature));
        id
    };
    project.sort_time_sig_events();

    Ok(json!({
        "event_id": event_id,
        "tick": args.tick,
        "numerator": signature.numerator,
        "denominator": signature.denominator,
    }))
}
