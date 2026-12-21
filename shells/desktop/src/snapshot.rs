//! 纯函数快照映射层：将核心文档、历史栈、波形瓦片与设备元数据转换为前端 Specta DTO。

use aurtrack_command::HistoryStatus;
use aurtrack_core::{NodeId, ParameterDescriptor, ParameterUnit};
use aurtrack_doc::{
    Bus, BusSend, Clip, ClipContent, DeviceSlot, MASTER_BUS_ID, MediaAsset, MixerChannel, Note,
    Project, Track, TrackKind,
};
use aurtrack_graph::{
    NodeGroup, PRESET_DRUM_KICK, PRESET_FX_CHORUS, PRESET_FX_COMPRESSOR, PRESET_FX_DELAY,
    PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_LOWPASS, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC, PRESET_SYNTH_FM,
    PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, SocketType, builtin_groups,
};
use aurtrack_host::PluginKind;
use aurtrack_io::OutputDeviceInfo;
use aurtrack_runtime::WaveformTile;

use crate::dto::{
    AssetDto, AudioDeviceDto, BusDto, BusSendDto, ClipDto, DeviceParamDto, DeviceParamOverrideDto,
    DeviceSlotDto, GroupSummaryDto, HistoryStatusDto, MarkerDto, MixerDto, NoteDto,
    PresetSummaryDto, ProjectSnapshotDto, TrackDto, WaveformTileDto,
};

use crate::snapshot_automation::automation_lanes_to_dto;

/// 将纯数据工程文档映射为桌面端只读快照 DTO（不查询运行时 CLAP GUI 状态，统一置为 `false`）。
pub fn project_to_dto(project: &Project, project_id: &str) -> ProjectSnapshotDto {
    project_to_dto_with_gui_state(project, project_id, &|_| (false, false))
}

/// 结合运行时 CLAP 插件 `(has_gui, gui_open)` 状态查询回调，将工程文档映射为桌面端只读快照 DTO。
pub fn project_to_dto_with_gui_state(
    project: &Project,
    project_id: &str,
    gui_state: &impl Fn(&NodeId) -> (bool, bool),
) -> ProjectSnapshotDto {
    let master_devices = project
        .master_devices
        .iter()
        .map(|slot| device_slot_to_dto(slot, project, gui_state))
        .collect();
    let buses = project
        .buses
        .iter()
        .map(|bus| bus_to_dto(bus, project, gui_state))
        .collect();
    let tracks = project
        .tracks
        .iter()
        .map(|track| track_to_dto(track, project, gui_state))
        .collect();
    let assets = project.assets.values().map(asset_to_dto).collect();
    let groups = project.groups.values().map(group_summary_to_dto).collect();

    let markers = project
        .markers
        .iter()
        .map(|marker| MarkerDto {
            id: marker.id.as_str().to_owned(),
            name: marker.name.clone(),
            tick: marker.tick.as_i64() as f64,
            color: marker.color.clone(),
        })
        .collect();

    ProjectSnapshotDto {
        id: project_id.to_owned(),
        name: project.name.clone(),
        sample_rate: project.sample_rate.as_u32(),
        tempo_bpm: project.tempo.as_f64(),
        time_sig_num: u32::from(project.time_signature.numerator),
        time_sig_den: u32::from(project.time_signature.denominator),
        length_ticks: project.total_ticks().as_i64() as f64,
        loop_enabled: project.loop_enabled,
        loop_start_tick: project.loop_start.as_i64() as f64,
        loop_end_tick: project.loop_end.as_i64() as f64,
        master: mixer_to_dto(&project.master),
        master_devices,
        buses,
        tracks,
        assets,
        groups,
        automation: automation_lanes_to_dto(project),
        markers,
    }
}

/// 将命令会话的撤销/重做栈状态映射为前端 DTO。
pub fn history_to_dto(status: &HistoryStatus) -> HistoryStatusDto {
    HistoryStatusDto {
        undo_depth: status.undo_depth as u32,
        redo_depth: status.redo_depth as u32,
        can_undo: status.can_undo,
        can_redo: status.can_redo,
        last_undo_label: status.last_undo_label.clone(),
        last_redo_label: status.last_redo_label.clone(),
    }
}

