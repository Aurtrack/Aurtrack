use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, ClipId, DEFAULT_BLOCK_SIZE, Frame, Gain, GroupId,
    MidiPitch, NodeId, NoteId, Pan, StereoSliceMut, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, Bus, BusSend, Clip,
    DeviceSlot, MixerChannel, Note, Project, Track, TrackKind,
};
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_PIANO_TRANSPARENT, PRESET_SYNTH_BASIC};

use aurtrack_engine::{
    LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair, render_offline,
};

struct CountingAlloc;

static COUNTING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_SERIAL_GUARD: Mutex<()> = Mutex::new(());

// SAFETY: 仅在委托给 `std::alloc::System` 前以无锁原子计数记录堆分配与释放，
// 完全遵守 `GlobalAlloc` 的内存布局、对齐与生命周期契约。
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: 调用方满足 `GlobalAlloc::alloc` 契约，直接委托系统分配器。
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if COUNTING_ENABLED.load(Ordering::Relaxed) {
            DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `ptr` 与 `layout` 源自同一系统分配器，直接委托系统释放。
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if COUNTING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: 调用方满足 `GlobalAlloc::alloc_zeroed` 契约，直接委托系统分配器。
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING_ENABLED.load(Ordering::Relaxed) {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `ptr` 与 `layout` 源自同一系统分配器，直接委托系统重分配。
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// 构造多轨循环工程：透明物理钢琴 + 透明减法合成器 + 轨道延迟效果器 + 辅助总线延迟 + 混音台。
///
/// 刻意设置循环终点为 `Tick(173)`（120 BPM / 48 kHz 下为 4325 帧，4325 % 64 = 37），
/// 迫使 200 个 64 帧块多次在块内精确切分循环边界，全面验证实时块路径正确性。
fn build_multitrack_loop_project() -> Result<(Project, NodeId, TrackId), Box<dyn std::error::Error>>
{
    let fx_bus_id = BusId::new("bus-delay-send")?;
    let bus_delay_node = NodeId::new("nde-bus-delay")?;
    let delay_bus = Bus::new(fx_bus_id.clone(), "DelaySend")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.6)))
        .with_device(
            DeviceSlot::node_group(bus_delay_node, GroupId::new(PRESET_FX_DELAY)?)
                .with_node_param("time_ms", 65.0)
                .with_node_param("feedback", 0.35)
                .with_node_param("mix", 0.5),
        );

    let piano_notes = vec![
        Note::new(
            NoteId::new("nte-p1")?,
            MidiPitch::new(60)?,
            Tick(0),
            Tick(80),
        )
        .with_velocity(Velocity::new(0.85)),
        Note::new(
            NoteId::new("nte-p2")?,
            MidiPitch::new(64)?,
            Tick(40),
            Tick(90),
        )
        .with_velocity(Velocity::new(0.8)),
        Note::new(
            NoteId::new("nte-p3")?,
            MidiPitch::new(67)?,
            Tick(90),
            Tick(70),
        )
        .with_velocity(Velocity::new(0.75)),
    ];
    let piano_clip = Clip::new_midi(
        ClipId::new("clp-piano")?,
        "PianoArp",
        Tick::ZERO,
        Tick(480),
        piano_notes,
    );
    let piano_delay_node = NodeId::new("nde-piano-delay")?;
    let piano_track_id = TrackId::new("trk-piano")?;
    let piano_track = Track::new(piano_track_id.clone(), "TransparentPiano", TrackKind::Midi)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.85))
                .with_pan(Pan::new(-0.25)),
        )
        .with_send(BusSend::new(fx_bus_id.clone(), Gain::new(0.3)))
        .with_device(DeviceSlot::node_group(
            NodeId::new("nde-piano")?,
            GroupId::new(PRESET_PIANO_TRANSPARENT)?,
        ))
        .with_device(
            DeviceSlot::node_group(piano_delay_node.clone(), GroupId::new(PRESET_FX_DELAY)?)
                .with_node_param("time_ms", 45.0)
                .with_node_param("feedback", 0.3)
                .with_node_param("mix", 0.25),
        )
        .with_clip(piano_clip);

    let synth_notes = vec![
        Note::new(
            NoteId::new("nte-s1")?,
            MidiPitch::new(48)?,
            Tick(0),
            Tick(150),
        )
        .with_velocity(Velocity::new(0.75)),
        Note::new(
            NoteId::new("nte-s2")?,
            MidiPitch::new(55)?,
            Tick(85),
            Tick(80),
        )
        .with_velocity(Velocity::new(0.7)),
    ];
    let synth_clip = Clip::new_midi(
        ClipId::new("clp-synth")?,
        "SynthBass",
        Tick::ZERO,
        Tick(480),
        synth_notes,
    );
    let synth_track = Track::new(TrackId::new("trk-synth")?, "BasicSynth", TrackKind::Midi)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.7))
                .with_pan(Pan::new(0.25)),
        )
        .with_send(BusSend::new(fx_bus_id, Gain::new(0.2)))
        .with_device(
            DeviceSlot::node_group(NodeId::new("nde-synth")?, GroupId::new(PRESET_SYNTH_BASIC)?)
                .with_node_param("cutoff", 1800.0)
                .with_node_param("release", 0.15),
        )
        .with_clip(synth_clip);

    let project = Project::new("realtime-loop-bench")
        .with_loop_range(true, Tick::ZERO, Tick(173))
        .with_master(MixerChannel::new().with_gain(Gain::new(0.9)))
        .with_bus(delay_bus)
        .with_track(piano_track)
        .with_track(synth_track);

    Ok((project, piano_delay_node, piano_track_id))
}

