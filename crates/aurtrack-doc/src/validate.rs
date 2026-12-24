use std::collections::BTreeSet;
use std::path::PathBuf;

use aurtrack_core::{
    AssetId, BusId, ClipId, Gain, MidiExpressionId, MidiPitch, NodeId, NoteId, SampleRate, Tempo,
    Tick, TimeSignature, TrackId,
};
use aurtrack_graph::validate_group_library;

use crate::error::DocError;
use crate::mixer::{MixerChannel, master_bus_id};
use crate::model::{PROJECT_FORMAT_VERSION, Project};
use crate::store::sanitize_relative_path;
use crate::track::{
    Clip, ClipContent, DeviceSlot, MediaAsset, MidiExpressionKind, MidiExpressionPoint, Note,
    Track, TrackKind,
};
use crate::validate_automation::validate_automation;
use crate::validate_routing::validate_routing_and_sidechain;
use crate::validate_timeline::{
    validate_markers, validate_optional_color, validate_tempo_and_time_sig_events,
};

/// 对工程文档执行完整静态校验：版本、时间与循环、全局 ID 唯一性、引用完整性、路由/侧链 DAG、速度/拍号与节点组库。
pub fn validate_project(project: &Project) -> Result<(), DocError> {
    validate_header_and_loop(project)?;
    validate_assets(project)?;
    validate_group_library(&project.groups)?;

    let mut bus_ids = BTreeSet::new();
    // 预置约定的主总线标识，保证轨道默认输出到 `"bus-master"` 始终合法，同时防止自定义总线占用该保留标识。
    bus_ids.insert(master_bus_id());

    let mut node_ids = BTreeSet::new();
    validate_master_devices(project, &mut node_ids)?;
    validate_buses(project, &mut bus_ids, &mut node_ids)?;
    let track_ids = validate_tracks(project, &bus_ids, &mut node_ids)?;
    validate_routing_and_sidechain(project, &track_ids, &bus_ids)?;
    validate_tempo_and_time_sig_events(project)?;
    validate_automation(project)?;
    validate_markers(project)?;
    Ok(())
}

fn validate_header_and_loop(project: &Project) -> Result<(), DocError> {
    if project.format_version != PROJECT_FORMAT_VERSION {
        return Err(DocError::UnsupportedFormatVersion {
            found: project.format_version,
            supported: PROJECT_FORMAT_VERSION,
        });
    }

    SampleRate::new(project.sample_rate.as_u32())?;
    Tempo::new(project.tempo.as_f64())?;
    // 必须在调用 `total_ticks()` 前校验拍号，防止损坏 JSON 中的 `denominator = 0` 触发除零。
    TimeSignature::new(
        project.time_signature.numerator,
        project.time_signature.denominator,
    )?;

    if project.length_bars < 1 {
        return Err(DocError::Validation(
            "工程小节数 length_bars 必须大于或等于 1".to_owned(),
        ));
    }

    if project.loop_start < Tick::ZERO {
        return Err(DocError::Validation(format!(
            "循环起始刻不能为负数：{}",
            project.loop_start.as_i64()
        )));
    }
    if project.loop_end <= project.loop_start {
        return Err(DocError::Validation(format!(
            "循环结束刻（{}）必须严格大于起始刻（{}）",
            project.loop_end.as_i64(),
            project.loop_start.as_i64()
        )));
    }
    if project.loop_enabled && project.loop_end > project.total_ticks() {
        return Err(DocError::Validation(format!(
            "已启用的循环结束刻（{}）超出工程总长度（{}）",
            project.loop_end.as_i64(),
            project.total_ticks().as_i64()
        )));
    }

    validate_mixer_channel(project.master, "主总线")
}

fn validate_mixer_channel(channel: MixerChannel, context: &str) -> Result<(), DocError> {
    validate_gain(channel.gain, context)?;
    let pan = channel.pan.as_f32();
    if !pan.is_finite() || !(-1.0..=1.0).contains(&pan) {
        return Err(DocError::Validation(format!(
            "{context} 的声像数值非法：{pan}（须落在 [-1.0, 1.0] 之间）"
        )));
    }
    Ok(())
}

fn validate_gain(gain: Gain, context: &str) -> Result<(), DocError> {
    let linear = gain.linear();
    if !linear.is_finite() || !(0.0..=Gain::MAX_LINEAR).contains(&linear) {
        return Err(DocError::Validation(format!(
            "{context} 的线性增益非法：{linear}（须落在 [0.0, {}] 之间）",
            Gain::MAX_LINEAR
        )));
    }
    Ok(())
}

fn validate_assets(project: &Project) -> Result<(), DocError> {
    for (key, asset) in &project.assets {
        validate_media_asset(key, asset)?;
    }
    Ok(())
}

