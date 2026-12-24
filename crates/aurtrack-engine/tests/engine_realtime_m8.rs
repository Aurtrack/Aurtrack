use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aurtrack_core::{
    ClipId, DEFAULT_BLOCK_SIZE, GroupId, MidiExpressionId, MidiPitch, NodeId, NoteId, SampleRate,
    StereoSliceMut, Tempo, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, MidiExpressionPoint, Note, Project, Track, TrackKind,
};
use aurtrack_engine::{LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair};
use aurtrack_graph::{PRESET_DRUM_KIT, PRESET_PIANO_TRANSPARENT};

struct CountingAlloc;

static COUNTING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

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

fn build_drum_track() -> Result<Track, Box<dyn std::error::Error>> {
    let drum_notes = vec![
        Note::new(
            NoteId::new("nte-rt8-kick")?,
            MidiPitch::new(36)?,
            Tick::ZERO,
            Tick(80),
        )
        .with_velocity(Velocity::new(0.95)),
        Note::new(
            NoteId::new("nte-rt8-snare")?,
            MidiPitch::new(38)?,
            Tick(120),
            Tick(80),
        )
        .with_velocity(Velocity::new(0.9)),
        Note::new(
            NoteId::new("nte-rt8-chat")?,
            MidiPitch::new(42)?,
            Tick(240),
            Tick(60),
        )
        .with_velocity(Velocity::new(0.85)),
        Note::new(
            NoteId::new("nte-rt8-ohat")?,
            MidiPitch::new(46)?,
            Tick(360),
            Tick(120),
        )
        .with_velocity(Velocity::new(0.85)),
    ];
    Ok(
        Track::new(TrackId::new("trk-rt8-drum")?, "DrumKit", TrackKind::Midi)
            .with_device(DeviceSlot::node_group(
                NodeId::new("nde-rt8-drum")?,
                GroupId::new(PRESET_DRUM_KIT)?,
            ))
            .with_clip(Clip::new_midi(
                ClipId::new("clp-rt8-drum")?,
                "Drums",
                Tick::ZERO,
                Tick(960),
                drum_notes,
            )),
    )
}

fn build_piano_track() -> Result<(Track, TrackId), Box<dyn std::error::Error>> {
    let piano_id = TrackId::new("trk-rt8-piano")?;
    let notes = vec![
        Note::new(
            NoteId::new("nte-rt8-c4")?,
            MidiPitch::C4,
            Tick::ZERO,
            Tick(160),
        )
        .with_velocity(Velocity::new(0.85)),
        Note::new(
            NoteId::new("nte-rt8-e4")?,
            MidiPitch::new(64)?,
            Tick(200),
            Tick(200),
        )
        .with_velocity(Velocity::new(0.8)),
    ];
    let exprs = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-rt8-sus-on")?, Tick(80), 64, 1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-rt8-pb1")?, Tick(180), 0.75),
        MidiExpressionPoint::cc(
            MidiExpressionId::new("mex-rt8-sus-off")?,
            Tick(320),
            64,
            0.0,
        ),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-rt8-pb2")?, Tick(400), -0.5),
    ];
    let track = Track::new(piano_id.clone(), "Piano", TrackKind::Midi)
        .with_device(DeviceSlot::node_group(
            NodeId::new("nde-rt8-piano")?,
            GroupId::new(PRESET_PIANO_TRANSPARENT)?,
        ))
        .with_clip(Clip::new(
            ClipId::new("clp-rt8-piano")?,
            "PianoExpr",
            Tick::ZERO,
            Tick(960),
            ClipContent::midi(notes).with_cc_events(exprs),
        ));
    Ok((track, piano_id))
}

#[test]
fn realtime_zero_alloc_m8_drum_kit_piano_sustain_pitch_bend_and_live_audition() -> TestResult {
    let drum_track = build_drum_track()?;
    let (piano_track, piano_id) = build_piano_track()?;
    let project = Project::new("m8-realtime-zero-alloc")
        .with_sample_rate(SampleRate::DEFAULT)
        .with_tempo(Tempo::new(120.0)?)
        .with_track(drum_track)
        .with_track(piano_track);
    let media = LoadedMediaBank::new(project.sample_rate);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_left = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_right = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut max_peak = 0.0_f32;
    let mut all_finite = true;

    let g4 = MidiPitch::new(67)?;

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);
    for block in 0..200_usize {
        match block {
            20 => {
                let _ = ctrl.audition_midi_cc(&piano_id, 64, 1.0);
            },
            40 => {
                let _ = ctrl.audition_pitch_bend(&piano_id, 0.5);
            },
            60 => {
                let _ = ctrl.audition_note(&piano_id, g4, Velocity::new(0.75), true);
            },
            90 => {
                let _ = ctrl.audition_note(&piano_id, g4, Velocity::new(0.0), false);
            },
            120 => {
                let _ = ctrl.audition_pitch_bend(&piano_id, -0.25);
            },
            150 => {
                let _ = ctrl.audition_midi_cc(&piano_id, 64, 0.0);
            },
            170 => {
                let _ = ctrl.audition_pitch_bend(&piano_id, 0.0);
            },
            _ => {},
        }
        if let Ok(slice) = StereoSliceMut::new(&mut out_left, &mut out_right) {
            renderer.process_block(slice);
        }
        for i in 0..DEFAULT_BLOCK_SIZE {
            let (l, r) = (out_left[i], out_right[i]);
            if !l.is_finite() || !r.is_finite() {
                all_finite = false;
            }
            max_peak = max_peak.max(l.abs()).max(r.abs());
        }
        let _ = ctrl.poll_telemetry();
    }
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);

    assert!(all_finite, "M8 实时渲染 200 块样本必须全部有限");
    assert!(
        max_peak > 0.05,
        "M8 鼓组 + 透明钢琴 + 表情实时渲染应产出有效音频，峰值 {max_peak}"
    );
    assert_eq!(
        allocs, 0,
        "M8 鼓组/钢琴/CC64/弯音/实时试听路径发生堆分配：{allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "M8 鼓组/钢琴/CC64/弯音/实时试听路径发生堆释放：{deallocs}"
    );
    Ok(())
}
