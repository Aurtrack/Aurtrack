use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{
    AssetId, BlockProcessor, BusId, DEFAULT_BLOCK_SIZE, Frame, GroupId, NodeId, NoteEvent,
    ParamEvent, StereoBlock, TempoMap, TempoPoint, TimeSigPoint, TrackId, safe_clamp_f32,
};
use aurtrack_doc::{Bus, DeviceSlot, FadeCurve, MASTER_BUS_ID, Project, Track, validate_project};
use aurtrack_dsp::{MAX_POLYPHONY, MIN_POLYPHONY, compile_group};

use super::automation::{attach_project_automation, attach_track_device_automation};
use super::dag::plan_routing_dag;
use super::events::{CompiledTrackEvents, StretchCache, compile_track_events};
use super::pdc_plan::{RawBus, RawSend, RawTrack, resolve_global_pdc};
use super::signature::{hash_clap_slot, hash_node_group_slot};
use super::{
    BusTarget, CompiledBus, CompiledDevice, CompiledTrack, MAX_AUDITION_EVENTS,
    MAX_PENDING_PARAM_EVENTS, PreparedSession, ScheduledAudioClip,
};
use crate::mixer::ChannelMixerState;
use crate::pdc::PdcDelayLine;
use crate::{DspBackendFactory, EngineError, LoadedMediaBank, PluginFactory};

#[derive(Clone, Copy)]
struct CompileDeps<'a> {
    media: &'a LoadedMediaBank,
    plugins: &'a dyn PluginFactory,
    dsp_backend: &'a dyn DspBackendFactory,
    device_taps: &'a BTreeMap<NodeId, usize>,
}

pub(super) fn compile_session(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    dsp_backend: &dyn DspBackendFactory,
) -> Result<PreparedSession, EngineError> {
    validate_project(project)?;
    ensure_media_sample_rate(project, media)?;

    let sample_rate = project.sample_rate;
    let tempo = project.tempo;
    let tempo_map = project.compile_tempo_map();
    let tempo_points: Vec<TempoPoint> = project
        .tempo_events
        .iter()
        .map(|ev| TempoPoint::new(ev.tick, ev.bpm, ev.curve))
        .collect();
    let time_sig_points: Vec<TimeSigPoint> = project
        .time_sig_events
        .iter()
        .map(|ev| TimeSigPoint::new(ev.tick, ev.signature))
        .collect();

    let loop_start = tempo_map.tick_to_frame(project.loop_start);
    let loop_end = tempo_map.tick_to_frame(project.loop_end);
    if project.loop_enabled && loop_end <= loop_start {
        return Err(EngineError::InvalidConfig(format!(
            "循环帧区间非法：起帧 {} 不小于终帧 {}",
            loop_start.as_i64(),
            loop_end.as_i64()
        )));
    }
    let total_ticks = project.total_ticks();
    let total_frames = tempo_map.tick_to_frame(total_ticks);

    let dag = plan_routing_dag(project)?;
    let deps = CompileDeps {
        media,
        plugins,
        dsp_backend,
        device_taps: &dag.device_taps,
    };

    let any_bus_solo = project.buses.iter().any(|bus| bus.mixer.solo);
    let mut raw_buses = Vec::with_capacity(project.buses.len());
    for (project_idx, bus) in project.buses.iter().enumerate() {
        raw_buses.push(compile_bus(
            bus,
            project_idx,
            project,
            deps,
            &dag.bus_index_map,
            dag.bus_post_taps[project_idx],
            any_bus_solo,
        )?);
    }

    let any_track_solo = project.tracks.iter().any(|track| track.mixer.solo);
    let mut stretch_cache: StretchCache = BTreeMap::new();
    let mut raw_tracks = Vec::with_capacity(project.tracks.len());
    for (track_idx, track) in project.tracks.iter().enumerate() {
        raw_tracks.push(compile_track(
            track,
            project,
            deps,
            &dag.bus_index_map,
            &tempo_map,
            &mut stretch_cache,
            dag.track_pre_taps[track_idx],
            dag.track_post_taps[track_idx],
            any_track_solo,
        )?);
    }

    let mut master_devices = compile_device_chain(&project.master_devices, project, deps)?;
    let (tracks, buses, total_pdc_latency) = resolve_global_pdc(
        raw_tracks,
        raw_buses,
        &mut master_devices,
        &dag.exec_order,
        &dag.tap_keys,
    );
    let sidechain_taps = (0..dag.tap_keys.len())
        .map(|_| StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE))
        .collect();
    let master_audible = !project.master.muted;
    let master_mixer = ChannelMixerState::new(project.master, master_audible, sample_rate);

    let mut session = PreparedSession {
        sample_rate,
        tempo,
        time_signature: project.time_signature,
        tempo_map,
        tempo_points,
        time_sig_points,
        loop_enabled: project.loop_enabled,
        loop_start_tick: project.loop_start,
        loop_end_tick: project.loop_end,
        total_ticks,
        loop_start,
        loop_end,
        total_frames,
        total_pdc_latency,
        master_mixer,
        master_gain_auto: None,
        master_pan_auto: None,
        master_devices,
        buses,
        tracks,
        exec_order: dag.exec_order,
        sidechain_taps,
    };
    attach_project_automation(project, &mut session);
    Ok(session)
}