/// 返回全部内置透明乐器与效果器预设目录（乐器在前、效果器在后）。
pub fn built_in_preset_summaries() -> Vec<PresetSummaryDto> {
    let groups = builtin_groups();
    let ordered_ids = [
        PRESET_PIANO_TRANSPARENT,
        PRESET_SYNTH_BASIC,
        PRESET_SYNTH_FM,
        PRESET_SYNTH_LEAD,
        PRESET_SYNTH_PAD,
        PRESET_DRUM_KICK,
        PRESET_SAMPLER_BASIC,
        PRESET_FX_EQ3,
        PRESET_FX_COMPRESSOR,
        PRESET_FX_SATURATOR,
        PRESET_FX_LOWPASS,
        PRESET_FX_DELAY,
        PRESET_FX_REVERB,
        PRESET_FX_CHORUS,
        PRESET_FX_GAIN,
    ];

    let mut presets = Vec::with_capacity(groups.len());
    for preset_id in ordered_ids {
        if let Some(group) = groups.values().find(|item| item.id.as_str() == preset_id) {
            presets.push(PresetSummaryDto {
                group_id: group.id.as_str().to_owned(),
                name: group.name.clone(),
                description: describe_group(group),
                category: if group.is_instrument {
                    "instrument".to_owned()
                } else {
                    "effect".to_owned()
                },
                node_count: group.graph.nodes.len() as u32,
            });
        }
    }
    presets
}

/// 结合工程中设备槽当前覆盖值，将统一参数元数据转换为前端旋钮列表 DTO。
pub fn device_params_to_dto(
    project: &Project,
    node_id: &NodeId,
    descriptors: &[ParameterDescriptor],
) -> Vec<DeviceParamDto> {
    let slot = find_device_slot(project, node_id);
    descriptors
        .iter()
        .map(|desc| {
            let current = resolve_current_param_value(slot, desc);
            DeviceParamDto {
                id: desc.id,
                key: desc.key.clone(),
                name: desc.name.clone(),
                min: desc.min,
                max: desc.max,
                default_value: desc.default,
                current,
                unit: parameter_unit_to_str(desc.unit).to_owned(),
            }
        })
        .collect()
}

/// 将运行时立体声波形瓦片转换为前端 Canvas 绘制 DTO。
pub fn waveform_tile_to_dto(tile: &WaveformTile) -> WaveformTileDto {
    WaveformTileDto {
        asset_id: tile.asset_id.as_str().to_owned(),
        level_index: tile.level_index as u32,
        samples_per_bin: tile.samples_per_bin,
        start_bin: tile.start_bin as u32,
        total_bins: tile.total_bins as u32,
        total_frames: tile.total_frames as f64,
        sample_rate: tile.sample_rate,
        min_left: tile.min_left.clone(),
        max_left: tile.max_left.clone(),
        min_right: tile.min_right.clone(),
        max_right: tile.max_right.clone(),
    }
}

/// 将底层音频输出设备描述转换为前端 DTO。
pub fn audio_device_to_dto(device: &OutputDeviceInfo) -> AudioDeviceDto {
    AudioDeviceDto {
        name: device.name.clone(),
        is_default: device.is_default,
        channels: u32::from(device.default_channels),
        sample_rate: device.default_sample_rate,
    }
}

/// 将 CLAP 插件分类枚举映射为稳定协议字符串。
pub fn plugin_kind_to_str(kind: PluginKind) -> &'static str {
    match kind {
        PluginKind::AudioEffect => "audio_effect",
        PluginKind::Instrument => "instrument",
        PluginKind::NoteEffect => "note_effect",
        PluginKind::Analyzer => "analyzer",
        PluginKind::Unknown | _ => "unknown",
    }
}

