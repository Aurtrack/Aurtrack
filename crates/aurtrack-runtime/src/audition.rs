use std::fmt;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use aurtrack_core::{MidiPitch, TrackId, Velocity};
use aurtrack_engine::EngineControl;

/// 试听定时释音队列容量上限，避免短时间高频触发造成内存或事件积压。
const MAX_SCHEDULED_NOTE_OFFS: usize = 64;

#[derive(Debug, Clone)]
struct PendingNoteOff {
    deadline: Instant,
    track_id: TrackId,
    pitch: MidiPitch,
}

#[derive(Debug, Default)]
struct SchedulerState {
    pending: Vec<PendingNoteOff>,
    shutdown: bool,
}

/// 单线程有界试听释音调度器：替代“每个音符起一条线程”的脆弱模型，彻底杜绝线程泄漏。
///
/// 调度线程在首次安排定时释音时惰性拉起，仅通过控制平面互斥锁访问 `EngineControl`
/// 的无锁写端，绝不阻塞音频回调线程；对象析构时立即唤醒并优雅回收线程。
pub(crate) struct AuditionScheduler {
    control: Arc<Mutex<EngineControl>>,
    shared: Arc<(Mutex<SchedulerState>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for AuditionScheduler {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pending_count = self.shared.0.lock().map_or(0, |state| state.pending.len());
        formatter
            .debug_struct("AuditionScheduler")
            .field("worker_started", &self.worker.is_some())
            .field("pending_count", &pending_count)
            .finish_non_exhaustive()
    }
}

impl AuditionScheduler {
    pub(crate) fn new(control: Arc<Mutex<EngineControl>>) -> Self {
        Self {
            control,
            shared: Arc::new((Mutex::new(SchedulerState::default()), Condvar::new())),
            worker: None,
        }
    }

    /// 安排指定轨道与音高在 `delay` 之后自动发送 `NoteOff`。
    ///
    /// 若同一轨道同音高已存在待执行释音，直接续期覆盖，避免旧定时器提前切断新触发的音符。
    pub(crate) fn schedule_note_off(
        &mut self,
        track_id: TrackId,
        pitch: MidiPitch,
        delay: Duration,
    ) {
        self.ensure_worker_started();

        let deadline = Instant::now() + delay;
        let evicted = {
            let Ok(mut state) = self.shared.0.lock() else {
                return;
            };
            if state.shutdown {
                return;
            }
            // 同轨道同音高覆盖旧释音时间，避免连击同一琴键时前一次释音截断后一次发声。
            state
                .pending
                .retain(|item| item.track_id != track_id || item.pitch != pitch);

            let mut dropped = None;
            if state.pending.len() >= MAX_SCHEDULED_NOTE_OFFS
                && let Some((oldest_idx, _)) = state
                    .pending
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, item)| item.deadline)
            {
                dropped = Some(state.pending.swap_remove(oldest_idx));
            }
            state.pending.push(PendingNoteOff {
                deadline,
                track_id,
                pitch,
            });
            self.shared.1.notify_one();
            dropped
        };

        // 若队列已满，立即在控制线程冲刷最旧音符的释音，防止挂死音。
        if let Some(item) = evicted {
            send_note_off(&self.control, &item.track_id, item.pitch);
        }
    }

    /// 取消全部待执行的定时释音（通常在 `transport.stop` 或切换工程时调用）。
    pub(crate) fn cancel_all(&self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.pending.clear();
            self.shared.1.notify_one();
        }
    }

    fn ensure_worker_started(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let control = Arc::clone(&self.control);
        if let Ok(handle) = thread::Builder::new()
            .name("aurtrack-audition-timer".to_owned())
            .spawn(move || scheduler_loop(&shared, &control))
        {
            self.worker = Some(handle);
        }
    }
}

impl Drop for AuditionScheduler {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.shutdown = true;
            state.pending.clear();
            self.shared.1.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn scheduler_loop(shared: &(Mutex<SchedulerState>, Condvar), control: &Mutex<EngineControl>) {
    let (lock, condvar) = shared;
    let Ok(mut state) = lock.lock() else {
        return;
    };

    loop {
        if state.shutdown {
            return;
        }

        let now = Instant::now();
        let due = drain_due_items(&mut state.pending, now);
        if !due.is_empty() {
            drop(state);
            for item in due {
                send_note_off(control, &item.track_id, item.pitch);
            }
            let Ok(relocked) = lock.lock() else {
                return;
            };
            state = relocked;
            continue;
        }

        let next_deadline = state.pending.iter().map(|item| item.deadline).min();
        state = match next_deadline {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(now);
                match condvar.wait_timeout(state, wait) {
                    Ok((guard, _)) => guard,
                    Err(_) => return,
                }
            },
            None => match condvar.wait(state) {
                Ok(guard) => guard,
                Err(_) => return,
            },
        };
    }
}

