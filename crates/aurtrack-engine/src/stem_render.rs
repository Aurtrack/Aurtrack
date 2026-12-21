use std::collections::BTreeSet;

use aurtrack_core::{BusId, Frame, SampleRate, TrackId};
use aurtrack_doc::{
    AutomationTarget, Bus, MixerChannel, Project, SidechainSource, master_bus_id, validate_project,
};

use crate::mixer::sanitize_sample;
use crate::render::{
    RenderedAudio, render_offline_with_dsp_backend, render_track_pre_fader_with_dsp_backend,
};
use crate::{DspBackendFactory, EngineError, LoadedMediaBank, PluginFactory, analyze_audio};

/// 峰值归一化静音判定阈值（约 -100 dBFS），低于此值视为纯静音不做放大。
const NORMALIZE_SILENCE_PEAK: f64 = 1.0e-5;

/// ITU-R BS.1770 响度归一化静音判定阈值（LUFS），不高于此值视为静音不做放大。
const NORMALIZE_SILENCE_LUFS: f64 = -70.0;

/// 导出 WAV 音频文件的位深与编码格式。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum WavBitDepth {
    /// 16 位有符号整型 PCM。
    #[default]
    Int16,
    /// 24 位有符号整型 PCM。
    Int24,
    /// 32 位 IEEE 754 浮点 PCM。
    Float32,
}

/// 离线导出音频的归一化策略。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum NormalizeMode {
    /// 不执行归一化，保持原始渲染电平。
    #[default]
    None,
    /// 峰值归一化：将最大立体声绝对峰值线性缩放至 `target_dbfs`。
    Peak { target_dbfs: f64 },
    /// 响度归一化：将 ITU-R BS.1770 集成响度缩放至 `target_lufs`，并受 `ceiling_dbfs` 峰值天花板硬上限保护。
    Lufs { target_lufs: f64, ceiling_dbfs: f64 },
}

/// 离线分轨导出目标类型。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StemKind {
    /// 单条轨道分轨（配合 `pre_fader` 选择推子前或推子后）。
    Track(TrackId),
    /// 单条自定义混音总线分轨（自动包含所有上游馈入该总线的轨道与子混音总线）。
    Bus(BusId),
    /// 完整主总线输出。
    Master,
}

/// 按指定策略对立体声缓冲就地执行线性归一化，返回实际应用的线性增益系数（未缩放时返回 `1.0`）。
pub fn apply_normalization(
    sample_rate: SampleRate,
    left: &mut [f32],
    right: &mut [f32],
    mode: NormalizeMode,
) -> f32 {
    let frames = left.len().min(right.len());
    if frames == 0 || matches!(mode, NormalizeMode::None) {
        return 1.0;
    }

    let peak = compute_stereo_peak(&left[..frames], &right[..frames]);
    if !peak.is_finite() || peak <= NORMALIZE_SILENCE_PEAK {
        return 1.0;
    }

    let gain = match mode {
        NormalizeMode::None => return 1.0,
        NormalizeMode::Peak { target_dbfs } => compute_peak_gain(peak, target_dbfs),
        NormalizeMode::Lufs {
            target_lufs,
            ceiling_dbfs,
        } => compute_lufs_gain(
            sample_rate,
            &left[..frames],
            &right[..frames],
            peak,
            target_lufs,
            ceiling_dbfs,
        ),
    };

    let Some(gain_f32) = gain else {
        return 1.0;
    };

    for idx in 0..frames {
        left[idx] = sanitize_sample(left[idx]) * gain_f32;
        right[idx] = sanitize_sample(right[idx]) * gain_f32;
    }
    gain_f32
}