/// 将参数物理单位映射为简洁可读的显示后缀。
pub fn parameter_unit_to_str(unit: ParameterUnit) -> &'static str {
    match unit {
        ParameterUnit::Decibels => "dB",
        ParameterUnit::Hertz => "Hz",
        ParameterUnit::Seconds => "s",
        ParameterUnit::Milliseconds => "ms",
        ParameterUnit::Percent => "%",
        ParameterUnit::Semitones => "st",
        ParameterUnit::Pan => "pan",
        ParameterUnit::Boolean => "bool",
        ParameterUnit::Integer => "int",
        ParameterUnit::Generic | _ => "",
    }
}

fn mixer_to_dto(mixer: &MixerChannel) -> MixerDto {
    MixerDto {
        gain: mixer.gain.linear(),
        pan: mixer.pan.as_f32(),
        muted: mixer.muted,
        solo: mixer.solo,
    }
}

fn bus_send_to_dto(send: &BusSend) -> BusSendDto {
    BusSendDto {
        target_bus_id: send.target.as_str().to_owned(),
        gain: send.gain.linear(),
        pre_fader: send.pre_fader,
    }
}

fn bus_to_dto(
    bus: &Bus,
    project: &Project,
    gui_state: &impl Fn(&NodeId) -> (bool, bool),
) -> BusDto {
    BusDto {
        id: bus.id.as_str().to_owned(),
        name: bus.name.clone(),
        mixer: mixer_to_dto(&bus.mixer),
        output_bus_id: bus.output_bus.as_str().to_owned(),
        sends: bus.sends.iter().map(bus_send_to_dto).collect(),
        devices: bus
            .devices
            .iter()
            .map(|slot| device_slot_to_dto(slot, project, gui_state))
            .collect(),
    }
}

fn track_to_dto(
    track: &Track,
    project: &Project,
    gui_state: &impl Fn(&NodeId) -> (bool, bool),
) -> TrackDto {
    let output_bus_id = if track.output_bus.as_str() == MASTER_BUS_ID {
        None
    } else {
        Some(track.output_bus.as_str().to_owned())
    };

    TrackDto {
        id: track.id.as_str().to_owned(),
        name: track.name.clone(),
        kind: track_kind_to_str(track.kind).to_owned(),
        mixer: mixer_to_dto(&track.mixer),
        output_bus_id,
        sends: track.sends.iter().map(bus_send_to_dto).collect(),
        devices: track
            .devices
            .iter()
            .map(|slot| device_slot_to_dto(slot, project, gui_state))
            .collect(),
        clips: track.clips.iter().map(clip_to_dto).collect(),
        frozen: track.is_frozen(),
        freeze_frames: track.freeze.as_ref().map(|freeze| freeze.frames as f64),
    }
}

fn track_kind_to_str(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "audio",
        TrackKind::Midi | _ => "midi",
    }
}

