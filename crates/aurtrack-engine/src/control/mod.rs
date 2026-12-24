mod command;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use aurtrack_core::{
    BlockProcessor, BusId, Frame, Gain, MidiPitch, NodeId, Pan, SampleRate, TrackId, Velocity,
    safe_clamp_f32,
};
use rtrb::{Consumer, Producer, RingBuffer};

pub use self::command::ControlMessage;
pub(crate) use self::command::{InlineId, RealtimeCommand};

use crate::metering::{LiveMeterSnapshot, RealtimeMeterAnalyzer};
use crate::{EngineError, PreparedSession};

/// 单帧电平遥测最多携带的轨道峰值槽位数（固定栈数组，零堆分配）。
pub const MAX_TELEMETRY_TRACKS: usize = 64;

/// 单帧电平遥测最多携带的自定义总线峰值槽位数（固定栈数组，零堆分配）。
pub const MAX_TELEMETRY_BUSES: usize = 32;

/// 控制线程 -> 音频线程无锁命令队列默认容量。
pub const DEFAULT_CONTROL_QUEUE_CAPACITY: usize = 1024;

/// 音频线程 -> 控制线程无锁遥测队列默认容量。
pub const DEFAULT_TELEMETRY_QUEUE_CAPACITY: usize = 256;

/// 音频线程 -> 控制线程旧资源回收队列默认容量。
pub const DEFAULT_RETIRED_QUEUE_CAPACITY: usize = 64;

/// 音频线程 -> 控制线程主输出实时计量采样环缓冲默认容量（立体声帧对）。
pub const DEFAULT_METER_TAP_CAPACITY: usize = 8192;

/// 音频线程向控制/UI 线程单向推送的走带与立体声电平遥测帧（全栈布局，零堆分配）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TelemetryFrame {
    pub transport_frame: Frame,
    pub is_playing: bool,
    pub master_peak: (f32, f32),
    pub track_count: usize,
    pub track_peaks: [(f32, f32); MAX_TELEMETRY_TRACKS],
    pub bus_count: usize,
    pub bus_peaks: [(f32, f32); MAX_TELEMETRY_BUSES],
}

impl TelemetryFrame {
    pub const fn empty() -> Self {
        Self {
            transport_frame: Frame::ZERO,
            is_playing: false,
            master_peak: (0.0, 0.0),
            track_count: 0,
            track_peaks: [(0.0, 0.0); MAX_TELEMETRY_TRACKS],
            bus_count: 0,
            bus_peaks: [(0.0, 0.0); MAX_TELEMETRY_BUSES],
        }
    }

    /// 安全按轨道索引读取本帧遥测立体声峰值。
    pub fn track_peak(&self, index: usize) -> Option<(f32, f32)> {
        if index < self.track_count && index < MAX_TELEMETRY_TRACKS {
            Some(self.track_peaks[index])
        } else {
            None
        }
    }

    /// 安全按工程总线顺序索引读取本帧遥测立体声峰值。
    pub fn bus_peak(&self, index: usize) -> Option<(f32, f32)> {
        if index < self.bus_count && index < MAX_TELEMETRY_BUSES {
            Some(self.bus_peaks[index])
        } else {
            None
        }
    }
}

impl Default for TelemetryFrame {
    fn default() -> Self {
        Self::empty()
    }
}

/// 音频线程退回给控制线程异步释放的堆对象，彻底避免音频回调触发 `dealloc`。
#[non_exhaustive]
pub enum RetiredResource {
    Session(Box<PreparedSession>),
    Processor(Box<dyn BlockProcessor>),
}

impl fmt::Debug for RetiredResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(session) => formatter
                .debug_tuple("RetiredResource::Session")
                .field(&session.track_count())
                .finish(),
            Self::Processor(_) => formatter
                .debug_tuple("RetiredResource::Processor")
                .finish_non_exhaustive(),
        }
    }
}

/// 引擎控制端句柄（由控制线程 / UI 后端持有），通过无锁 SPSC 环缓冲与音频线程通信。
pub struct EngineControl {
    command_tx: Producer<RealtimeCommand>,
    telemetry_rx: Consumer<TelemetryFrame>,
    retired_rx: Consumer<RetiredResource>,
    meter_rx: Consumer<(f32, f32)>,
    meter_analyzer: RealtimeMeterAnalyzer,
    latest_telemetry: Option<TelemetryFrame>,
    transport_frame_atomic: Arc<AtomicI64>,
}

impl fmt::Debug for EngineControl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EngineControl")
            .field("command_slots_free", &self.command_tx.slots())
            .field("telemetry_pending", &self.telemetry_rx.slots())
            .field("retired_pending", &self.retired_rx.slots())
            .field("meter_pending", &self.meter_rx.slots())
            .field("transport_frame", &self.current_frame_relaxed())
            .finish_non_exhaustive()
    }
}

