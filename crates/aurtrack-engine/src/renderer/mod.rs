mod audio;
mod process;
mod routing;
mod scheduler;
mod swap;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use aurtrack_core::{DEFAULT_BLOCK_SIZE, Frame, Latency, SampleRate, StereoSliceMut};

pub(crate) use self::audio::mix_audio_clips;
pub(crate) use self::process::ScratchBuffers;
use self::process::{SegmentPeaks, SegmentSpec, render_segment};
pub(crate) use self::scheduler::{collect_track_notes, run_device_chain};
use crate::control::{EngineControl, RendererChannels, TelemetryFrame, create_channel_pair};
use crate::metronome::MetronomeState;
use crate::{EngineError, PreparedSession};

/// 音频线程独占持有的多轨立体声实时渲染器（`Send + !Sync`，禁止跨线程共享写）。
///
/// 全程零堆分配、零堆释放、零锁、零日志、零 panic，并支持循环边界块内精确切分。
pub struct EngineRenderer {
    session: Box<PreparedSession>,
    channels: RendererChannels,
    scratch: ScratchBuffers,
    metronome: MetronomeState,
    transport_frame_atomic: Arc<AtomicI64>,
    sample_rate: SampleRate,
    transport_frame: Frame,
    is_playing: bool,
    loop_enabled: bool,
    loop_start: Frame,
    loop_end: Frame,
}

impl fmt::Debug for EngineRenderer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EngineRenderer")
            .field("sample_rate", &self.sample_rate)
            .field("transport_frame", &self.transport_frame)
            .field("is_playing", &self.is_playing)
            .field("loop_enabled", &self.loop_enabled)
            .field("loop_start", &self.loop_start)
            .field("loop_end", &self.loop_end)
            .field("track_count", &self.session.track_count())
            .finish_non_exhaustive()
    }
}

/// 构造一对无锁通信的控制端 `EngineControl` 与音频线程独占端 `EngineRenderer`。
pub fn create_engine_pair(
    mut session: PreparedSession,
    sample_rate: SampleRate,
) -> (EngineControl, EngineRenderer) {
    session.reprepare_for_sample_rate(sample_rate);
    let transport_frame_atomic = Arc::new(AtomicI64::new(0));
    let (control, channels) = create_channel_pair(Arc::clone(&transport_frame_atomic), sample_rate);
    let loop_enabled = session.loop_enabled;
    let loop_start = session.loop_start;
    let loop_end = session.loop_end;
    let renderer = EngineRenderer {
        session: Box::new(session),
        channels,
        scratch: ScratchBuffers::allocate(),
        metronome: MetronomeState::new(sample_rate),
        transport_frame_atomic,
        sample_rate,
        transport_frame: Frame::ZERO,
        is_playing: false,
        loop_enabled,
        loop_start,
        loop_end,
    };
    (control, renderer)
}

impl EngineRenderer {
    /// 音频线程核心块渲染入口：消费无锁控制消息、执行循环精确切分与多轨混音，并推送电平遥测。
    pub fn process_block(&mut self, mut output: StereoSliceMut<'_>) {
        self.drain_commands();

        let total_frames = output.frames();
        if total_frames == 0 {
            self.sync_transport_frame_atomic();
            return;
        }

        let mut peaks = SegmentPeaks::empty(self.session.track_count(), self.session.bus_count());
        let (out_left, out_right) = output.channels_mut();
        let mut rendered = 0_usize;

        while rendered < total_frames {
            let max_chunk = (total_frames - rendered).min(DEFAULT_BLOCK_SIZE);
            let (seg_len, wrapped) = self.plan_segment(max_chunk);
            let seg_start = self.transport_frame;

            let live_tempo = self.session.tempo_map.bpm_at_frame(seg_start);
            let spec = SegmentSpec {
                sample_rate: self.sample_rate,
                tempo: live_tempo,
                seg_start,
                seg_len,
                is_playing: self.is_playing,
                any_track_solo: self.session.any_track_solo(),
                any_bus_solo: self.session.any_bus_solo(),
            };
            render_segment(
                &mut self.session,
                &mut self.scratch,
                &mut self.metronome,
                spec,
                &mut out_left[rendered..rendered + seg_len],
                &mut out_right[rendered..rendered + seg_len],
                &mut peaks,
            );

            if self.is_playing {
                if wrapped {
                    self.transport_frame = self.loop_start;
                    self.metronome.reset_cursor();
                    self.sync_transport_frame_atomic();
                    // 循环回绕时向全部轨发出 `AllNotesOff`，保证紧随其后的循环起点音符不冲突、不挂死音。
                    self.schedule_all_notes_off();
                } else {
                    self.transport_frame =
                        self.transport_frame.saturating_add(Frame(seg_len as i64));
                }
            }

            rendered += seg_len;
        }

        self.sync_transport_frame_atomic();
        self.push_meter_tap(out_left, out_right);
        self.publish_telemetry(&peaks);
    }

    /// 便捷切片入口：校对左右声道等长后委托给 `process_block`。
    pub fn process_slices(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), EngineError> {
        let slice = StereoSliceMut::new(left, right)?;
        self.process_block(slice);
        Ok(())
    }

    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub const fn transport_frame(&self) -> Frame {
        self.transport_frame
    }

    pub const fn is_playing(&self) -> bool {
        self.is_playing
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

    pub const fn total_pdc_latency(&self) -> Latency {
        self.session.total_pdc_latency()
    }

    /// 计算下一个子段长度及结束后是否触发循环回绕；循环游标越界时先回绕再切分。
    fn plan_segment(&mut self, max_chunk: usize) -> (usize, bool) {
        if !self.is_playing {
            return (max_chunk, false);
        }
        let loop_active = self.loop_enabled && self.loop_end > self.loop_start;
        if !loop_active {
            return (max_chunk, false);
        }

        if self.transport_frame >= self.loop_end {
            self.transport_frame = self.loop_start;
            self.metronome.reset_cursor();
            self.sync_transport_frame_atomic();
            self.schedule_all_notes_off();
        }

        let frames_to_end = (self.loop_end.as_i64() - self.transport_frame.as_i64()) as usize;
        if frames_to_end <= max_chunk {
            (frames_to_end.max(1), true)
        } else {
            (max_chunk, false)
        }
    }

    /// 以 `Release` 内存序将当前走带帧同步到共享原子游标（无锁、零分配）。
    #[inline]
    pub(super) fn sync_transport_frame_atomic(&self) {
        self.transport_frame_atomic
            .store(self.transport_frame.as_i64(), Ordering::Release);
    }

    /// 将主输出立体声帧非阻塞写入无锁计量环缓冲；队列已满时立即静默中止，绝不分配、阻塞或 panic。
    fn push_meter_tap(&mut self, left: &[f32], right: &[f32]) {
        let frames = left.len().min(right.len());
        for idx in 0..frames {
            if self
                .channels
                .meter_tx
                .push((left[idx], right[idx]))
                .is_err()
            {
                break;
            }
        }
    }

    fn publish_telemetry(&mut self, peaks: &SegmentPeaks) {
        let mut frame = TelemetryFrame::empty();
        frame.transport_frame = self.transport_frame;
        frame.is_playing = self.is_playing;
        frame.master_peak = peaks.master;
        frame.track_count = peaks.track_count;
        frame.track_peaks = peaks.tracks;
        frame.bus_count = peaks.bus_count;
        frame.bus_peaks = peaks.buses;
        // 遥测通道为有损最新值流：若 UI 未及时拉取导致满队列则静默丢弃，绝不阻塞音频线程。
        let _ = self.channels.telemetry_tx.push(frame);
    }
}