#[test]
fn realtime_zero_alloc_multitrack_loop_200_blocks() -> TestResult {
    let _guard = ALLOC_SERIAL_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let (project, delay_node_id, piano_track_id) = build_multitrack_loop_project()?;
    let media = LoadedMediaBank::new(project.sample_rate);
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;

    let delay_mix_param = session
        .device_parameters(&delay_node_id)
        .and_then(|params| params.iter().find(|p| p.key == "mix"))
        .map_or(0, |p| p.id);

    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_left = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_right = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut max_peak = 0.0_f32;
    let mut all_finite = true;
    let mut telemetry_count = 0_usize;

    // 启动严格堆分配/释放计数：200 个 64 帧循环块叠加节拍器、手势调参与遥测拉取必须 0 分配、0 释放。
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let mut observed_frame = Frame::ZERO;
    for block_idx in 0..200_usize {
        if block_idx == 10 {
            let _ = ctrl.set_metronome(true, 0.35);
        } else if block_idx == 40 {
            let _ = ctrl.set_device_param(&delay_node_id, delay_mix_param, 0.45);
        } else if block_idx == 75 {
            let _ = ctrl.trigger_metronome_click(false);
        } else if block_idx == 100 {
            let _ = ctrl.set_track_mixer(
                &piano_track_id,
                Gain::new(0.75),
                Pan::new(-0.15),
                false,
                false,
            );
        } else if block_idx == 150 {
            let _ = ctrl.set_metronome(false, 0.35);
        }

        if let Ok(slice) = StereoSliceMut::new(&mut out_left, &mut out_right) {
            renderer.process_block(slice);
        }
        for idx in 0..DEFAULT_BLOCK_SIZE {
            let l = out_left[idx];
            let r = out_right[idx];
            if !l.is_finite() || !r.is_finite() {
                all_finite = false;
            }
            max_peak = max_peak.max(l.abs()).max(r.abs());
        }
        if ctrl.poll_telemetry().is_some() {
            telemetry_count += 1;
        }
        observed_frame = ctrl.current_frame_relaxed();
    }

    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);

    assert!(all_finite, "200 个循环块输出样本必须全部有限");
    assert!(
        max_peak > 0.05,
        "多轨钢琴+合成器+延迟循环工程应产生清晰信号，实测峰值 {max_peak}"
    );
    assert_eq!(telemetry_count, 200, "每块应产出一帧无锁遥测数据");
    assert_eq!(
        observed_frame,
        renderer.transport_frame(),
        "共享原子走带游标应与渲染器末帧严格一致"
    );
    assert_eq!(
        allocs, 0,
        "音频线程 200 块循环渲染期间发生堆分配：{allocs} 次"
    );
    assert_eq!(
        deallocs, 0,
        "音频线程 200 块循环渲染期间发生堆释放：{deallocs} 次"
    );
    Ok(())
}