fn device_slot_to_dto(
    slot: &DeviceSlot,
    project: &Project,
    gui_state: &impl Fn(&NodeId) -> (bool, bool),
) -> DeviceSlotDto {
    match slot {
        DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            polyphony,
            bypassed,
            ..
        } => {
            let group = project.groups.get(group_id);
            let name = group.map_or_else(|| group_id.as_str().to_owned(), |item| item.name.clone());
            // 与引擎编译器的参数索引规则对齐，便于前端按数字参数 ID 实时预览。
            let overrides = group.map_or_else(Vec::new, |item| {
                item.interface
                    .inputs
                    .iter()
                    .filter(|socket| {
                        matches!(socket.socket_type, SocketType::Control | SocketType::Int)
                    })
                    .enumerate()
                    .filter_map(|(idx, socket)| {
                        params.get(&socket.id).map(|&value| DeviceParamOverrideDto {
                            id: idx as u32,
                            value,
                        })
                    })
                    .collect()
            });

            DeviceSlotDto {
                id: id.as_str().to_owned(),
                kind: "node_group".to_owned(),
                name,
                bypassed: *bypassed,
                group_id: Some(group_id.as_str().to_owned()),
                polyphony: Some(u32::from(*polyphony)),
                plugin_path: None,
                plugin_id: None,
                has_gui: false,
                gui_open: false,
                params: overrides,
            }
        },
        DeviceSlot::ClapPlugin {
            id,
            plugin_id,
            plugin_path,
            name,
            params,
            bypassed,
            ..
        } => {
            let (has_gui, gui_open) = gui_state(id);
            DeviceSlotDto {
                id: id.as_str().to_owned(),
                kind: "clap_plugin".to_owned(),
                name: name.clone(),
                bypassed: *bypassed,
                group_id: None,
                polyphony: None,
                plugin_path: Some(plugin_path.clone()),
                plugin_id: Some(plugin_id.clone()),
                has_gui,
                gui_open,
                params: params
                    .iter()
                    .map(|(&param_id, &value)| DeviceParamOverrideDto {
                        id: param_id,
                        value,
                    })
                    .collect(),
            }
        },
        _ => DeviceSlotDto {
            id: slot.id().as_str().to_owned(),
            kind: "unknown".to_owned(),
            name: "未知设备".to_owned(),
            bypassed: slot.bypassed(),
            group_id: None,
            polyphony: None,
            plugin_path: None,
            plugin_id: None,
            has_gui: false,
            gui_open: false,
            params: Vec::new(),
        },
    }
}

fn clip_to_dto(clip: &Clip) -> ClipDto {
    let mut dto = ClipDto {
        id: clip.id.as_str().to_owned(),
        name: clip.name.clone(),
        kind: "midi".to_owned(),
        start_tick: clip.start.as_i64() as f64,
        duration_tick: clip.duration.as_i64() as f64,
        notes: Vec::new(),
        asset_id: None,
        source_offset_frames: None,
        gain: None,
        fade_in_frames: None,
        fade_out_frames: None,
        fade_in_curve: None,
        fade_out_curve: None,
    };
    match &clip.content {
        ClipContent::Midi { notes } => dto.notes = notes.iter().map(note_to_dto).collect(),
        ClipContent::Audio {
            asset_id,
            source_offset_frames,
            gain,
            fade_in_frames,
            fade_out_frames,
            fade_in_curve,
            fade_out_curve,
        } => {
            "audio".clone_into(&mut dto.kind);
            dto.asset_id = Some(asset_id.as_str().to_owned());
            dto.source_offset_frames = Some(*source_offset_frames as f64);
            dto.gain = Some(gain.linear());
            dto.fade_in_frames = Some(*fade_in_frames as f64);
            dto.fade_out_frames = Some(*fade_out_frames as f64);
            dto.fade_in_curve = Some(fade_in_curve.as_str().to_owned());
            dto.fade_out_curve = Some(fade_out_curve.as_str().to_owned());
        },
        _ => {},
    }
    dto
}

fn note_to_dto(note: &Note) -> NoteDto {
    NoteDto {
        id: note.id.as_str().to_owned(),
        pitch: u32::from(note.pitch.as_u8()),
        start_tick: note.start.as_i64() as f64,
        duration_tick: note.duration.as_i64() as f64,
        velocity: note.velocity.as_f32(),
    }
}

fn asset_to_dto(asset: &MediaAsset) -> AssetDto {
    AssetDto {
        id: asset.id.as_str().to_owned(),
        name: asset.name.clone(),
        relative_path: asset.relative_path.clone(),
        blake3: asset.blake3.clone(),
        sample_rate: asset.sample_rate.as_u32(),
        channels: u32::from(asset.channels),
        frames: asset.frames as f64,
    }
}

fn group_summary_to_dto(group: &NodeGroup) -> GroupSummaryDto {
    GroupSummaryDto {
        id: group.id.as_str().to_owned(),
        name: group.name.clone(),
        description: describe_group(group),
        node_count: group.graph.nodes.len() as u32,
        is_instrument: group.is_instrument,
        is_builtin: is_builtin_preset_id(group.id.as_str()),
    }
}