/// 使用指定 DSP 子块后端工厂按分轨类型执行离线渲染。
///
/// - `StemKind::Master`：委托完整工程离线渲染。
/// - `StemKind::Track(id)` 且 `pre_fader == true`（无侧链依赖时）：委托零延迟对齐的单轨推子前渲染。
/// - `StemKind::Track(id)`：构建隔离工程并自动保留侧链源轨道/总线（经静音汇流总线隔离防止串音）后离线渲染。
/// - `StemKind::Bus(id)`：计算馈入该总线的全部上游总线、轨道与侧链依赖闭包，屏蔽无关输出后离线渲染。
#[allow(clippy::too_many_arguments)]
pub fn render_stem_with_dsp_backend(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    dsp_backend: &dyn DspBackendFactory,
    kind: &StemKind,
    pre_fader: bool,
    start: Frame,
    total_frames: u64,
) -> Result<RenderedAudio, EngineError> {
    match kind {
        StemKind::Master => render_offline_with_dsp_backend(
            project,
            media,
            plugins,
            dsp_backend,
            start,
            total_frames,
        ),
        StemKind::Track(track_id)
            if pre_fader && !track_has_active_sidechain(project, track_id) =>
        {
            render_track_pre_fader_with_dsp_backend(
                project,
                media,
                plugins,
                dsp_backend,
                track_id,
                start,
                total_frames,
            )
        },
        StemKind::Track(track_id) => {
            validate_project(project)?;
            let isolated = build_isolated_track_project(project, track_id, pre_fader)?;
            render_offline_with_dsp_backend(
                &isolated,
                media,
                plugins,
                dsp_backend,
                start,
                total_frames,
            )
        },
        StemKind::Bus(bus_id) => {
            validate_project(project)?;
            let isolated = build_isolated_bus_project(project, bus_id, pre_fader)?;
            render_offline_with_dsp_backend(
                &isolated,
                media,
                plugins,
                dsp_backend,
                start,
                total_frames,
            )
        },
    }
}

fn track_has_active_sidechain(project: &Project, track_id: &TrackId) -> bool {
    project.find_track(track_id).is_some_and(|track| {
        !track.is_frozen()
            && track
                .devices
                .iter()
                .any(|slot| slot.sidechain_source().is_some())
    })
}

fn compute_stereo_peak(left: &[f32], right: &[f32]) -> f64 {
    let mut peak = 0.0_f64;
    for (&l, &r) in left.iter().zip(right.iter()) {
        let abs_l = f64::from(sanitize_sample(l).abs());
        let abs_r = f64::from(sanitize_sample(r).abs());
        peak = peak.max(abs_l).max(abs_r);
    }
    peak
}

fn compute_peak_gain(peak: f64, target_dbfs: f64) -> Option<f32> {
    if !target_dbfs.is_finite() {
        return None;
    }
    let target_linear = 10.0_f64.powf(target_dbfs / 20.0);
    let gain = target_linear / peak;
    checked_positive_f32(gain)
}

fn compute_lufs_gain(
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
    peak: f64,
    target_lufs: f64,
    ceiling_dbfs: f64,
) -> Option<f32> {
    if !target_lufs.is_finite() || !ceiling_dbfs.is_finite() {
        return None;
    }
    let lufs = f64::from(analyze_audio(sample_rate, left, right).integrated_lufs);
    if !lufs.is_finite() || lufs <= NORMALIZE_SILENCE_LUFS {
        return None;
    }
    let desired_gain = 10.0_f64.powf((target_lufs - lufs) / 20.0);
    let ceiling_linear = 10.0_f64.powf(ceiling_dbfs / 20.0);
    let max_safe_gain = ceiling_linear / peak;
    let capped = desired_gain > max_safe_gain;
    let mut gain_f32 = checked_positive_f32(desired_gain.min(max_safe_gain))?;
    // 当触发天花板限幅且 f64 -> f32 向上舍入导致峰值微越界时，向零回退 1 ULP 确保严格不超限。
    if capped && peak * f64::from(gain_f32) > ceiling_linear {
        let stepped = f32::from_bits(gain_f32.to_bits().saturating_sub(1));
        if stepped.is_finite() && stepped > 0.0 {
            gain_f32 = stepped;
        }
    }
    Some(gain_f32)
}

fn checked_positive_f32(value: f64) -> Option<f32> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let as_f32 = value as f32;
    (as_f32.is_finite() && as_f32 > 0.0).then_some(as_f32)
}

