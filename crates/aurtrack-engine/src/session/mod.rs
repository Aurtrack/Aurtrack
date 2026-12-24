mod automation;
mod compile;
mod dag;
mod events;
mod pdc_plan;
mod signature;

use std::fmt;
use std::sync::Arc;

use aurtrack_core::{
    BlockProcessor, BusId, DEFAULT_BLOCK_SIZE, Frame, Latency, MidiPitch, NodeId, NoteEvent,
    ParamEvent, ParameterDescriptor, SampleRate, StereoBlock, Tempo, TempoMap, TempoPoint, Tick,
    TimeSigPoint, TimeSignature, TrackId, Velocity,
};
use aurtrack_doc::{FadeCurve, Project, TrackKind};
use aurtrack_media::DecodedAudio;

pub(crate) use self::compile::compile_isolated_track;
use self::signature::DeviceSignature;
use crate::automation::CompiledAutomationLane;
use crate::mixer::ChannelMixerState;
use crate::pdc::PdcDelayLine;
use crate::{DspBackendFactory, EngineError, LoadedMediaBank, PluginFactory};

/// 单个设备槽预分配的实时参数变更缓存容量（同 ID 参数就地覆盖，永不堆扩容）。
pub(crate) const MAX_PENDING_PARAM_EVENTS: usize = 32;

/// 单条轨道预分配的实时试听音符缓存容量（零分配）。
pub(crate) const MAX_AUDITION_EVENTS: usize = 32;

/// 实时试听音符使用的专用高位 `note_id` 掩码，确保不与时间线音符编号冲突。
pub(crate) const AUDITION_NOTE_ID_MASK: u32 = 0x8000_0000;

/// 统一轨道、总线与侧链 DAG 中的单步实时执行指令。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExecStep {
    Track(usize),
    Bus(usize),
}

/// 轨道输出或发送的目标总线索引（编译期完成解析，音频线程零字符串查找）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BusTarget {
    Master,
    Bus(usize),
}

/// 轨道时间线上已换算为精确采样帧并排序的 MIDI 音符事件。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScheduledNoteEvent {
    pub(crate) frame: Frame,
    pub(crate) is_note_on: bool,
    pub(crate) note_id: u32,
    pub(crate) pitch: MidiPitch,
    pub(crate) velocity: Velocity,
}

/// 已换算至时间线采样帧的 MIDI 表情事件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScheduledExprKind {
    Cc(u8),
    PitchBend,
}

/// 轨道时间线上已换算为精确采样帧并排序的 MIDI 表情事件（CC / 弯音）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScheduledMidiExpr {
    pub(crate) frame: Frame,
    pub(crate) kind: ScheduledExprKind,
    pub(crate) value: f32,
}

/// 轨道时间线上已换算为精确采样帧的音频素材片段。
#[derive(Debug, Clone)]
pub(crate) struct ScheduledAudioClip {
    pub(crate) start_frame: Frame,
    pub(crate) end_frame: Frame,
    pub(crate) source_offset: usize,
    pub(crate) gain: f32,
    pub(crate) fade_in_frames: u64,
    pub(crate) fade_out_frames: u64,
    pub(crate) fade_in_curve: FadeCurve,
    pub(crate) fade_out_curve: FadeCurve,
    pub(crate) reversed: bool,
    pub(crate) effective_rate: f64,
    pub(crate) loop_period_frames: Option<u64>,
    pub(crate) audio: Arc<DecodedAudio>,
}

/// 单个设备槽编译产物：封装处理器实例、结构指纹、侧链抽头、目标参数与实时参数队列。
pub(crate) struct CompiledDevice {
    pub(crate) id: NodeId,
    pub(crate) signature: DeviceSignature,
    pub(crate) bypassed: bool,
    pub(crate) latency: Latency,
    pub(crate) processor: Box<dyn BlockProcessor>,
    pub(crate) sidechain_tap_idx: Option<usize>,
    pub(crate) sidechain_pdc: PdcDelayLine,
    pub(crate) target_params: Vec<(u32, f64)>,
    pub(crate) param_automation: Vec<(u32, CompiledAutomationLane)>,
    pub(crate) pending_initial_params: bool,
    pub(crate) pending_param_events: [ParamEvent; MAX_PENDING_PARAM_EVENTS],
    pub(crate) pending_param_len: usize,
}