#[test]
fn realtime_and_offline_render_are_bit_exact_with_loop_enabled() -> TestResult {
    let _guard = ALLOC_SERIAL_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let (project, _, _) = build_multitrack_loop_project()?;
    let media = LoadedMediaBank::new(project.sample_rate);
    let total_frames = 200 * DEFAULT_BLOCK_SIZE;

    // 路径 1：实时 EngineRenderer 按 64 帧块连续渲染（启用非对齐循环边界）。
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut rt_left = vec![0.0_f32; total_frames];
    let mut rt_right = vec![0.0_f32; total_frames];
    let mut pos = 0_usize;
    while pos < total_frames {
        let end = (pos + DEFAULT_BLOCK_SIZE).min(total_frames);
        let slice = StereoSliceMut::new(&mut rt_left[pos..end], &mut rt_right[pos..end])?;
        renderer.process_block(slice);
        pos = end;
    }

    // 路径 2：离线 render_offline 渲染同一多轨循环工程。
    let offline = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total_frames as u64,
    )?;

    assert_eq!(offline.sample_rate, project.sample_rate);
    assert_eq!(offline.frames(), total_frames);
    assert!(
        offline.analysis.peak_left > 0.05 && offline.analysis.peak_right > 0.05,
        "多轨循环工程离线渲染左右声道均应有清晰信号：{:?}",
        offline.analysis
    );
    assert!(
        offline.analysis.integrated_lufs > -60.0 && offline.analysis.integrated_lufs.is_finite(),
        "离线渲染响度体检值异常：{}",
        offline.analysis.integrated_lufs
    );

    // 逐样本逐位严格比对（to_bits 确保连符号零与最低有效位均完全一致）。
    for idx in 0..total_frames {
        assert_eq!(
            rt_left[idx].to_bits(),
            offline.left[idx].to_bits(),
            "左声道第 {idx} 帧实时 ({}) 与离线 ({}) 不一致",
            rt_left[idx],
            offline.left[idx]
        );
        assert_eq!(
            rt_right[idx].to_bits(),
            offline.right[idx].to_bits(),
            "右声道第 {idx} 帧实时 ({}) 与离线 ({}) 不一致",
            rt_right[idx],
            offline.right[idx]
        );
    }
    Ok(())
}

#[test]
fn realtime_zero_alloc_with_active_automation_and_swap() -> TestResult {
    let _guard = ALLOC_SERIAL_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let (mut project, delay_node_id, piano_track_id) = build_multitrack_loop_project()?;
    let fx_bus_id = BusId::new("bus-delay-send")?;
    let mk_pt = |id: &str, tick: i64, val: f64, curve: AutomationCurve| {
        Ok::<_, Box<dyn std::error::Error>>(
            AutomationPoint::new(AutomationPointId::new(id)?, Tick(tick), val).with_curve(curve),
        )
    };
    project = project
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aut-rt-gain")?,
                AutomationTarget::TrackGain {
                    track_id: piano_track_id.clone(),
                },
            )
            .with_points(vec![
                mk_pt("apt-rg0", 0, 0.4, AutomationCurve::Linear)?,
                mk_pt("apt-rg1", 120, 0.95, AutomationCurve::Smooth)?,
            ]),
        )
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aut-rt-pan")?,
                AutomationTarget::TrackPan {
                    track_id: piano_track_id.clone(),
                },
            )
            .with_points(vec![
                mk_pt("apt-rp0", 0, -0.5, AutomationCurve::Smooth)?,
                mk_pt("apt-rp1", 160, 0.5, AutomationCurve::Linear)?,
            ]),
        )
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aut-rt-send")?,
                AutomationTarget::TrackSendGain {
                    track_id: piano_track_id,
                    target_bus_id: fx_bus_id,
                },
            )
            .with_points(vec![
                mk_pt("apt-rs0", 0, 0.1, AutomationCurve::Step)?,
                mk_pt("apt-rs1", 80, 0.4, AutomationCurve::Linear)?,
            ]),
        )
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aut-rt-mix")?,
                AutomationTarget::DeviceParam {
                    device_id: delay_node_id,
                    param_key: "mix".to_owned(),
                },
            )
            .with_points(vec![
                mk_pt("apt-rm0", 0, 0.1, AutomationCurve::Linear)?,
                mk_pt("apt-rm1", 100, 0.6, AutomationCurve::Step)?,
            ]),
        );

    let media = LoadedMediaBank::new(project.sample_rate);
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let swap_session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_left = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_right = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut pending_swap = Some(swap_session);

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    for block_idx in 0..200_usize {
        if block_idx == 64
            && let Some(next) = pending_swap.take()
        {
            // `swap_session` 在控制线程侧执行 `Box::new` 封装；暂停计数仅统计音频线程 `process_block`。
            COUNTING_ENABLED.store(false, Ordering::SeqCst);
            let _ = ctrl.swap_session(next);
            COUNTING_ENABLED.store(true, Ordering::SeqCst);
        }
        if let Ok(slice) = StereoSliceMut::new(&mut out_left, &mut out_right) {
            renderer.process_block(slice);
        }
    }

    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(allocs, 0, "自动化实时渲染与热替换期间发生堆分配：{allocs}");
    assert_eq!(
        deallocs, 0,
        "自动化实时渲染与热替换期间发生堆释放：{deallocs}"
    );
    assert_eq!(ctrl.drain_retired(), 1);
    Ok(())
}