fn drain_due_items(pending: &mut Vec<PendingNoteOff>, now: Instant) -> Vec<PendingNoteOff> {
    let mut due = Vec::new();
    let mut index = 0;
    while index < pending.len() {
        if pending[index].deadline <= now {
            due.push(pending.swap_remove(index));
        } else {
            index += 1;
        }
    }
    due
}

fn send_note_off(control: &Mutex<EngineControl>, track_id: &TrackId, pitch: MidiPitch) {
    if let Ok(mut guard) = control.lock() {
        let _ = guard.audition_note(track_id, pitch, Velocity::new(0.0), false);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use aurtrack_core::{
        DEFAULT_BLOCK_SIZE, MidiPitch, SampleRate, StereoBlock, TrackId, Velocity,
    };
    use aurtrack_doc::{DeviceSlot, Project, Track, TrackKind};
    use aurtrack_engine::{
        LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair,
    };
    use aurtrack_graph::PRESET_SYNTH_BASIC;

    use super::AuditionScheduler;

    #[test]
    fn scheduler_delivers_note_off_and_drops_cleanly() {
        let track_id = TrackId::generate();
        let node_id = aurtrack_core::NodeId::generate();
        let Ok(group_id) = aurtrack_core::GroupId::new(PRESET_SYNTH_BASIC) else {
            panic!("构造内置合成器组 ID 失败");
        };
        let project = Project::new("AuditionTest").with_track(
            Track::new(track_id.clone(), "Synth", TrackKind::Midi)
                .with_device(DeviceSlot::node_group(node_id, group_id)),
        );
        let bank = LoadedMediaBank::new(SampleRate::DEFAULT);
        let Ok(session) = PreparedSession::compile(&project, &bank, &NoopPluginFactory) else {
            panic!("编译试听测试会话失败");
        };
        let (control, mut renderer) = create_engine_pair(session, SampleRate::DEFAULT);
        let shared_control = Arc::new(Mutex::new(control));

        {
            let mut scheduler = AuditionScheduler::new(Arc::clone(&shared_control));
            if let Ok(mut guard) = shared_control.lock() {
                let _ = guard.audition_note(&track_id, MidiPitch::A4, Velocity::new(0.9), true);
            }
            scheduler.schedule_note_off(track_id.clone(), MidiPitch::A4, Duration::from_millis(25));

            // 触发 NoteOn 后立即渲染若干块应有明显音频能量。
            let mut block = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
            let mut onset_peak = 0.0_f32;
            for _ in 0..8 {
                renderer.process_block(block.as_slice_mut());
                onset_peak = onset_peak.max(block.peak().0).max(block.peak().1);
            }
            assert!(
                onset_peak > 0.05,
                "试听 NoteOn 应产生有效信号，实测 {onset_peak}"
            );

            // 轮询等待定时 NoteOff 投递并走完合成器释音包络（兼容高负载 CI 调度抖动），确认最终归于静音。
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut tail_peak = f32::MAX;
            while Instant::now() < deadline {
                for _ in 0..32 {
                    renderer.process_block(block.as_slice_mut());
                    tail_peak = block.peak().0.max(block.peak().1);
                }
                if tail_peak < 1.0e-3 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                tail_peak < 1.0e-3,
                "定时 NoteOff 后释音应衰减归零，实测尾音峰值 {tail_peak}"
            );

            // 再安排一个长延时释音，验证 `Drop` 不会苦等延时，而是立即唤醒退出。
            let start_drop = Instant::now();
            scheduler.schedule_note_off(track_id, MidiPitch::C4, Duration::from_secs(30));
            drop(scheduler);
            assert!(
                start_drop.elapsed() < Duration::from_secs(2),
                "AuditionScheduler 析构应立即退出，不应等待未到期定时器"
            );
        }
    }
}