impl EngineControl {
    /// 发送任意控制消息到音频线程；发送 `SwapSession` 前会自动清理旧回收队列防止积压。
    pub fn send(&mut self, message: ControlMessage) -> Result<(), EngineError> {
        if matches!(message, ControlMessage::SwapSession(_)) {
            let _ = self.drain_retired();
        }
        let command = RealtimeCommand::from_control(message)?;
        self.push_command(command)
    }

    pub fn play(&mut self) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::Play)
    }

    pub fn stop(&mut self) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::Stop)
    }

    pub fn seek(&mut self, frame: Frame) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::Seek(frame))
    }

    pub fn set_loop(&mut self, enabled: bool, start: Frame, end: Frame) -> Result<(), EngineError> {
        if enabled && end <= start {
            return Err(EngineError::InvalidConfig(format!(
                "启用的循环区间非法：起帧 {} 不小于终帧 {}",
                start.as_i64(),
                end.as_i64()
            )));
        }
        self.push_command(RealtimeCommand::SetLoop {
            enabled,
            start,
            end,
        })
    }

    pub fn set_track_mixer(
        &mut self,
        track_id: &TrackId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    ) -> Result<(), EngineError> {
        let track_id = InlineId::try_from_str(track_id.as_str())?;
        self.push_command(RealtimeCommand::SetTrackMixer {
            track_id,
            gain,
            pan,
            muted,
            solo,
        })
    }

    pub fn set_bus_mixer(
        &mut self,
        bus_id: &BusId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    ) -> Result<(), EngineError> {
        let bus_id = InlineId::try_from_str(bus_id.as_str())?;
        self.push_command(RealtimeCommand::SetBusMixer {
            bus_id,
            gain,
            pan,
            muted,
            solo,
        })
    }

    pub fn set_master_gain(&mut self, gain: Gain) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::SetMasterGain(gain))
    }

    pub fn set_master_mixer(
        &mut self,
        gain: Gain,
        pan: Pan,
        muted: bool,
    ) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::SetMasterMixer { gain, pan, muted })
    }

    pub fn set_device_param(
        &mut self,
        node_id: &NodeId,
        param_id: u32,
        value: f64,
    ) -> Result<(), EngineError> {
        if !value.is_finite() {
            return Err(EngineError::InvalidConfig(format!(
                "设备参数 `{node_id}#{param_id}` 不是有限数：{value}"
            )));
        }
        let node_id = InlineId::try_from_str(node_id.as_str())?;
        self.push_command(RealtimeCommand::SetDeviceParam {
            node_id,
            param_id,
            value,
        })
    }

    pub fn audition_note(
        &mut self,
        track_id: &TrackId,
        pitch: MidiPitch,
        velocity: Velocity,
        on: bool,
    ) -> Result<(), EngineError> {
        let track_id = InlineId::try_from_str(track_id.as_str())?;
        self.push_command(RealtimeCommand::AuditionNote {
            track_id,
            pitch,
            velocity,
            on,
        })
    }

    /// 向指定轨道发送实时 MIDI CC 控制变更（暂停态同样生效，控制器号掩码至 `0..=127`，数值钳位至 `0.0..=1.0`）。
    pub fn audition_midi_cc(
        &mut self,
        track_id: &TrackId,
        controller: u8,
        value: f32,
    ) -> Result<(), EngineError> {
        let track_id = InlineId::try_from_str(track_id.as_str())?;
        self.push_command(RealtimeCommand::AuditionMidiCc {
            track_id,
            controller: controller & 0x7F,
            value: safe_clamp_f32(value, 0.0, 1.0),
        })
    }

    /// 向指定轨道发送实时 MIDI 弯音事件（暂停态同样生效，数值钳位至 `-1.0..=1.0`，非有限值归中）。
    pub fn audition_pitch_bend(
        &mut self,
        track_id: &TrackId,
        value: f32,
    ) -> Result<(), EngineError> {
        let track_id = InlineId::try_from_str(track_id.as_str())?;
        self.push_command(RealtimeCommand::AuditionPitchBend {
            track_id,
            value: safe_clamp_f32(value, -1.0, 1.0),
        })
    }

    /// 配置内置节拍器开关与输出增益（增益自动钳位到 `0.0..=1.0`，非有限值归零）。
    pub fn set_metronome(&mut self, enabled: bool, gain: f32) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::SetMetronome {
            enabled,
            gain: safe_clamp_f32(gain, 0.0, 1.0),
        })
    }

    /// 触发单次节拍器滴答音（不受启用开关与播放态限制，适用于录前预备拍）。
    pub fn trigger_metronome_click(&mut self, accent: bool) -> Result<(), EngineError> {
        self.push_command(RealtimeCommand::TriggerMetronomeClick { accent })
    }

    /// 返回与音频线程共享的原子走带帧游标（音频线程以 `Release` 写入）。
    pub fn transport_frame_atomic(&self) -> Arc<AtomicI64> {
        Arc::clone(&self.transport_frame_atomic)
    }

    /// 以 `Relaxed` 内存序快速读取音频线程最近公布的走带帧位置。
    pub fn current_frame_relaxed(&self) -> Frame {
        Frame(self.transport_frame_atomic.load(Ordering::Relaxed))
    }

    /// 原子热替换播放会话，同时自动回收之前退回的旧会话资源。
    pub fn swap_session(&mut self, session: PreparedSession) -> Result<(), EngineError> {
        let _ = self.drain_retired();
        self.push_command(RealtimeCommand::SwapSession(Box::new(session)))
    }

    /// 排空遥测队列并返回最新一帧电平/走带快照；若期间无新帧则返回 `None`。
    pub fn poll_telemetry(&mut self) -> Option<TelemetryFrame> {
        let mut newest = None;
        while let Ok(frame) = self.telemetry_rx.pop() {
            newest = Some(frame);
        }
        if let Some(frame) = newest {
            self.latest_telemetry = Some(frame);
        }
        newest
    }

    /// 刷新遥测队列并返回最近一次已知的遥测帧。
    pub fn latest_telemetry(&mut self) -> Option<TelemetryFrame> {
        let _ = self.poll_telemetry();
        self.latest_telemetry
    }

    /// 排空主输出无锁采样环缓冲并计算最新 LUFS、立体声相关性与 24 段频谱快照。
    ///
    /// 若本轮期间无新音频样本到达（如引擎停止或空闲），将对频谱条执行平滑衰减并返回最新快照。
    pub fn poll_meter_snapshot(&mut self) -> LiveMeterSnapshot {
        let mut received = false;
        while let Ok((left, right)) = self.meter_rx.pop() {
            self.meter_analyzer.push_sample(left, right);
            received = true;
        }
        self.meter_analyzer.update_and_snapshot(received)
    }

    /// 重置实时响度积分/瞬时/短时累计器并清空频谱保持值。
    pub fn reset_loudness_meter(&mut self) {
        while self.meter_rx.pop().is_ok() {}
        self.meter_analyzer.reset();
    }

    /// 当采样率变化时重建实时计量分析器（K-加权滤波器、100 ms 子块长度与 FFT 频段映射）。
    pub fn set_meter_sample_rate(&mut self, sample_rate: SampleRate) {
        if self.meter_analyzer.sample_rate() != sample_rate {
            while self.meter_rx.pop().is_ok() {}
            self.meter_analyzer = RealtimeMeterAnalyzer::new(sample_rate);
        }
    }

    /// 在控制线程集中释放所有由音频线程退回的旧会话与旧处理器，返回回收数量。
    pub fn drain_retired(&mut self) -> usize {
        let mut count = 0_usize;
        while let Ok(resource) = self.retired_rx.pop() {
            drop(resource);
            count += 1;
        }
        count
    }

    fn push_command(&mut self, command: RealtimeCommand) -> Result<(), EngineError> {
        self.command_tx
            .push(command)
            .map_err(|_| EngineError::ChannelFull("控制命令队列"))
    }
}