#[test]
fn realtime_zero_alloc_with_master_devices_and_submix_bus_routing() -> TestResult {
    let _guard = ALLOC_SERIAL_GUARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let (mut project, _, _) = build_multitrack_loop_project()?;
    let fx_bus_id = BusId::new("bus-delay-send")?;
    let submix_bus_id = BusId::new("bus-submix")?;
    let master_fx_id = NodeId::new("nde-master-delay")?;

    // 上游子混音总线输出至主总线并向原 delay 总线发送；所有轨道经子混音汇聚，主总线挂载透明节点组效果器。
    let submix_bus = Bus::new(submix_bus_id.clone(), "Submix")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.85)))
        .with_send(BusSend::new(fx_bus_id.clone(), Gain::new(0.25)));
    for track in &mut project.tracks {
        track.output_bus = submix_bus_id.clone();
    }
    project = project
        .with_bus(submix_bus)
        .with_master_device(
            DeviceSlot::node_group(master_fx_id.clone(), GroupId::new(PRESET_FX_DELAY)?)
                .with_node_param("time_ms", 30.0)
                .with_node_param("feedback", 0.2)
                .with_node_param("mix", 0.15),
        )
        .with_automation_lane(
            AutomationLane::new(
                AutomationLaneId::new("aut-bus-send-rt")?,
                AutomationTarget::BusSendGain {
                    bus_id: submix_bus_id,
                    target_bus_id: fx_bus_id,
                },
            )
            .with_points(vec![
                AutomationPoint::new(AutomationPointId::new("apt-bs0")?, Tick(0), 0.15),
                AutomationPoint::new(AutomationPointId::new("apt-bs1")?, Tick(100), 0.45),
            ]),
        );

    let media = LoadedMediaBank::new(project.sample_rate);
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let master_mix_param = session
        .device_parameters(&master_fx_id)
        .and_then(|params| params.iter().find(|p| p.key == "mix"))
        .map_or(0, |p| p.id);
    let swap_session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_left = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_right = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut pending_swap = Some(swap_session);
    let mut saw_bus_peaks = false;

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    for block_idx in 0..160_usize {
        if block_idx == 32 {
            let _ = ctrl.set_device_param(&master_fx_id, master_mix_param, 0.35);
        } else if block_idx == 64
            && let Some(next) = pending_swap.take()
        {
            COUNTING_ENABLED.store(false, Ordering::SeqCst);
            let _ = ctrl.swap_session(next);
            COUNTING_ENABLED.store(true, Ordering::SeqCst);
        }
        if let Ok(slice) = StereoSliceMut::new(&mut out_left, &mut out_right) {
            renderer.process_block(slice);
        }
        if let Some(tel) = ctrl.poll_telemetry()
            && tel.bus_count == 2
            && tel.bus_peak(0).is_some_and(|p| p.0 > 0.0 || p.1 > 0.0)
            && tel.bus_peak(1).is_some_and(|p| p.0 > 0.0 || p.1 > 0.0)
        {
            saw_bus_peaks = true;
        }
    }

    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);
    assert!(saw_bus_peaks, "遥测帧应同时汇报两条总线的非零电平峰值");
    assert_eq!(
        allocs, 0,
        "多跳总线与主总线设备链实时渲染发生堆分配：{allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "多跳总线与主总线设备链实时渲染发生堆释放：{deallocs}"
    );
    assert_eq!(ctrl.drain_retired(), 1);
    Ok(())
}