/// 仅编译单条轨道的原始片段事件、设备链与 `DeviceParam` 自动化（显式忽略 `track.freeze`）。
///
/// 不编译其他轨道或总线，也不触发其他轨道 CLAP 插件加载，供离线单轨推子前渲染复用。
pub(crate) fn compile_isolated_track(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    dsp_backend: &dyn DspBackendFactory,
    track_id: &TrackId,
) -> Result<(CompiledTrack, u32, TempoMap), EngineError> {
    validate_project(project)?;
    ensure_media_sample_rate(project, media)?;

    let Some(track) = project.tracks.iter().find(|t| t.id == *track_id) else {
        return Err(EngineError::InvalidConfig(format!(
            "找不到要预渲染的轨道：{track_id}"
        )));
    };

    let empty_taps = BTreeMap::new();
    let deps = CompileDeps {
        media,
        plugins,
        dsp_backend,
        device_taps: &empty_taps,
    };
    let sample_rate = project.sample_rate;
    let tempo_map = project.compile_tempo_map();
    let devices = compile_device_chain(&track.devices, project, deps)?;
    let chain_latency = sum_active_latency(&devices);
    let mut stretch_cache: StretchCache = BTreeMap::new();
    let CompiledTrackEvents {
        note_events,
        midi_expr_events,
        audio_clips,
    } = compile_track_events(track, project, media, &tempo_map, &mut stretch_cache)?;
    let empty_note = NoteEvent::AllNotesOff { sample_offset: 0 };

    let mut compiled = CompiledTrack {
        id: track.id.clone(),
        kind: track.kind,
        is_frozen: false,
        mixer: ChannelMixerState::new(track.mixer, true, sample_rate),
        gain_auto: None,
        pan_auto: None,
        mute_auto: None,
        output_bus: BusTarget::Master,
        output_pdc: PdcDelayLine::new(0),
        sends: Vec::new(),
        send_gain_auto: Vec::new(),
        devices,
        note_events,
        midi_expr_events,
        audio_clips,
        pre_fader_tap_idx: None,
        post_fader_tap_idx: None,
        audition_queue: [empty_note; MAX_AUDITION_EVENTS],
        audition_len: 0,
        pending_all_notes_off: false,
    };
    attach_track_device_automation(project, track, &tempo_map, &mut compiled);
    Ok((compiled, chain_latency, tempo_map))
}