/// 校验单个媒体素材记录的标识一致性、音频元数据与相对路径安全性，返回规整后的相对路径。
pub(crate) fn validate_media_asset(key: &AssetId, asset: &MediaAsset) -> Result<PathBuf, DocError> {
    AssetId::new(asset.id.as_str())?;
    if key != &asset.id {
        return Err(DocError::Validation(format!(
            "媒体素材表键 `{key}` 与素材自身标识 `{}` 不一致",
            asset.id
        )));
    }
    SampleRate::new(asset.sample_rate.as_u32())?;
    if asset.channels == 0 {
        return Err(DocError::Validation(format!(
            "媒体素材 `{}` 的声道数必须大于 0",
            asset.id
        )));
    }
    if asset.blake3.trim().is_empty() {
        return Err(DocError::Validation(format!(
            "媒体素材 `{}` 缺少 blake3 哈希摘要",
            asset.id
        )));
    }
    sanitize_relative_path(&asset.relative_path)
}

fn validate_master_devices(
    project: &Project,
    node_ids: &mut BTreeSet<NodeId>,
) -> Result<(), DocError> {
    for device in &project.master_devices {
        validate_device_slot(device, project, node_ids)?;
    }
    Ok(())
}

fn validate_buses(
    project: &Project,
    bus_ids: &mut BTreeSet<BusId>,
    node_ids: &mut BTreeSet<NodeId>,
) -> Result<(), DocError> {
    for bus in &project.buses {
        BusId::new(bus.id.as_str())?;
        if !bus_ids.insert(bus.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "bus",
                id: bus.id.to_string(),
            });
        }
        validate_optional_color(bus.color.as_deref(), &format!("总线 `{}`", bus.id))?;
        validate_mixer_channel(bus.mixer, &format!("总线 {}", bus.id))?;
        for device in &bus.devices {
            validate_device_slot(device, project, node_ids)?;
        }
    }
    for bus in &project.buses {
        if !bus_ids.contains(&bus.output_bus) {
            return Err(DocError::MissingReference {
                kind: "bus",
                id: bus.output_bus.to_string(),
            });
        }
        for send in &bus.sends {
            if !bus_ids.contains(&send.target) {
                return Err(DocError::MissingReference {
                    kind: "bus",
                    id: send.target.to_string(),
                });
            }
            validate_gain(
                send.gain,
                &format!("总线 {} 发送至总线 {}", bus.id, send.target),
            )?;
        }
    }
    Ok(())
}

fn validate_tracks(
    project: &Project,
    bus_ids: &BTreeSet<BusId>,
    node_ids: &mut BTreeSet<NodeId>,
) -> Result<BTreeSet<TrackId>, DocError> {
    let mut track_ids = BTreeSet::new();
    let mut clip_ids = BTreeSet::new();
    let mut note_ids = BTreeSet::new();
    let mut midi_expr_ids = BTreeSet::new();

    for track in &project.tracks {
        TrackId::new(track.id.as_str())?;
        if !track_ids.insert(track.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "track",
                id: track.id.to_string(),
            });
        }
        validate_optional_color(track.color.as_deref(), &format!("轨道 `{}`", track.id))?;
        validate_mixer_channel(track.mixer, &format!("轨道 {}", track.id))?;

        if !bus_ids.contains(&track.output_bus) {
            return Err(DocError::MissingReference {
                kind: "bus",
                id: track.output_bus.to_string(),
            });
        }
        for send in &track.sends {
            if !bus_ids.contains(&send.target) {
                return Err(DocError::MissingReference {
                    kind: "bus",
                    id: send.target.to_string(),
                });
            }
            validate_gain(
                send.gain,
                &format!("轨道 {} 发送至总线 {}", track.id, send.target),
            )?;
        }
        for device in &track.devices {
            validate_device_slot(device, project, node_ids)?;
        }
        validate_clips(
            track,
            project,
            &mut clip_ids,
            &mut note_ids,
            &mut midi_expr_ids,
        )?;
        validate_track_freeze(track, project)?;
    }
    Ok(track_ids)
}

fn validate_track_freeze(track: &Track, project: &Project) -> Result<(), DocError> {
    let Some(freeze) = &track.freeze else {
        return Ok(());
    };
    if !project.assets.contains_key(&freeze.asset_id) {
        return Err(DocError::MissingReference {
            kind: "asset",
            id: freeze.asset_id.to_string(),
        });
    }
    if freeze.frames == 0 {
        return Err(DocError::Validation(format!(
            "冻结轨道 `{}` 的渲染帧数 frames 必须大于 0",
            track.id
        )));
    }
    SampleRate::new(freeze.sample_rate.as_u32())?;
    Ok(())
}