fn build_isolated_track_project(
    project: &Project,
    track_id: &TrackId,
    pre_fader: bool,
) -> Result<Project, EngineError> {
    if project.find_track(track_id).is_none() {
        return Err(EngineError::InvalidConfig(format!(
            "找不到要导出分轨的轨道：{track_id}"
        )));
    }

    let mut seed_tracks = BTreeSet::new();
    seed_tracks.insert(track_id.clone());
    let (included_tracks, included_buses) =
        collect_stem_closure(project, seed_tracks, BTreeSet::new());

    let all_bus_ids: BTreeSet<BusId> = project.buses.iter().map(|b| b.id.clone()).collect();
    let sink_bus_id = allocate_sink_bus_id(&all_bus_ids)?;
    let mut needs_sink = false;

    let mut isolated_buses = Vec::new();
    let mut included_devices = BTreeSet::new();
    for bus in &project.buses {
        if !included_buses.contains(&bus.id) {
            continue;
        }
        let mut cloned = bus.clone();
        cloned.mixer.solo = false;
        cloned
            .sends
            .retain(|send| included_buses.contains(&send.target));
        if !included_buses.contains(&cloned.output_bus) {
            cloned.output_bus = sink_bus_id.clone();
            needs_sink = true;
        }
        for slot in &cloned.devices {
            included_devices.insert(slot.id().clone());
        }
        isolated_buses.push(cloned);
    }

    let mut isolated_tracks = Vec::new();
    for track in &project.tracks {
        if !included_tracks.contains(&track.id) {
            continue;
        }
        let mut cloned = track.clone();
        cloned.mixer.solo = false;
        if cloned.id == *track_id {
            cloned.output_bus = master_bus_id();
            cloned.sends.clear();
            if pre_fader {
                cloned.mixer = MixerChannel::default();
            }
        } else {
            // 侧链源轨道经静音汇流总线隔离：其音频绝不串入分轨输出，但侧链抽头仍正常驱动闪避。
            cloned
                .sends
                .retain(|send| included_buses.contains(&send.target));
            if !included_buses.contains(&cloned.output_bus) {
                cloned.output_bus = sink_bus_id.clone();
                needs_sink = true;
            }
        }
        for slot in &cloned.devices {
            included_devices.insert(slot.id().clone());
        }
        isolated_tracks.push(cloned);
    }

    if needs_sink {
        let sink_bus =
            Bus::new(sink_bus_id, "StemSink").with_mixer(MixerChannel::new().with_muted(true));
        isolated_buses.push(sink_bus);
    }

    let mut isolated = project.clone();
    isolated.master = MixerChannel::default();
    isolated.master_devices.clear();
    isolated.buses = isolated_buses;
    isolated.tracks = isolated_tracks;
    isolated.automation.retain(|lane| match &lane.target {
        AutomationTarget::TrackGain { track_id: id }
        | AutomationTarget::TrackPan { track_id: id }
        | AutomationTarget::TrackMute { track_id: id } => {
            included_tracks.contains(id) && !(pre_fader && id == track_id)
        },
        AutomationTarget::TrackSendGain {
            track_id: id,
            target_bus_id: send_target,
        } => id != track_id && included_tracks.contains(id) && included_buses.contains(send_target),
        AutomationTarget::BusGain { bus_id }
        | AutomationTarget::BusPan { bus_id }
        | AutomationTarget::BusMute { bus_id } => included_buses.contains(bus_id),
        AutomationTarget::BusSendGain {
            bus_id,
            target_bus_id: send_target,
        } => included_buses.contains(bus_id) && included_buses.contains(send_target),
        AutomationTarget::DeviceParam { device_id, .. } => included_devices.contains(device_id),
        _ => false,
    });
    Ok(isolated)
}