fn ensure_media_sample_rate(project: &Project, media: &LoadedMediaBank) -> Result<(), EngineError> {
    if !media.is_empty() && media.sample_rate() != project.sample_rate {
        return Err(EngineError::InvalidConfig(format!(
            "媒体仓库采样率（{} Hz）与工程采样率（{} Hz）不一致",
            media.sample_rate().as_u32(),
            project.sample_rate.as_u32()
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn compile_bus(
    bus: &Bus,
    project_index: usize,
    project: &Project,
    deps: CompileDeps<'_>,
    bus_index_map: &BTreeMap<BusId, usize>,
    post_fader_tap_idx: Option<usize>,
    any_bus_solo: bool,
) -> Result<RawBus, EngineError> {
    let devices = compile_device_chain(&bus.devices, project, deps)?;
    let chain_latency = sum_active_latency(&devices);
    let output_bus = resolve_bus_target(&bus.output_bus, bus_index_map)?;

    let mut raw_sends = Vec::with_capacity(bus.sends.len());
    for send in &bus.sends {
        let target = resolve_bus_target(&send.target, bus_index_map)?;
        let gain = safe_clamp_f32(send.gain.linear(), 0.0, aurtrack_core::Gain::MAX_LINEAR);
        raw_sends.push(RawSend {
            target,
            gain,
            pre_fader: send.pre_fader,
        });
    }

    let audible = !bus.mixer.muted && (!any_bus_solo || bus.mixer.solo);
    let compiled = CompiledBus {
        id: bus.id.clone(),
        project_index,
        mixer: ChannelMixerState::new(bus.mixer, audible, project.sample_rate),
        gain_auto: None,
        pan_auto: None,
        mute_auto: None,
        output_bus,
        output_pdc: PdcDelayLine::new(0),
        sends: Vec::with_capacity(raw_sends.len()),
        send_gain_auto: vec![None; raw_sends.len()],
        devices,
        post_fader_tap_idx,
        buffer: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
    };
    Ok(RawBus {
        bus: compiled,
        raw_sends,
        chain_latency,
    })
}

#[allow(clippy::too_many_arguments)]
fn compile_track(
    track: &Track,
    project: &Project,
    deps: CompileDeps<'_>,
    bus_index_map: &BTreeMap<BusId, usize>,
    tempo_map: &TempoMap,
    stretch_cache: &mut StretchCache,
    pre_fader_tap_idx: Option<usize>,
    post_fader_tap_idx: Option<usize>,
    any_track_solo: bool,
) -> Result<RawTrack, EngineError> {
    let (devices, chain_latency, events, is_frozen) = if let Some(freeze) = &track.freeze {
        let Some(decoded) = deps.media.get(&freeze.asset_id) else {
            return Err(EngineError::MissingAsset(freeze.asset_id.clone()));
        };
        // 冻结轨跳过全部设备链与 MIDI 编译，直接回放已相位对齐的预渲染立体声分轨。
        let stem = ScheduledAudioClip {
            start_frame: Frame::ZERO,
            end_frame: Frame(decoded.frames() as i64),
            source_offset: 0,
            gain: 1.0,
            fade_in_frames: 0,
            fade_out_frames: 0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            reversed: false,
            effective_rate: 1.0,
            loop_period_frames: None,
            audio: Arc::clone(decoded),
        };
        (
            Vec::new(),
            0,
            CompiledTrackEvents {
                note_events: Vec::new(),
                midi_expr_events: Vec::new(),
                audio_clips: vec![stem],
            },
            true,
        )
    } else {
        let devices = compile_device_chain(&track.devices, project, deps)?;
        let chain_latency = sum_active_latency(&devices);
        let events = compile_track_events(track, project, deps.media, tempo_map, stretch_cache)?;
        (devices, chain_latency, events, false)
    };
    let output_bus = resolve_bus_target(&track.output_bus, bus_index_map)?;

    let mut raw_sends = Vec::with_capacity(track.sends.len());
    for send in &track.sends {
        let target = resolve_bus_target(&send.target, bus_index_map)?;
        let gain = safe_clamp_f32(send.gain.linear(), 0.0, aurtrack_core::Gain::MAX_LINEAR);
        raw_sends.push(RawSend {
            target,
            gain,
            pre_fader: send.pre_fader,
        });
    }

    let audible = !track.mixer.muted && (!any_track_solo || track.mixer.solo);
    let empty_note = NoteEvent::AllNotesOff { sample_offset: 0 };

    let compiled = CompiledTrack {
        id: track.id.clone(),
        kind: track.kind,
        is_frozen,
        mixer: ChannelMixerState::new(track.mixer, audible, project.sample_rate),
        gain_auto: None,
        pan_auto: None,
        mute_auto: None,
        output_bus,
        output_pdc: PdcDelayLine::new(0),
        sends: Vec::with_capacity(raw_sends.len()),
        send_gain_auto: vec![None; raw_sends.len()],
        devices,
        note_events: events.note_events,
        midi_expr_events: events.midi_expr_events,
        audio_clips: events.audio_clips,
        pre_fader_tap_idx,
        post_fader_tap_idx,
        audition_queue: [empty_note; MAX_AUDITION_EVENTS],
        audition_len: 0,
        pending_all_notes_off: false,
    };
    Ok(RawTrack {
        track: compiled,
        raw_sends,
        chain_latency,
    })
}

fn resolve_bus_target(
    bus_id: &BusId,
    bus_index_map: &BTreeMap<BusId, usize>,
) -> Result<BusTarget, EngineError> {
    if bus_id.as_str() == MASTER_BUS_ID {
        return Ok(BusTarget::Master);
    }
    bus_index_map
        .get(bus_id)
        .copied()
        .map(BusTarget::Bus)
        .ok_or_else(|| EngineError::InvalidConfig(format!("轨道路由指向了未定义的总线：{bus_id}")))
}

fn compile_device_chain(
    slots: &[DeviceSlot],
    project: &Project,
    deps: CompileDeps<'_>,
) -> Result<Vec<CompiledDevice>, EngineError> {
    let mut compiled = Vec::with_capacity(slots.len());
    for slot in slots {
        compiled.push(compile_device_slot(slot, project, deps)?);
    }
    Ok(compiled)
}

fn compile_device_slot(
    slot: &DeviceSlot,
    project: &Project,
    deps: CompileDeps<'_>,
) -> Result<CompiledDevice, EngineError> {
    let sidechain_tap_idx = deps.device_taps.get(slot.id()).copied();
    match slot {
        DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            asset_ref,
            polyphony,
            bypassed,
            sidechain_source: _,
        } => compile_node_group_slot(
            id,
            group_id,
            params,
            asset_ref.as_ref(),
            *polyphony,
            *bypassed,
            sidechain_tap_idx,
            project,
            deps,
        ),
        DeviceSlot::ClapPlugin {
            id,
            plugin_id,
            plugin_path,
            params,
            state_base64,
            bypassed,
            ..
        } => compile_clap_slot(
            id,
            plugin_id,
            plugin_path,
            params,
            state_base64.as_deref(),
            *bypassed,
            sidechain_tap_idx,
            project,
            deps.plugins,
        ),
        _ => Err(EngineError::InvalidConfig(
            "检测到尚未支持的设备槽位变体".to_owned(),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_node_group_slot(
    id: &NodeId,
    group_id: &GroupId,
    params: &BTreeMap<String, f64>,
    asset_ref: Option<&AssetId>,
    polyphony: u16,
    bypassed: bool,
    sidechain_tap_idx: Option<usize>,
    project: &Project,
    deps: CompileDeps<'_>,
) -> Result<CompiledDevice, EngineError> {
    let Some(group) = project.groups.get(group_id) else {
        return Err(EngineError::InvalidConfig(format!(
            "设备 `{id}` 引用的节点组 `{group_id}` 不存在"
        )));
    };
    let sample_rate = project.sample_rate;
    let sample_bank = deps.media.to_sample_bank_with_default(asset_ref)?;
    let effective_poly = if group.is_instrument {
        polyphony.clamp(MIN_POLYPHONY, MAX_POLYPHONY)
    } else {
        MIN_POLYPHONY
    };
    let mut proc = compile_group(group, &project.groups, &sample_bank, effective_poly)?;
    let backend = deps.dsp_backend.build_backend(proc.compiled());
    proc = proc.with_backend(backend);
    proc.prepare(sample_rate, DEFAULT_BLOCK_SIZE)?;
    proc.set_initial_params(params.iter().map(|(k, v)| (k.as_str(), *v)))?;

    // 记录全部公开参数的最终目标值，供热替换迁移旧处理器时精确比对变更。
    let target_params: Vec<(u32, f64)> = proc
        .parameters()
        .iter()
        .map(|desc| {
            let value = params.get(&desc.key).copied().unwrap_or(desc.default);
            (desc.id, value)
        })
        .collect();

    let latency = proc.latency();
    let signature = hash_node_group_slot(
        group_id,
        &project.groups,
        asset_ref,
        effective_poly,
        sample_rate,
        deps.media,
    );
    Ok(CompiledDevice {
        id: id.clone(),
        signature,
        bypassed,
        latency,
        processor: Box::new(proc),
        sidechain_tap_idx,
        sidechain_pdc: PdcDelayLine::new(0),
        target_params,
        param_automation: Vec::new(),
        pending_initial_params: false,
        pending_param_events: [ParamEvent::new(0, 0, 0.0); MAX_PENDING_PARAM_EVENTS],
        pending_param_len: 0,
    })
}

#[allow(clippy::too_many_arguments)]
fn compile_clap_slot(
    id: &NodeId,
    plugin_id: &str,
    plugin_path: &str,
    params: &BTreeMap<u32, f64>,
    state_base64: Option<&str>,
    bypassed: bool,
    sidechain_tap_idx: Option<usize>,
    project: &Project,
    plugins: &dyn PluginFactory,
) -> Result<CompiledDevice, EngineError> {
    let sample_rate = project.sample_rate;
    let mut proc = plugins
        .load_clap_for_slot(
            id,
            plugin_path,
            plugin_id,
            state_base64,
            sample_rate,
            DEFAULT_BLOCK_SIZE,
        )
        .map_err(|err| EngineError::PluginLoad {
            node_id: id.clone(),
            plugin_id: plugin_id.to_owned(),
            reason: err.to_string(),
        })?;
    proc.prepare(sample_rate, DEFAULT_BLOCK_SIZE)?;

    let target_params: Vec<(u32, f64)> = params.iter().map(|(&pid, &val)| (pid, val)).collect();
    let pending_initial_params = !target_params.is_empty();
    let latency = proc.latency();
    let signature = hash_clap_slot(plugin_id, plugin_path, state_base64, sample_rate);

    Ok(CompiledDevice {
        id: id.clone(),
        signature,
        bypassed,
        latency,
        processor: proc,
        sidechain_tap_idx,
        sidechain_pdc: PdcDelayLine::new(0),
        target_params,
        param_automation: Vec::new(),
        pending_initial_params,
        pending_param_events: [ParamEvent::new(0, 0, 0.0); MAX_PENDING_PARAM_EVENTS],
        pending_param_len: 0,
    })
}

fn sum_active_latency(devices: &[CompiledDevice]) -> u32 {
    devices.iter().fold(0_u32, |acc, dev| {
        if dev.bypassed {
            acc
        } else {
            acc.saturating_add(dev.latency.frames())
        }
    })
}
