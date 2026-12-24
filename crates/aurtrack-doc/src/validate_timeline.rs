use std::collections::BTreeSet;

use aurtrack_core::{MarkerId, Tempo, TempoEventId, Tick, TimeSigEventId, TimeSignature};

use crate::error::DocError;
use crate::model::Project;

/// 校验工程中的速度事件与拍号事件：全局 ID 唯一、时间刻非负且同类型事件刻不重叠、数值合法。
pub(crate) fn validate_tempo_and_time_sig_events(project: &Project) -> Result<(), DocError> {
    validate_tempo_events(project)?;
    validate_time_sig_events(project)
}

fn validate_tempo_events(project: &Project) -> Result<(), DocError> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_ticks = BTreeSet::new();
    for event in &project.tempo_events {
        TempoEventId::new(event.id.as_str())?;
        if !seen_ids.insert(event.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "tempo_event",
                id: event.id.to_string(),
            });
        }
        Tempo::new(event.bpm.as_f64())?;
        if event.tick < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "速度事件 `{}` 的时间刻不能为负数：{}",
                event.id,
                event.tick.as_i64()
            )));
        }
        if !seen_ticks.insert(event.tick) {
            return Err(DocError::Validation(format!(
                "速度事件 `{}` 与其他速度事件在时间刻 {} 处发生重叠",
                event.id,
                event.tick.as_i64()
            )));
        }
    }
    Ok(())
}

fn validate_time_sig_events(project: &Project) -> Result<(), DocError> {
    let mut seen_ids = BTreeSet::new();
    let mut seen_ticks = BTreeSet::new();
    for event in &project.time_sig_events {
        TimeSigEventId::new(event.id.as_str())?;
        if !seen_ids.insert(event.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "time_sig_event",
                id: event.id.to_string(),
            });
        }
        TimeSignature::new(event.signature.numerator, event.signature.denominator)?;
        if event.tick < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "拍号事件 `{}` 的时间刻不能为负数：{}",
                event.id,
                event.tick.as_i64()
            )));
        }
        if !seen_ticks.insert(event.tick) {
            return Err(DocError::Validation(format!(
                "拍号事件 `{}` 与其他拍号事件在时间刻 {} 处发生重叠",
                event.id,
                event.tick.as_i64()
            )));
        }
    }
    Ok(())
}

/// 校验实体可选语义色标签：若提供则须为非空、长度不超过 32 且仅含 ASCII 字母、数字、`-` 或 `_` 的色名。
pub(crate) fn validate_optional_color(color: Option<&str>, context: &str) -> Result<(), DocError> {
    if let Some(color) = color {
        let trimmed = color.trim();
        if trimmed.is_empty()
            || trimmed.len() > 32
            || !trimmed
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        {
            return Err(DocError::Validation(format!(
                "{context} 的标签色名 `{color}` 非法"
            )));
        }
    }
    Ok(())
}

/// 校验工程时间线段落标记：ID 唯一、名称非空白、时间刻非负、可选色名合法。
pub(crate) fn validate_markers(project: &Project) -> Result<(), DocError> {
    let mut marker_ids = BTreeSet::new();
    for marker in &project.markers {
        MarkerId::new(marker.id.as_str())?;
        if !marker_ids.insert(marker.id.clone()) {
            return Err(DocError::Validation(format!(
                "段落标记标识重复：{}",
                marker.id
            )));
        }
        if marker.name.trim().is_empty() {
            return Err(DocError::Validation(format!(
                "段落标记 `{}` 的名称不能为空白字符串",
                marker.id
            )));
        }
        if marker.tick < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "段落标记 `{}` 的时间刻不能为负数：{}",
                marker.id,
                marker.tick.as_i64()
            )));
        }
        validate_optional_color(
            marker.color.as_deref(),
            &format!("段落标记 `{}`", marker.id),
        )?;
    }
    Ok(())
}