/// 供 `EngineRenderer` 独占持有的音频端无锁通道集合。
pub(crate) struct RendererChannels {
    pub(crate) command_rx: Consumer<RealtimeCommand>,
    pub(crate) telemetry_tx: Producer<TelemetryFrame>,
    pub(crate) retired_tx: Producer<RetiredResource>,
    pub(crate) meter_tx: Producer<(f32, f32)>,
}

/// 构造一对无锁 SPSC 控制/遥测/回收/主输出采样通道，并绑定共享原子走带帧游标。
pub(crate) fn create_channel_pair(
    transport_frame_atomic: Arc<AtomicI64>,
    sample_rate: SampleRate,
) -> (EngineControl, RendererChannels) {
    let (command_tx, command_rx) = RingBuffer::new(DEFAULT_CONTROL_QUEUE_CAPACITY);
    let (telemetry_tx, telemetry_rx) = RingBuffer::new(DEFAULT_TELEMETRY_QUEUE_CAPACITY);
    let (retired_tx, retired_rx) = RingBuffer::new(DEFAULT_RETIRED_QUEUE_CAPACITY);
    let (meter_tx, meter_rx) = RingBuffer::new(DEFAULT_METER_TAP_CAPACITY);

    let control = EngineControl {
        command_tx,
        telemetry_rx,
        retired_rx,
        meter_rx,
        meter_analyzer: RealtimeMeterAnalyzer::new(sample_rate),
        latest_telemetry: None,
        transport_frame_atomic,
    };
    let renderer = RendererChannels {
        command_rx,
        telemetry_tx,
        retired_tx,
        meter_tx,
    };
    (control, renderer)
}
