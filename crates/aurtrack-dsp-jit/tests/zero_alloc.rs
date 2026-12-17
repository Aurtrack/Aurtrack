use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, Frame, GroupId, MidiPitch, NoteEvent,
    ParamEvent, ProcessContext, SampleRate, StereoBlock, Tempo, Velocity,
};
use aurtrack_dsp::{
    CompileOptions, CompiledGroupProcessor, DEFAULT_POLYPHONY, SampleBank, compile_group_ir,
};
use aurtrack_dsp_jit::{compile_processor_with_jit, is_jit_supported};
use aurtrack_graph::{PRESET_FX_REVERB, PRESET_PIANO_TRANSPARENT, builtin_groups};

struct CountingAlloc;
static COUNTING_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

// SAFETY: 仅在委托 `std::alloc::System` 前以无锁原子计数记录堆分配与释放，
// 完全遵守 `GlobalAlloc` 的布局、对齐与生命周期契约。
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
        // SAFETY: `ptr` 与 `layout` 来自同一系统分配器，直接委托系统释放。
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
        // SAFETY: `ptr` 与 `layout` 来自同一系统分配器，直接委托系统重分配。
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

type BoxError = Box<dyn std::error::Error>;

fn make_ctx(block_idx: usize) -> ProcessContext {
    let pos = Frame((block_idx * DEFAULT_BLOCK_SIZE) as i64);
    ProcessContext::new(
        SampleRate::DEFAULT,
        DEFAULT_BLOCK_SIZE,
        pos,
        Tempo::DEFAULT,
        true,
    )
}

fn push_chord_on(events: &mut EventBuffer, chord: [MidiPitch; 8], step: u32, vel: f32) {
    for (idx, &pitch) in chord.iter().enumerate() {
        events.push_note(NoteEvent::NoteOn {
            sample_offset: (idx as u32) * step,
            note_id: (idx + 1) as u32,
            pitch,
            velocity: Velocity::new(vel),
        });
    }
}

fn run_piano_chain(
    piano: &mut CompiledGroupProcessor,
    reverb: &mut CompiledGroupProcessor,
    reverb_mix: u32,
    chord: [MidiPitch; 8],
) -> (bool, f32) {
    let empty = StereoBlock::with_capacity(0);
    let mut p_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut r_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut p_ev = EventBuffer::with_capacity(16, 4);
    let mut r_ev = EventBuffer::with_capacity(4, 4);
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let (mut max_peak, mut all_ok) = (0.0_f32, true);
    for b in 0..200_usize {
        p_ev.clear();
        r_ev.clear();
        if b == 0 {
            push_chord_on(&mut p_ev, chord, 2, 0.75);
        } else if b == 50 {
            r_ev.push_param(ParamEvent::new(8, reverb_mix, 0.65));
        } else if b == 120 {
            for (idx, &pitch) in chord.iter().enumerate() {
                p_ev.push_note(NoteEvent::NoteOff {
                    sample_offset: 0,
                    note_id: (idx + 1) as u32,
                    pitch,
                });
            }
        }
        let ctx = make_ctx(b);
        let p_ok = piano
            .process(&ctx, empty.as_slice(), p_out.as_slice_mut(), &p_ev)
            .is_ok();
        let r_ok = reverb
            .process(&ctx, p_out.as_slice(), r_out.as_slice_mut(), &r_ev)
            .is_ok();
        let (pl, pr) = r_out.peak();
        if !p_ok || !r_ok || !pl.is_finite() || !pr.is_finite() {
            all_ok = false;
            break;
        }
        max_peak = max_peak.max(pl).max(pr);
    }
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    (all_ok, max_peak)
}

fn bench_piano_ms(
    proc: &mut CompiledGroupProcessor,
    chord: [MidiPitch; 8],
    blocks: usize,
) -> Result<f64, BoxError> {
    proc.reset();
    let empty = StereoBlock::with_capacity(0);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 0);
    push_chord_on(&mut events, chord, 0, 0.8);
    let start = Instant::now();
    for b in 0..blocks {
        proc.process(&make_ctx(b), empty.as_slice(), out.as_slice_mut(), &events)?;
        events.clear();
    }
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

#[test]
fn jit_zero_alloc_piano_plus_reverb_200_blocks() -> Result<(), BoxError> {
    let groups = builtin_groups();
    let piano_g = groups
        .get(&GroupId::new(PRESET_PIANO_TRANSPARENT)?)
        .ok_or("缺少 piano 预设")?;
    let reverb_g = groups
        .get(&GroupId::new(PRESET_FX_REVERB)?)
        .ok_or("缺少 reverb 预设")?;
    let bank = SampleBank::new();
    let piano_ir = compile_group_ir(piano_g, &groups, &bank, CompileOptions::optimized())?;
    let reverb_ir = compile_group_ir(reverb_g, &groups, &bank, CompileOptions::optimized())?;

    let mut piano_interp =
        CompiledGroupProcessor::from_compiled(piano_ir.clone(), DEFAULT_POLYPHONY)?;
    let mut piano_jit = compile_processor_with_jit(piano_ir, DEFAULT_POLYPHONY)?;
    let mut reverb_jit = compile_processor_with_jit(reverb_ir, 1)?;
    assert_eq!(piano_jit.has_custom_backend(), is_jit_supported());
    assert_eq!(reverb_jit.has_custom_backend(), is_jit_supported());
    piano_interp.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    piano_jit.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    reverb_jit.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mix = reverb_jit.param_id("mix").ok_or("reverb 缺少 mix 参数")?;

    let chord =
        [48, 55, 60, 64, 67, 71, 74, 79].map(|m| MidiPitch::new(m).ok().unwrap_or(MidiPitch::C4));
    let (all_ok, peak) = run_piano_chain(&mut piano_jit, &mut reverb_jit, mix, chord);
    let (allocs, deallocs) = (
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    );
    assert!(all_ok && peak > 0.05, "处理失败或峰值过低：{peak}");
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );

    let blocks = 2000;
    let interp_ms = bench_piano_ms(&mut piano_interp, chord, blocks)?;
    let jit_ms = bench_piano_ms(&mut piano_jit, chord, blocks)?;
    println!(
        "[bench] preset.piano.transparent (8 voices, {blocks} blocks): interpreter={interp_ms:.2} ms, jit={jit_ms:.2} ms, speedup={:.2}x",
        interp_ms / jit_ms.max(0.001)
    );
    Ok(())
}
