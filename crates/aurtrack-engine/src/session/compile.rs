use std::collections::BTreeMap;

use aurtrack_core::{
    AssetId, BlockProcessor, BusId, DEFAULT_BLOCK_SIZE, GroupId, NodeId, NoteEvent, ParamEvent,
    StereoBlock, safe_clamp_f32,
};
use aurtrack_doc::{Bus, DeviceSlot, MASTER_BUS_ID, Project, Track, validate_project};
use aurtrack_dsp::{MAX_POLYPHONY, MIN_POLYPHONY, compile_group};

use super::automation::attach_project_automation;
use super::events::compile_track_events;
use super::pdc_plan::{RawBus, RawSend, RawTrack, resolve_global_pdc};
use super::signature::{hash_clap_slot, hash_node_group_slot};
use super::{
    BusTarget, CompiledBus, CompiledDevice, CompiledTrack, MAX_AUDITION_EVENTS,
    MAX_PENDING_PARAM_EVENTS, PreparedSession,
};
use crate::mixer::ChannelMixerState;
use crate::pdc::PdcDelayLine;
use crate::{EngineError, LoadedMediaBank, PluginFactory};

pub(super) fn compile_session(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
) -> Result<PreparedSession, EngineError> {
    validate_project(project)?;

    let sample_rate = project.sample_rate;
    let tempo = project.tempo;
    if !media.is_empty() && media.sample_rate() != sample_rate {
        return Err(EngineError::InvalidConfig(format!(
            "媒体仓库采样率（{} Hz）与工程采样率（{} Hz）不一致",
            media.sample_rate().as_u32(),
            sample_rate.as_u32()
        )));
    }

    let loop_start = project.loop_start.to_frame(tempo, sample_rate);
    let loop_end = project.loop_end.to_frame(tempo, sample_rate);
    if project.loop_enabled && loop_end <= loop_start {
        return Err(EngineError::InvalidConfig(format!(
            "循环帧区间非法：起帧 {} 不小于终帧 {}",
            loop_start.as_i64(),
            loop_end.as_i64()
        )));
    }
    let total_frames = project.total_ticks().to_frame(tempo, sample_rate);

    let bus_index_map: BTreeMap<BusId, usize> = project
        .buses
        .iter()
        .enumerate()
        .map(|(idx, bus)| (bus.id.clone(), idx))
        .collect();

    let any_bus_solo = project.buses.iter().any(|bus| bus.mixer.solo);
    let mut raw_buses = Vec::with_capacity(project.buses.len());
    for bus in &project.buses {
        raw_buses.push(compile_bus(bus, project, media, plugins, any_bus_solo)?);
    }

    let any_track_solo = project.tracks.iter().any(|track| track.mixer.solo);
    let mut raw_tracks = Vec::with_capacity(project.tracks.len());
    for track in &project.tracks {
        raw_tracks.push(compile_track(
            track,
            project,
            media,
            plugins,
            &bus_index_map,
            any_track_solo,
        )?);
    }

    let (tracks, buses, total_pdc_latency) = resolve_global_pdc(raw_tracks, raw_buses);
    let master_audible = !project.master.muted;
    let master_mixer = ChannelMixerState::new(project.master, master_audible, sample_rate);

    let mut session = PreparedSession {
        sample_rate,
        tempo,
        time_signature: project.time_signature,
        loop_enabled: project.loop_enabled,
        loop_start,
        loop_end,
        total_frames,
        total_pdc_latency,
        master_mixer,
        master_gain_auto: None,
        master_pan_auto: None,
        buses,
        tracks,
    };
    attach_project_automation(project, &mut session);
    Ok(session)
}

fn compile_bus(
    bus: &Bus,
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    any_bus_solo: bool,
) -> Result<RawBus, EngineError> {
    let devices = compile_device_chain(&bus.devices, project, media, plugins)?;
    let chain_latency = sum_active_latency(&devices);
    let audible = !bus.mixer.muted && (!any_bus_solo || bus.mixer.solo);
    let compiled = CompiledBus {
        id: bus.id.clone(),
        mixer: ChannelMixerState::new(bus.mixer, audible, project.sample_rate),
        gain_auto: None,
        pan_auto: None,
        mute_auto: None,
        devices,
        output_pdc: PdcDelayLine::new(0),
        buffer: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
    };
    Ok(RawBus {
        bus: compiled,
        chain_latency,
    })
}

fn compile_track(
    track: &Track,
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    bus_index_map: &BTreeMap<BusId, usize>,
    any_track_solo: bool,
) -> Result<RawTrack, EngineError> {
    let devices = compile_device_chain(&track.devices, project, media, plugins)?;
    let chain_latency = sum_active_latency(&devices);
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

    let (note_events, audio_clips) = compile_track_events(track, project, media)?;
    let audible = !track.mixer.muted && (!any_track_solo || track.mixer.solo);
    let empty_note = NoteEvent::AllNotesOff { sample_offset: 0 };

    let compiled = CompiledTrack {
        id: track.id.clone(),
        kind: track.kind,
        mixer: ChannelMixerState::new(track.mixer, audible, project.sample_rate),
        gain_auto: None,
        pan_auto: None,
        mute_auto: None,
        output_bus,
        output_pdc: PdcDelayLine::new(0),
        sends: Vec::with_capacity(raw_sends.len()),
        send_gain_auto: vec![None; raw_sends.len()],
        devices,
        note_events,
        audio_clips,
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
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
) -> Result<Vec<CompiledDevice>, EngineError> {
    let mut compiled = Vec::with_capacity(slots.len());
    for slot in slots {
        compiled.push(compile_device_slot(slot, project, media, plugins)?);
    }
    Ok(compiled)
}

fn compile_device_slot(
    slot: &DeviceSlot,
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
) -> Result<CompiledDevice, EngineError> {
    match slot {
        DeviceSlot::NodeGroup {
            id,
            group_id,
            params,
            asset_ref,
            polyphony,
            bypassed,
        } => compile_node_group_slot(
            id,
            group_id,
            params,
            asset_ref.as_ref(),
            *polyphony,
            *bypassed,
            project,
            media,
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
            project,
            plugins,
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
    project: &Project,
    media: &LoadedMediaBank,
) -> Result<CompiledDevice, EngineError> {
    let Some(group) = project.groups.get(group_id) else {
        return Err(EngineError::InvalidConfig(format!(
            "设备 `{id}` 引用的节点组 `{group_id}` 不存在"
        )));
    };
    let sample_rate = project.sample_rate;
    let sample_bank = media.to_sample_bank_with_default(asset_ref)?;
    let effective_poly = if group.is_instrument {
        polyphony.clamp(MIN_POLYPHONY, MAX_POLYPHONY)
    } else {
        MIN_POLYPHONY
    };
    let mut proc = compile_group(group, &project.groups, &sample_bank, effective_poly)?;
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
        media,
    );
    Ok(CompiledDevice {
        id: id.clone(),
        signature,
        bypassed,
        latency,
        processor: Box::new(proc),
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