impl fmt::Debug for CompiledDevice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompiledDevice")
            .field("id", &self.id)
            .field("signature", &self.signature)
            .field("bypassed", &self.bypassed)
            .field("latency", &self.latency)
            .field("sidechain_tap_idx", &self.sidechain_tap_idx)
            .field("sidechain_pdc_frames", &self.sidechain_pdc.delay_frames())
            .field("target_params_len", &self.target_params.len())
            .field("param_automation_len", &self.param_automation.len())
            .finish_non_exhaustive()
    }
}

impl CompiledDevice {
    /// 音频线程零分配入队参数事件：相同 `param_id` 就地覆盖为最新手势值。
    pub(crate) fn enqueue_param_rt(&mut self, param_id: u32, value: f64) {
        if !value.is_finite() {
            return;
        }
        for (existing_id, existing_val) in &mut self.target_params {
            if *existing_id == param_id {
                *existing_val = value;
                break;
            }
        }
        for slot in &mut self.pending_param_events[..self.pending_param_len] {
            if slot.param_id == param_id {
                slot.value = value;
                return;
            }
        }
        if self.pending_param_len < MAX_PENDING_PARAM_EVENTS {
            self.pending_param_events[self.pending_param_len] = ParamEvent::new(0, param_id, value);
            self.pending_param_len += 1;
        }
    }

    pub(crate) fn find_target_param(&self, param_id: u32) -> Option<f64> {
        self.target_params
            .iter()
            .find_map(|&(id, value)| (id == param_id).then_some(value))
    }

    /// 查询指定 `param_id` 是否绑定了活跃的编译期自动化通道（零分配）。
    pub(crate) fn has_param_automation(&self, param_id: u32) -> bool {
        self.param_automation.iter().any(|(id, _)| *id == param_id)
    }
}

/// 轨道指向某条总线的发送计划与独立 PDC 延迟补偿线。
#[derive(Debug)]
pub(crate) struct CompiledSend {
    pub(crate) target: BusTarget,
    pub(crate) gain: f32,
    pub(crate) pre_fader: bool,
    pub(crate) pdc: PdcDelayLine,
}

/// 单条轨道的完整实时执行计划。
#[derive(Debug)]
pub(crate) struct CompiledTrack {
    pub(crate) id: TrackId,
    pub(crate) kind: TrackKind,
    pub(crate) is_frozen: bool,
    pub(crate) mixer: ChannelMixerState,
    pub(crate) gain_auto: Option<CompiledAutomationLane>,
    pub(crate) pan_auto: Option<CompiledAutomationLane>,
    pub(crate) mute_auto: Option<CompiledAutomationLane>,
    pub(crate) output_bus: BusTarget,
    pub(crate) output_pdc: PdcDelayLine,
    pub(crate) sends: Vec<CompiledSend>,
    pub(crate) send_gain_auto: Vec<Option<CompiledAutomationLane>>,
    pub(crate) devices: Vec<CompiledDevice>,
    pub(crate) note_events: Vec<ScheduledNoteEvent>,
    pub(crate) midi_expr_events: Vec<ScheduledMidiExpr>,
    pub(crate) audio_clips: Vec<ScheduledAudioClip>,
    pub(crate) pre_fader_tap_idx: Option<usize>,
    pub(crate) post_fader_tap_idx: Option<usize>,
    pub(crate) audition_queue: [NoteEvent; MAX_AUDITION_EVENTS],
    pub(crate) audition_len: usize,
    pub(crate) pending_all_notes_off: bool,
}