fn is_builtin_preset_id(id: &str) -> bool {
    matches!(
        id,
        PRESET_PIANO_TRANSPARENT
            | PRESET_SYNTH_BASIC
            | PRESET_SYNTH_FM
            | PRESET_SYNTH_LEAD
            | PRESET_SYNTH_PAD
            | PRESET_DRUM_KICK
            | PRESET_SAMPLER_BASIC
            | PRESET_FX_EQ3
            | PRESET_FX_COMPRESSOR
            | PRESET_FX_SATURATOR
            | PRESET_FX_LOWPASS
            | PRESET_FX_DELAY
            | PRESET_FX_REVERB
            | PRESET_FX_CHORUS
            | PRESET_FX_GAIN
    )
}

fn describe_group(group: &NodeGroup) -> String {
    match group.id.as_str() {
        PRESET_PIANO_TRANSPARENT => "8 阶非谐性泛音重复区钢琴，公开节点原语直出立体声".to_owned(),
        PRESET_SYNTH_BASIC => "锯齿波与失谐副正弦减法合成器，内置低通滤波与 ADSR 包络".to_owned(),
        PRESET_SYNTH_FM => "透明双算子 FM 合成器，包络与力度联动调制指数并驱动载波正弦".to_owned(),
        PRESET_SYNTH_LEAD => {
            "LFO 脉宽调制方波叠加低八度三角波减法主音，配谐振低通与双曲正切染色".to_owned()
        },
        PRESET_SYNTH_PAD => {
            "4 阶重复区失谐锯齿/三角波宽声场铺底，配立体声低通与 M/S 宽度控制".to_owned()
        },
        PRESET_DRUM_KICK => {
            "指数音高扫描正弦主体叠加带通噪声敲击瞬态与软削波驱动的透明合成底鼓".to_owned()
        },
        PRESET_SAMPLER_BASIC => "立体声音频采样回放乐器，支持根频映射与包络调制".to_owned(),
        PRESET_FX_EQ3 => "双声道独立三段 RBJ 参数均衡器（低架、中频峰值、高架）".to_owned(),
        PRESET_FX_COMPRESSOR => "立体声联动软拐点前馈压缩器，支持干湿平行混合与补偿增益".to_owned(),
        PRESET_FX_SATURATOR => {
            "前级增益驱动双声道双曲正切软削波，配高频音色低通滤波与干湿比".to_owned()
        },
        PRESET_FX_LOWPASS => "双声道独立二阶低通滤波器，可调截止频率与共振 Q 值".to_owned(),
        PRESET_FX_DELAY => "立体声反馈延迟效果器，支持延迟时间、反馈量与干湿比".to_owned(),
        PRESET_FX_REVERB => "6 阶重复区错峰反馈梳状延迟混响，内置高频低通阻尼与干湿比".to_owned(),
        PRESET_FX_CHORUS => {
            "反相双正弦 LFO 调制双路短延迟合唱效果器，支持速率深度与干湿比".to_owned()
        },
        PRESET_FX_GAIN => "透明立体声线性增益级，零染色调整轨道与总线电平".to_owned(),
        _ => {
            let role = if group.is_instrument {
                "乐器"
            } else {
                "效果器"
            };
            format!(
                "自定义透明{role}节点组（{} 个节点）",
                group.graph.nodes.len()
            )
        },
    }
}

pub(crate) fn find_device_slot<'a>(
    project: &'a Project,
    node_id: &NodeId,
) -> Option<&'a DeviceSlot> {
    project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .find(|slot| slot.id() == node_id)
}

fn resolve_current_param_value(slot: Option<&DeviceSlot>, desc: &ParameterDescriptor) -> f64 {
    match slot {
        Some(DeviceSlot::NodeGroup { params, .. }) => {
            params.get(&desc.key).copied().unwrap_or(desc.default)
        },
        Some(DeviceSlot::ClapPlugin { params, .. }) => {
            params.get(&desc.id).copied().unwrap_or(desc.default)
        },
        _ => desc.default,
    }
}