fn validate_clips(
    track: &Track,
    project: &Project,
    clip_ids: &mut BTreeSet<ClipId>,
    note_ids: &mut BTreeSet<NoteId>,
    midi_expr_ids: &mut BTreeSet<MidiExpressionId>,
) -> Result<(), DocError> {
    for clip in &track.clips {
        ClipId::new(clip.id.as_str())?;
        if !clip_ids.insert(clip.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "clip",
                id: clip.id.to_string(),
            });
        }
        if clip.start < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "片段 `{}` 的起始刻不能为负数：{}",
                clip.id,
                clip.start.as_i64()
            )));
        }
        if clip.duration <= Tick::ZERO {
            return Err(DocError::Validation(format!(
                "片段 `{}` 的时长必须大于 0：{}",
                clip.id,
                clip.duration.as_i64()
            )));
        }
        if let Some(loop_length) = clip.loop_length
            && loop_length <= Tick::ZERO
        {
            return Err(DocError::Validation(format!(
                "片段 `{}` 的循环周期长度 loop_length 必须大于 0：{}",
                clip.id,
                loop_length.as_i64()
            )));
        }

        validate_clip_content(track, clip, project, note_ids, midi_expr_ids)?;
    }
    Ok(())
}

fn validate_clip_content(
    track: &Track,
    clip: &Clip,
    project: &Project,
    note_ids: &mut BTreeSet<NoteId>,
    midi_expr_ids: &mut BTreeSet<MidiExpressionId>,
) -> Result<(), DocError> {
    match (track.kind, &clip.content) {
        (TrackKind::Midi, ClipContent::Midi { notes, cc_events }) => {
            validate_notes(notes, note_ids)?;
            validate_midi_expression_points(cc_events, midi_expr_ids)?;
        },
        (
            TrackKind::Audio,
            ClipContent::Audio {
                asset_id,
                source_offset_frames,
                gain,
                playback_rate,
                pitch_semitones,
                ..
            },
        ) => {
            let Some(asset) = project.assets.get(asset_id) else {
                return Err(DocError::MissingReference {
                    kind: "asset",
                    id: asset_id.to_string(),
                });
            };
            if *source_offset_frames > asset.frames {
                return Err(DocError::Validation(format!(
                    "音频片段 `{}` 的源偏移帧（{source_offset_frames}）超出素材长度（{}）",
                    clip.id, asset.frames
                )));
            }
            validate_gain(*gain, &format!("音频片段 {}", clip.id))?;
            if !playback_rate.is_finite()
                || !(ClipContent::MIN_PLAYBACK_RATE..=ClipContent::MAX_PLAYBACK_RATE)
                    .contains(playback_rate)
            {
                return Err(DocError::Validation(format!(
                    "音频片段 `{}` 的播放倍速非法：{playback_rate}（须落在 [{}, {}] 之间）",
                    clip.id,
                    ClipContent::MIN_PLAYBACK_RATE,
                    ClipContent::MAX_PLAYBACK_RATE
                )));
            }
            if !pitch_semitones.is_finite()
                || !(ClipContent::MIN_PITCH_SEMITONES..=ClipContent::MAX_PITCH_SEMITONES)
                    .contains(pitch_semitones)
            {
                return Err(DocError::Validation(format!(
                    "音频片段 `{}` 的移调半音数非法：{pitch_semitones}（须落在 [{}, {}] 之间）",
                    clip.id,
                    ClipContent::MIN_PITCH_SEMITONES,
                    ClipContent::MAX_PITCH_SEMITONES
                )));
            }
        },
        (TrackKind::Midi, ClipContent::Audio { .. }) => {
            return Err(DocError::Validation(format!(
                "MIDI 轨道 `{}` 不允许包含音频片段 `{}`",
                track.id, clip.id
            )));
        },
        (TrackKind::Audio, ClipContent::Midi { .. }) => {
            return Err(DocError::Validation(format!(
                "音频轨道 `{}` 不允许包含 MIDI 片段 `{}`",
                track.id, clip.id
            )));
        },
    }
    Ok(())
}

fn validate_notes(notes: &[Note], note_ids: &mut BTreeSet<NoteId>) -> Result<(), DocError> {
    for note in notes {
        NoteId::new(note.id.as_str())?;
        if !note_ids.insert(note.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "note",
                id: note.id.to_string(),
            });
        }
        MidiPitch::new(note.pitch.as_u8())?;
        if note.start < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "音符 `{}` 的起始刻不能为负数：{}",
                note.id,
                note.start.as_i64()
            )));
        }
        if note.duration <= Tick::ZERO {
            return Err(DocError::Validation(format!(
                "音符 `{}` 的时长必须大于 0：{}",
                note.id,
                note.duration.as_i64()
            )));
        }
        let velocity = note.velocity.as_f32();
        if !velocity.is_finite() || !(0.0..=1.0).contains(&velocity) {
            return Err(DocError::Validation(format!(
                "音符 `{}` 的力度值非法：{velocity}（须落在 [0.0, 1.0] 之间）",
                note.id
            )));
        }
    }
    Ok(())
}