impl CompiledTrack {
    /// 音频线程零分配入队试听事件（音符、CC 或弯音）；队列满时静默丢弃以避免堆分配。
    pub(crate) fn enqueue_audition_event_rt(&mut self, event: NoteEvent) {
        if self.audition_len >= MAX_AUDITION_EVENTS {
            return;
        }
        self.audition_queue[self.audition_len] = event;
        self.audition_len += 1;
    }

    /// 音频线程零分配入队试听音符事件；队列满时静默丢弃以避免堆分配。
    pub(crate) fn enqueue_audition_rt(&mut self, pitch: MidiPitch, velocity: Velocity, on: bool) {
        let note_id = AUDITION_NOTE_ID_MASK | u32::from(pitch.as_u8());
        let event = if on {
            NoteEvent::NoteOn {
                sample_offset: 0,
                note_id,
                pitch,
                velocity,
            }
        } else {
            NoteEvent::NoteOff {
                sample_offset: 0,
                note_id,
                pitch,
            }
        };
        self.enqueue_audition_event_rt(event);
    }
}

/// 单条自定义混音总线的执行计划与预分配汇总缓冲。
#[derive(Debug)]
pub(crate) struct CompiledBus {
    pub(crate) id: BusId,
    /// 该总线在文档 `project.buses` 中的原始下标，用于保持遥测 `bus_peaks` 顺序与工程一致。
    pub(crate) project_index: usize,
    pub(crate) mixer: ChannelMixerState,
    pub(crate) gain_auto: Option<CompiledAutomationLane>,
    pub(crate) pan_auto: Option<CompiledAutomationLane>,
    pub(crate) mute_auto: Option<CompiledAutomationLane>,
    pub(crate) output_bus: BusTarget,
    pub(crate) output_pdc: PdcDelayLine,
    pub(crate) sends: Vec<CompiledSend>,
    pub(crate) send_gain_auto: Vec<Option<CompiledAutomationLane>>,
    pub(crate) devices: Vec<CompiledDevice>,
    pub(crate) post_fader_tap_idx: Option<usize>,
    pub(crate) buffer: StereoBlock,
}

/// 由控制线程编译生成的完整实时播放会话，交由音频线程独占执行。
#[derive(Debug)]
pub struct PreparedSession {
    pub(crate) sample_rate: SampleRate,
    pub(crate) tempo: Tempo,
    /// 编译期捕获的工程基础拍号。
    pub time_signature: TimeSignature,
    pub(crate) tempo_map: TempoMap,
    pub(crate) tempo_points: Vec<TempoPoint>,
    pub(crate) time_sig_points: Vec<TimeSigPoint>,
    pub(crate) loop_enabled: bool,
    pub(crate) loop_start_tick: Tick,
    pub(crate) loop_end_tick: Tick,
    pub(crate) total_ticks: Tick,
    pub(crate) loop_start: Frame,
    pub(crate) loop_end: Frame,
    pub(crate) total_frames: Frame,
    pub(crate) total_pdc_latency: Latency,
    pub(crate) master_mixer: ChannelMixerState,
    pub(crate) master_gain_auto: Option<CompiledAutomationLane>,
    pub(crate) master_pan_auto: Option<CompiledAutomationLane>,
    pub(crate) master_devices: Vec<CompiledDevice>,
    pub(crate) buses: Vec<CompiledBus>,
    pub(crate) tracks: Vec<CompiledTrack>,
    pub(crate) exec_order: Vec<ExecStep>,
    pub(crate) sidechain_taps: Vec<StereoBlock>,
}

impl PreparedSession {
    /// 在控制线程校验工程并编译全部轨道、总线、事件表、设备链与全局 PDC 延迟补偿计划。
    pub fn compile(
        project: &Project,
        media: &LoadedMediaBank,
        plugins: &dyn PluginFactory,
    ) -> Result<Self, EngineError> {
        compile::compile_session(
            project,
            media,
            plugins,
            &crate::factory::NoopDspBackendFactory,
        )
    }

