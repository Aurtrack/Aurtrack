use std::alloc::{GlobalAlloc, Layout, System};
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aurtrack_core::{
    AssetId, ClipId, DEFAULT_BLOCK_SIZE, Gain, GroupId, NodeId, StereoSliceMut, Tempo, TempoCurve,
    TempoEventId, Tick, TimeSigEventId, TimeSignature, TrackId,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, MediaAsset, MixerChannel, Project, SidechainSource, TempoEvent,
    TimeSignatureEvent, Track, TrackKind,
};
use aurtrack_engine::{LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair};
use aurtrack_graph::PRESET_FX_SIDECHAIN_COMPRESSOR;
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

fn build_m7_realtime_project() -> Result<(Project, LoadedMediaBank), Box<dyn std::error::Error>> {
    let mut project = Project::new("m7-realtime-zero-alloc")
        .with_tempo(Tempo::new(100.0)?)
        .with_time_signature(TimeSignature::new(4, 4)?)
        .with_tempo_event(
            TempoEvent::new(
                TempoEventId::new("tev-rt0")?,
                Tick::ZERO,
                Tempo::new(100.0)?,
            )
            .with_curve(TempoCurve::Linear),
        )
        .with_tempo_event(
            TempoEvent::new(
                TempoEventId::new("tev-rt1")?,
                Tick(3_840),
                Tempo::new(200.0)?,
            )
            .with_curve(TempoCurve::Step),
        )
        .with_time_sig_event(TimeSignatureEvent::new(
            TimeSigEventId::new("tsv-rt1")?,
            Tick(3_840),
            TimeSignature::new(3, 4)?,
        ));

    let sr = project.sample_rate;
    let mut media = LoadedMediaBank::new(sr);
    let len = 32_000_usize;
    let pad_l: Vec<f32> = (0..len)
        .map(|i| (0.5 * (TAU * 220.0 * i as f64 / sr.as_f64()).sin()) as f32)
        .collect();
    let pad_r: Vec<f32> = (0..len)
        .map(|i| (0.5 * (TAU * 330.0 * i as f64 / sr.as_f64()).cos()) as f32)
        .collect();
    let ast_pad = AssetId::new("ast-m7-pad")?;
    let ast_kick = AssetId::new("ast-m7-kick")?;
    for (id, l, r) in [
        (&ast_pad, pad_l, pad_r),
        (&ast_kick, vec![0.9_f32; 8_000], vec![0.9_f32; 8_000]),
    ] {
        project.assets.insert(
            id.clone(),
            MediaAsset::new(
                id.clone(),
                id.as_str(),
                format!("media/{}.wav", id.as_str()),
                hash_bytes(id.as_str().as_bytes()).as_str().to_owned(),
                sr,
                l.len() as u64,
                2,
            ),
        );
        media.insert_stereo(id.clone(), sr, l, r)?;
    }

    let kick_id = TrackId::new("trk-m7-kick")?;
    // 消费者轨道排在侧链源轨道之前，同时开启倒放 + 非单位倍速 Hermite 插值 + 侧链压缩。
    let pad_track = Track::new(TrackId::new("trk-m7-pad")?, "RevPad", TrackKind::Audio)
        .with_device(
            DeviceSlot::node_group(
                NodeId::new("nde-m7-sc")?,
                GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?,
            )
            .with_node_param("threshold_db", -24.0)
            .with_node_param("ratio", 6.0)
            .with_sidechain_source(Some(SidechainSource::track(kick_id.clone(), true))),
        )
        .with_clip(Clip::new(
            ClipId::new("clp-m7-pad")?,
            "RevHermitePad",
            Tick::ZERO,
            Tick(1_920),
            ClipContent::audio(ast_pad)
                .with_reversed(true)
                .with_playback_rate(1.35)
                .with_preserve_pitch(false),
        ));
    let kick_track = Track::new(kick_id, "KickKey", TrackKind::Audio)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.2)))
        .with_clip(Clip::new_audio(
            ClipId::new("clp-m7-kick")?,
            "Kick",
            Tick::ZERO,
            Tick(960),
            ast_kick,
        ));
    project = project.with_track(pad_track).with_track(kick_track);
    Ok((project, media))
}

#[test]
fn realtime_zero_alloc_m7_reverse_sidechain_and_tempo_map() -> TestResult {
    let (project, media) = build_m7_realtime_project()?;
    let sr = project.sample_rate;

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, sr);
    ctrl.set_metronome(true, 0.35)?;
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

    assert!(all_finite, "M7 实时渲染 200 块样本必须全部有限");
    assert!(
        max_peak > 0.05,
        "M7 倒放+侧链+节拍器工程应产出有效信号，峰值 {max_peak}"
    );
    assert_eq!(
        allocs, 0,
        "M7 倒放 Hermite/侧链/TempoMap/节拍器实时路径发生堆分配：{allocs}"
    );
    assert_eq!(
        deallocs, 0,
        "M7 倒放 Hermite/侧链/TempoMap/节拍器实时路径发生堆释放：{deallocs}"
    );
    Ok(())
}