fn validate_midi_expression_points(
    events: &[MidiExpressionPoint],
    midi_expr_ids: &mut BTreeSet<MidiExpressionId>,
) -> Result<(), DocError> {
    for point in events {
        MidiExpressionId::new(point.id.as_str())?;
        if !midi_expr_ids.insert(point.id.clone()) {
            return Err(DocError::DuplicateId {
                kind: "midi_expression",
                id: point.id.to_string(),
            });
        }
        if point.tick < Tick::ZERO {
            return Err(DocError::Validation(format!(
                "MIDI 表情事件 `{}` 的时间刻不能为负数：{}",
                point.id,
                point.tick.as_i64()
            )));
        }
        if !point.value.is_finite() {
            return Err(DocError::Validation(format!(
                "MIDI 表情事件 `{}` 的数值不是有限数：{}",
                point.id, point.value
            )));
        }
        match point.kind {
            MidiExpressionKind::Cc { controller } => {
                if controller > MidiExpressionKind::MAX_CC_CONTROLLER {
                    return Err(DocError::Validation(format!(
                        "MIDI CC 表情事件 `{}` 的控制器编号非法：{controller}（须落在 [0, {}] 之间）",
                        point.id,
                        MidiExpressionKind::MAX_CC_CONTROLLER
                    )));
                }
                if !(0.0..=1.0).contains(&point.value) {
                    return Err(DocError::Validation(format!(
                        "MIDI CC 表情事件 `{}` 的归一化数值非法：{}（须落在 [0.0, 1.0] 之间）",
                        point.id, point.value
                    )));
                }
            },
            MidiExpressionKind::PitchBend => {
                if !(-1.0..=1.0).contains(&point.value) {
                    return Err(DocError::Validation(format!(
                        "MIDI 弯音表情事件 `{}` 的归一化数值非法：{}（须落在 [-1.0, 1.0] 之间）",
                        point.id, point.value
                    )));
                }
            },
        }
    }
    Ok(())
}

fn validate_device_slot(
    device: &DeviceSlot,
    project: &Project,
    node_ids: &mut BTreeSet<NodeId>,
) -> Result<(), DocError> {
    let device_id = device.id();
    NodeId::new(device_id.as_str())?;
    if !node_ids.insert(device_id.clone()) {
        return Err(DocError::DuplicateId {
            kind: "node",
            id: device_id.to_string(),
        });
    }

    match device {
        DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            asset_ref,
            polyphony,
            ..
        } => {
            let Some(group) = project.groups.get(group_id) else {
                return Err(DocError::MissingReference {
                    kind: "group",
                    id: group_id.to_string(),
                });
            };
            if group.is_instrument && *polyphony == 0 {
                return Err(DocError::Validation(format!(
                    "乐器节点组设备 `{id}` 的复音数 polyphony 必须大于 0"
                )));
            }
            if let Some(asset_id) = asset_ref
                && !project.assets.contains_key(asset_id)
            {
                return Err(DocError::MissingReference {
                    kind: "asset",
                    id: asset_id.to_string(),
                });
            }
            for (param, &value) in params {
                if !value.is_finite() {
                    return Err(DocError::Validation(format!(
                        "设备 `{id}` 的参数 `{param}` 不是有限数：{value}"
                    )));
                }
                if let Some(socket) = group.interface.find_input(param) {
                    let below = socket.min.is_some_and(|lo| value < lo);
                    let above = socket.max.is_some_and(|hi| value > hi);
                    if below || above {
                        return Err(DocError::Validation(format!(
                            "设备 `{id}` 的参数 `{param}` 数值 {value} 超出节点组接口声明范围"
                        )));
                    }
                }
            }
        },
        DeviceSlot::ClapPlugin {
            id,
            plugin_id,
            plugin_path,
            params,
            ..
        } => {
            if plugin_id.trim().is_empty() {
                return Err(DocError::Validation(format!(
                    "CLAP 插件设备 `{id}` 缺少有效的 plugin_id"
                )));
            }
            if plugin_path.trim().is_empty() {
                return Err(DocError::Validation(format!(
                    "CLAP 插件设备 `{id}` 缺少有效的 plugin_path"
                )));
            }
            for (&param_id, &value) in params {
                if !value.is_finite() {
                    return Err(DocError::Validation(format!(
                        "CLAP 插件设备 `{id}` 的参数 `{param_id}` 不是有限数：{value}"
                    )));
                }
            }
        },
    }
    Ok(())
}