    /// 在控制线程校验工程并使用指定 DSP 子块后端工厂编译完整实时播放会话。
    pub fn compile_with_dsp_backend(
        project: &Project,
        media: &LoadedMediaBank,
        plugins: &dyn PluginFactory,
        dsp_backend: &dyn DspBackendFactory,
    ) -> Result<Self, EngineError> {
        compile::compile_session(project, media, plugins, dsp_backend)
    }

    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub const fn tempo(&self) -> Tempo {
        self.tempo
    }

    pub const fn time_signature(&self) -> TimeSignature {
        self.time_signature
    }

    /// 返回预编译的速度与拍号映射表（支持实时零分配查询）。
    pub const fn tempo_map(&self) -> &TempoMap {
        &self.tempo_map
    }

    pub const fn loop_enabled(&self) -> bool {
        self.loop_enabled
    }

    pub const fn loop_start(&self) -> Frame {
        self.loop_start
    }

    pub const fn loop_end(&self) -> Frame {
        self.loop_end
    }

    pub const fn total_frames(&self) -> Frame {
        self.total_frames
    }

    /// 返回整张混音图对外呈现的总延迟补偿帧数（所有轨道/总线路径均已对齐到此值）。
    pub const fn total_pdc_latency(&self) -> Latency {
        self.total_pdc_latency
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    pub const fn bus_count(&self) -> usize {
        self.buses.len()
    }

    /// 返回按文档顺序排列的轨道 ID 列表（与 `TelemetryFrame::track_peaks` 下标一一对应）。
    pub fn track_ids(&self) -> Vec<TrackId> {
        self.tracks.iter().map(|track| track.id.clone()).collect()
    }

    /// 按稳定设备节点 ID 查询对应处理器的统一参数元数据。
    pub fn device_parameters(&self, node_id: &NodeId) -> Option<&[ParameterDescriptor]> {
        for track in &self.tracks {
            if let Some(device) = track.devices.iter().find(|dev| dev.id == *node_id) {
                return Some(device.processor.parameters());
            }
        }
        for bus in &self.buses {
            if let Some(device) = bus.devices.iter().find(|dev| dev.id == *node_id) {
                return Some(device.processor.parameters());
            }
        }
        for device in &self.master_devices {
            if device.id == *node_id {
                return Some(device.processor.parameters());
            }
        }
        None
    }

    /// 在控制线程构造引擎对时若输出采样率与编译采样率不一致，重新编译速度映射表并准备处理器与平滑器。
    pub(crate) fn reprepare_for_sample_rate(&mut self, sample_rate: SampleRate) {
        let old_rate = self.sample_rate;
        if old_rate == sample_rate {
            return;
        }
        self.sample_rate = sample_rate;
        self.tempo_map = TempoMap::compile(
            self.tempo,
            self.time_signature,
            &self.tempo_points,
            &self.time_sig_points,
            sample_rate,
        );
        self.loop_start = self.tempo_map.tick_to_frame(self.loop_start_tick);
        self.loop_end = self.tempo_map.tick_to_frame(self.loop_end_tick);
        self.total_frames = self.tempo_map.tick_to_frame(self.total_ticks);

        self.master_mixer.set_sample_rate(sample_rate);
        rescale_opt_lane(&mut self.master_gain_auto, old_rate, sample_rate);
        rescale_opt_lane(&mut self.master_pan_auto, old_rate, sample_rate);
        reprepare_devices(&mut self.master_devices, old_rate, sample_rate);

        for bus in &mut self.buses {
            bus.mixer.set_sample_rate(sample_rate);
            rescale_opt_lane(&mut bus.gain_auto, old_rate, sample_rate);
            rescale_opt_lane(&mut bus.pan_auto, old_rate, sample_rate);
            rescale_opt_lane(&mut bus.mute_auto, old_rate, sample_rate);
            for lane in &mut bus.send_gain_auto {
                rescale_opt_lane(lane, old_rate, sample_rate);
            }
            reprepare_devices(&mut bus.devices, old_rate, sample_rate);
        }
        for track in &mut self.tracks {
            track.mixer.set_sample_rate(sample_rate);
            rescale_opt_lane(&mut track.gain_auto, old_rate, sample_rate);
            rescale_opt_lane(&mut track.pan_auto, old_rate, sample_rate);
            rescale_opt_lane(&mut track.mute_auto, old_rate, sample_rate);
            for lane in &mut track.send_gain_auto {
                rescale_opt_lane(lane, old_rate, sample_rate);
            }
            for ev in &mut track.note_events {
                ev.frame = rescale_frame(ev.frame, old_rate, sample_rate);
            }
            for ev in &mut track.midi_expr_events {
                ev.frame = rescale_frame(ev.frame, old_rate, sample_rate);
            }
            for clip in &mut track.audio_clips {
                clip.start_frame = rescale_frame(clip.start_frame, old_rate, sample_rate);
                clip.end_frame = rescale_frame(clip.end_frame, old_rate, sample_rate);
                clip.fade_in_frames = rescale_u64(clip.fade_in_frames, old_rate, sample_rate);
                clip.fade_out_frames = rescale_u64(clip.fade_out_frames, old_rate, sample_rate);
                if let Some(period) = clip.loop_period_frames {
                    let clip_len = clip
                        .end_frame
                        .as_i64()
                        .saturating_sub(clip.start_frame.as_i64())
                        .max(0) as u64;
                    let scaled = rescale_u64(period, old_rate, sample_rate);
                    clip.loop_period_frames = (scaled >= 1 && scaled < clip_len).then_some(scaled);
                }
            }
            reprepare_devices(&mut track.devices, old_rate, sample_rate);
        }
    }

    /// 根据当前轨道的 `solo` / `muted` 状态刷新所有轨道的可听性目标增益。
    pub(crate) fn refresh_track_solo_state(&mut self) {
        let any_solo = self.tracks.iter().any(|track| track.mixer.solo);
        for track in &mut self.tracks {
            let audible = track.mixer.is_effectively_audible(any_solo);
            track.mixer.set_audible(audible);
        }
    }

    /// 根据当前自定义总线的 `solo` / `muted` 状态刷新所有总线的可听性目标增益。
    pub(crate) fn refresh_bus_solo_state(&mut self) {
        let any_solo = self.buses.iter().any(|bus| bus.mixer.solo);
        for bus in &mut self.buses {
            let audible = bus.mixer.is_effectively_audible(any_solo);
            bus.mixer.set_audible(audible);
        }
    }

    /// 查询是否存在处于 Solo 状态的轨道。
    pub(crate) fn any_track_solo(&self) -> bool {
        self.tracks.iter().any(|track| track.mixer.solo)
    }

    /// 查询是否存在处于 Solo 状态的自定义总线。
    pub(crate) fn any_bus_solo(&self) -> bool {
        self.buses.iter().any(|bus| bus.mixer.solo)
    }
}

fn reprepare_devices(devices: &mut [CompiledDevice], old_rate: SampleRate, new_rate: SampleRate) {
    for dev in devices {
        let _ = dev.processor.prepare(new_rate, DEFAULT_BLOCK_SIZE);
        for (_, lane) in &mut dev.param_automation {
            lane.rescale_sample_rate(old_rate, new_rate);
        }
    }
}

fn rescale_opt_lane(
    lane: &mut Option<CompiledAutomationLane>,
    old_rate: SampleRate,
    new_rate: SampleRate,
) {
    if let Some(compiled) = lane {
        compiled.rescale_sample_rate(old_rate, new_rate);
    }
}

fn rescale_frame(frame: Frame, old_rate: SampleRate, new_rate: SampleRate) -> Frame {
    let scaled = (frame.as_i64() as f64) * new_rate.as_f64() / old_rate.as_f64();
    Frame(scaled.round() as i64)
}

fn rescale_u64(frames: u64, old_rate: SampleRate, new_rate: SampleRate) -> u64 {
    let src = u128::from(old_rate.as_u32());
    if src == 0 {
        return frames;
    }
    let dst = u128::from(new_rate.as_u32());
    let scaled = (u128::from(frames) * dst + (src / 2)) / src;
    u64::try_from(scaled).unwrap_or(u64::MAX)
}
