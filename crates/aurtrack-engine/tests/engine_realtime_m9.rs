use std::alloc::{GlobalAlloc, Layout, System};
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aurtrack_core::{
    AssetId, ClipId, DEFAULT_BLOCK_SIZE, GroupId, MidiExpressionId, MidiPitch, NodeId, NoteId,
    SampleRate, StereoSliceMut, Tempo, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, MediaAsset, MidiExpressionPoint, Note, Project, Track, TrackKind,
};
use aurtrack_engine::{LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair};
use aurtrack_graph::{
    PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_PHASER, PRESET_SYNTH_PLUCK,
};
use aurtrack_media::hash_bytes;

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

fn build_pluck_midi_track() -> Result<Track, Box<dyn std::error::Error>> {
    let notes = vec![
        Note::new(
            NoteId::new("nte-rt9-c4")?,
            MidiPitch::C4,
            Tick::ZERO,
            Tick(160),
        )
        .with_velocity(Velocity::new(0.9)),
        Note::new(
            NoteId::new("nte-rt9-g4")?,
            MidiPitch::new(67)?,
            Tick(120),
            Tick(180),
        )
        .with_velocity(Velocity::new(0.8)),
    ];
    let exprs = vec![
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-rt9-pb")?, Tick(60), 0.35),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-rt9-cc")?, Tick(180), 64, 0.0),
    ];
    // 1/4 拍（240 ticks = 6,000 帧）循环平铺至 4 拍，覆盖 200 块（12,800 帧）中的多轮循环。
    let looped_clip = Clip::new(
        ClipId::new("clp-rt9-midi-loop")?,
        "PluckLoop",
        Tick::ZERO,
        Tick(3_840),
        ClipContent::midi(notes).with_cc_events(exprs),
    )
    .with_loop(true, Some(Tick(240)));
    let muted_clip = Clip::new_midi(
        ClipId::new("clp-rt9-midi-muted")?,
        "MutedMidi",
        Tick::ZERO,
        Tick(960),
        vec![Note::new(
            NoteId::new("nte-rt9-muted")?,
            MidiPitch::A4,
            Tick::ZERO,
            Tick(240),
        )],
    )
    .with_muted(true);

    Ok(
        Track::new(TrackId::new("trk-rt9-pluck")?, "PluckFx", TrackKind::Midi)
            .with_device(DeviceSlot::node_group(
                NodeId::new("nde-rt9-pluck")?,
                GroupId::new(PRESET_SYNTH_PLUCK)?,
            ))
            .with_device(DeviceSlot::node_group(
                NodeId::new("nde-rt9-phaser")?,
                GroupId::new(PRESET_FX_PHASER)?,
            ))
            .with_device(DeviceSlot::node_group(
                NodeId::new("nde-rt9-limiter")?,
                GroupId::new(PRESET_FX_LIMITER)?,
            ))
            .with_clip(looped_clip)
            .with_clip(muted_clip),
    )
}

fn build_audio_fx_track(
    project: &mut Project,
    media: &mut LoadedMediaBank,
) -> Result<Track, Box<dyn std::error::Error>> {
    let sr = project.sample_rate;
    let frames = 4_000_usize;
    let left: Vec<f32> = (0..frames)
        .map(|i| (0.6 * (TAU * 220.0 * i as f64 / sr.as_f64()).sin()) as f32)
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|i| (0.6 * (TAU * 330.0 * i as f64 / sr.as_f64()).cos()) as f32)
        .collect();

    let asset_id = AssetId::new("ast-rt9-loop")?;
    let hash = hash_bytes(b"ast-rt9-loop").as_str().to_owned();
    project.assets.insert(
        asset_id.clone(),
        MediaAsset::new(
            asset_id.clone(),
            "LoopAudio",
            "media/ast-rt9-loop.wav",
            hash,
            sr,
            frames as u64,
            2,
        ),
    );
    media.insert_stereo(asset_id.clone(), sr, left, right)?;

    // 两段循环音频片段在 [6000, 8000) 帧重叠，同时触发内部循环去爆音与自动等功率交叉淡变。
    let clip_a = Clip::new_audio(
        ClipId::new("clp-rt9-aud-a")?,
        "LoopA",
        Tick::ZERO,
        Tick(320),
        asset_id.clone(),
    )
    .with_loop(true, Some(Tick(80)));
    let clip_b = Clip::new_audio(
        ClipId::new("clp-rt9-aud-b")?,
        "LoopB",
        Tick(240),
        Tick(320),
        asset_id.clone(),
    )
    .with_loop(true, Some(Tick(80)));
    let muted_clip = Clip::new_audio(
        ClipId::new("clp-rt9-aud-muted")?,
        "MutedAudio",
        Tick::ZERO,
        Tick(200),
        asset_id,
    )
    .with_muted(true);

    Ok(
        Track::new(TrackId::new("trk-rt9-audio")?, "AudioFx", TrackKind::Audio)
            .with_device(
                DeviceSlot::node_group(NodeId::new("nde-rt9-gate")?, GroupId::new(PRESET_FX_GATE)?)
                    .with_node_param("threshold_db", -50.0),
            )
            .with_device(DeviceSlot::node_group(
                NodeId::new("nde-rt9-crush")?,
                GroupId::new(PRESET_FX_BITCRUSHER)?,
            ))
            .with_clip(clip_a)
            .with_clip(clip_b)
            .with_clip(muted_clip),
    )
}

#[test]
fn realtime_zero_alloc_m9_looped_clips_auto_crossfade_and_m9_presets() -> TestResult {
    let mut project = Project::new("m9-realtime-zero-alloc")
        .with_sample_rate(SampleRate::DEFAULT)
        .with_tempo(Tempo::new(120.0)?)
        .with_auto_crossfade(true);
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let midi_track = build_pluck_midi_track()?;
    let audio_track = build_audio_fx_track(&mut project, &mut media)?;
    project = project.with_track(midi_track).with_track(audio_track);

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;

    let mut out_left = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut out_right = [0.0_f32; DEFAULT_BLOCK_SIZE];
    let mut max_peak = 0.0_f32;
    let mut all_finite = true;

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);
    for _ in 0..200_usize {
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

    assert!(all_finite, "M9 实时渲染 200 块样本必须全部有限");
    assert!(
        max_peak > 0.05,
        "M9 循环片段 + 自动交叉淡变 + 预设链实时渲染应产出有效音频，峰值 {max_peak}"
    );
    assert_eq!(
        allocs, 0,
        "M9 循环/交叉淡变/Pluck+Phaser+Limiter/Gate+Bitcrusher 实时路径发生堆分配：{allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "M9 循环/交叉淡变/Pluck+Phaser+Limiter/Gate+Bitcrusher 实时路径发生堆释放：{deallocs}"
    );
    Ok(())
}
