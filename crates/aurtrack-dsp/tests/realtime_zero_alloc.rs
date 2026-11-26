use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, Frame, GroupId, MidiPitch, NoteEvent,
    ParamEvent, ProcessContext, SampleRate, StereoBlock, Tempo, Velocity,
};
use aurtrack_dsp::{DEFAULT_POLYPHONY, SampleBank, compile_group};
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_PIANO_TRANSPARENT, builtin_groups};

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

struct ZeroAllocBench {
    piano: aurtrack_dsp::CompiledGroupProcessor,
    delay: aurtrack_dsp::CompiledGroupProcessor,
    empty_in: StereoBlock,
    piano_out: StereoBlock,
    delay_out: StereoBlock,
    piano_events: EventBuffer,
    delay_events: EventBuffer,
    delay_mix_param: u32,
}

fn run_realtime_blocks(bench: &mut ZeroAllocBench, chord: [MidiPitch; 8]) -> (bool, f32) {
    let mut max_peak = 0.0_f32;
    for block_idx in 0..200_usize {
        bench.piano_events.clear();
        bench.delay_events.clear();

        if block_idx == 0 {
            for (idx, &pitch) in chord.iter().enumerate() {
                bench.piano_events.push_note(NoteEvent::NoteOn {
                    sample_offset: (idx as u32) * 2,
                    note_id: (idx + 1) as u32,
                    pitch,
                    velocity: Velocity::new(0.75),
                });
            }
        } else if block_idx == 50 {
            bench
                .delay_events
                .push_param(ParamEvent::new(8, bench.delay_mix_param, 0.55));
        } else if block_idx == 120 {
            for (idx, &pitch) in chord.iter().enumerate() {
                bench.piano_events.push_note(NoteEvent::NoteOff {
                    sample_offset: 0,
                    note_id: (idx + 1) as u32,
                    pitch,
                });
            }
        }

        let ctx = ProcessContext::new(
            SampleRate::DEFAULT,
            DEFAULT_BLOCK_SIZE,
            Frame((block_idx * DEFAULT_BLOCK_SIZE) as i64),
            Tempo::DEFAULT,
            true,
        );

        let piano_ok = bench
            .piano
            .process(
                &ctx,
                bench.empty_in.as_slice(),
                bench.piano_out.as_slice_mut(),
                &bench.piano_events,
            )
            .is_ok();
        let delay_ok = bench
            .delay
            .process(
                &ctx,
                bench.piano_out.as_slice(),
                bench.delay_out.as_slice_mut(),
                &bench.delay_events,
            )
            .is_ok();
        if !piano_ok || !delay_ok {
            return (false, max_peak);
        }
        let (pl, pr) = bench.delay_out.peak();
        if !pl.is_finite() || !pr.is_finite() {
            return (false, max_peak);
        }
        max_peak = max_peak.max(pl).max(pr);
    }
    (true, max_peak)
}

#[test]
fn realtime_zero_alloc_piano_8_voices_plus_delay_200_blocks() -> TestResult {
    let groups = builtin_groups();
    let piano_id = GroupId::new(PRESET_PIANO_TRANSPARENT)?;
    let delay_id = GroupId::new(PRESET_FX_DELAY)?;
    let Some(piano_group) = groups.get(&piano_id) else {
        panic!("内置预设缺少 {PRESET_PIANO_TRANSPARENT}");
    };
    let Some(delay_group) = groups.get(&delay_id) else {
        panic!("内置预设缺少 {PRESET_FX_DELAY}");
    };

    let bank = SampleBank::new();
    let mut piano = compile_group(piano_group, &groups, &bank, DEFAULT_POLYPHONY)?;
    let mut delay = compile_group(delay_group, &groups, &bank, 1)?;
    piano.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    delay.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    delay.set_initial_params([("time_ms", 120.0), ("feedback", 0.4), ("mix", 0.35)])?;

    let Some(delay_mix_param) = delay.param_id("mix") else {
        panic!("preset.fx.delay 缺少 mix 参数");
    };

    let mut bench = ZeroAllocBench {
        piano,
        delay,
        empty_in: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
        piano_out: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
        delay_out: StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE),
        piano_events: EventBuffer::with_capacity(16, 8),
        delay_events: EventBuffer::with_capacity(4, 8),
        delay_mix_param,
    };

    let chord = [
        MidiPitch::new(48)?,
        MidiPitch::new(55)?,
        MidiPitch::new(60)?,
        MidiPitch::new(64)?,
        MidiPitch::new(67)?,
        MidiPitch::new(71)?,
        MidiPitch::new(74)?,
        MidiPitch::new(79)?,
    ];

    // 启动严格堆分配计数：整个 200 块实时音频循环期间必须 0 次分配与 0 次释放。
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let (all_finite, max_peak) = run_realtime_blocks(&mut bench, chord);

    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let deallocs = DEALLOC_COUNT.load(Ordering::SeqCst);

    assert!(all_finite, "实时音频块输出必须全部成功且有限");
    assert!(
        max_peak > 0.05,
        "8 声部透明钢琴叠加延迟应输出清晰信号，实测峰值 {max_peak}"
    );
    assert_eq!(allocs, 0, "音频线程 200 块处理期间发生堆分配：{allocs} 次");
    assert_eq!(
        deallocs, 0,
        "音频线程 200 块处理期间发生堆释放：{deallocs} 次"
    );
    Ok(())
}