fn build_isolated_bus_project(
    project: &Project,
    target_bus_id: &BusId,
    pre_fader: bool,
) -> Result<Project, EngineError> {
    if project.find_bus(target_bus_id).is_none() {
        return Err(EngineError::InvalidConfig(format!(
            "找不到要导出分轨的总线：{target_bus_id}"
        )));
    }

    let mut seed_buses = BTreeSet::new();
    seed_buses.insert(target_bus_id.clone());
    let (included_tracks, included_buses) =
        collect_stem_closure(project, BTreeSet::new(), seed_buses);
    let all_bus_ids: BTreeSet<BusId> = project.buses.iter().map(|b| b.id.clone()).collect();
    let sink_bus_id = allocate_sink_bus_id(&all_bus_ids)?;
    let mut needs_sink = false;

    let mut isolated_buses = Vec::new();
    let mut included_devices = BTreeSet::new();
    for bus in &project.buses {
        if !included_buses.contains(&bus.id) {
            continue;
        }
        let mut cloned = bus.clone();
        if cloned.id == *target_bus_id {
            cloned.output_bus = master_bus_id();
            cloned.sends.clear();
            if pre_fader {
                cloned.mixer = MixerChannel::default();
            }
        } else {
            cloned
                .sends
                .retain(|send| included_buses.contains(&send.target));
            if !included_buses.contains(&cloned.output_bus) {
                cloned.output_bus = sink_bus_id.clone();
                needs_sink = true;
            }
        }
        for slot in &cloned.devices {
            included_devices.insert(slot.id().clone());
        }
        isolated_buses.push(cloned);
    }

    let mut isolated_tracks = Vec::new();
    for track in &project.tracks {
        if !included_tracks.contains(&track.id) {
            continue;
        }
        let mut cloned = track.clone();
        cloned
            .sends
            .retain(|send| included_buses.contains(&send.target));
        if !included_buses.contains(&cloned.output_bus) {
            cloned.output_bus = sink_bus_id.clone();
            needs_sink = true;
        }
        for slot in &cloned.devices {
            included_devices.insert(slot.id().clone());
        }
        isolated_tracks.push(cloned);
    }

    if needs_sink {
        let sink_bus =
            Bus::new(sink_bus_id, "StemSink").with_mixer(MixerChannel::new().with_muted(true));
        isolated_buses.push(sink_bus);
    }

    let mut isolated = project.clone();
    isolated.master = MixerChannel::default();
    isolated.master_devices.clear();
    isolated.buses = isolated_buses;
    isolated.tracks = isolated_tracks;
    isolated.automation.retain(|lane| match &lane.target {
        AutomationTarget::TrackGain { track_id }
        | AutomationTarget::TrackPan { track_id }
        | AutomationTarget::TrackMute { track_id } => included_tracks.contains(track_id),
        AutomationTarget::TrackSendGain {
            track_id,
            target_bus_id: send_target,
        } => included_tracks.contains(track_id) && included_buses.contains(send_target),
        AutomationTarget::BusGain { bus_id }
        | AutomationTarget::BusPan { bus_id }
        | AutomationTarget::BusMute { bus_id } => {
            included_buses.contains(bus_id) && !(pre_fader && bus_id == target_bus_id)
        },
        AutomationTarget::BusSendGain {
            bus_id,
            target_bus_id: send_target,
        } => {
            included_buses.contains(bus_id)
                && bus_id != target_bus_id
                && included_buses.contains(send_target)
        },
        AutomationTarget::DeviceParam { device_id, .. } => included_devices.contains(device_id),
        _ => false,
    });
    Ok(isolated)
}

/// 计算指定分轨种子集合的全部上游路由与侧链传递依赖闭包。
fn collect_stem_closure(
    project: &Project,
    mut included_tracks: BTreeSet<TrackId>,
    mut included_buses: BTreeSet<BusId>,
) -> (BTreeSet<TrackId>, BTreeSet<BusId>) {
    loop {
        let mut changed = false;
        for bus in &project.buses {
            if included_buses.contains(&bus.id) {
                for slot in &bus.devices {
                    changed |= insert_sidechain_dep(
                        slot.sidechain_source(),
                        &mut included_tracks,
                        &mut included_buses,
                    );
                }
            } else {
                let feeds_included = included_buses.contains(&bus.output_bus)
                    || bus
                        .sends
                        .iter()
                        .any(|send| included_buses.contains(&send.target));
                if feeds_included && included_buses.insert(bus.id.clone()) {
                    changed = true;
                }
            }
        }
        for track in &project.tracks {
            if included_tracks.contains(&track.id) {
                if !track.is_frozen() {
                    for slot in &track.devices {
                        changed |= insert_sidechain_dep(
                            slot.sidechain_source(),
                            &mut included_tracks,
                            &mut included_buses,
                        );
                    }
                }
            } else {
                let feeds_included = included_buses.contains(&track.output_bus)
                    || track
                        .sends
                        .iter()
                        .any(|send| included_buses.contains(&send.target));
                if feeds_included && included_tracks.insert(track.id.clone()) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (included_tracks, included_buses)
}

fn insert_sidechain_dep(
    source: Option<&SidechainSource>,
    included_tracks: &mut BTreeSet<TrackId>,
    included_buses: &mut BTreeSet<BusId>,
) -> bool {
    match source {
        Some(SidechainSource::Track { track_id, .. }) => included_tracks.insert(track_id.clone()),
        Some(SidechainSource::Bus { bus_id }) => included_buses.insert(bus_id.clone()),
        _ => false,
    }
}

fn allocate_sink_bus_id(existing: &BTreeSet<BusId>) -> Result<BusId, EngineError> {
    let master = master_bus_id();
    for idx in 0_u32..10_000 {
        let raw = if idx == 0 {
            "bus-stem-sink".to_owned()
        } else {
            format!("bus-stem-sink-{idx}")
        };
        if let Ok(candidate) = BusId::new(raw)
            && candidate != master
            && !existing.contains(&candidate)
        {
            return Ok(candidate);
        }
    }
    Err(EngineError::Render(
        "无法为分轨隔离工程分配唯一静音汇流总线标识".to_owned(),
    ))
}
