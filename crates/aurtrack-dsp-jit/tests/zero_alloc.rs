#[path = "zero_alloc/m9.rs"]
mod m9;

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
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
use aurtrack_graph::{
    NodeGroup, PRESET_DRUM_KIT, PRESET_FX_COMPRESSOR, PRESET_FX_EQ3, PRESET_FX_REVERB,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_PIANO_TRANSPARENT, PRESET_SYNTH_PAD, builtin_groups,
};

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

fn push_chord_off(events: &mut EventBuffer, chord: [MidiPitch; 8]) {
    for (idx, &pitch) in chord.iter().enumerate() {
        events.push_note(NoteEvent::NoteOff {
            sample_offset: 0,
            note_id: (idx + 1) as u32,
            pitch,
        });
    }
}

fn compile_pair_for_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
    raw_id: &str,
    polyphony: u16,
) -> Result<(CompiledGroupProcessor, CompiledGroupProcessor), BoxError> {
    let group = groups
        .get(&GroupId::new(raw_id)?)
        .ok_or_else(|| format!("缺少内置预设 {raw_id}"))?;
    let ir = compile_group_ir(
        group,
        groups,
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    let mut interp = CompiledGroupProcessor::from_compiled(ir.clone(), polyphony)?;
    let mut jit = compile_processor_with_jit(ir, polyphony)?;
    assert_eq!(jit.has_custom_backend(), is_jit_supported());
    interp.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    jit.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    Ok((interp, jit))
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
            push_chord_off(&mut p_ev, chord);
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

fn run_pad_eq3_comp_chain(
    pad: &mut CompiledGroupProcessor,
    eq3: &mut CompiledGroupProcessor,
    comp: &mut CompiledGroupProcessor,
    params: (u32, u32, u32),
    chord: [MidiPitch; 8],
) -> (bool, f32) {
    let (pad_width, eq_mid_gain, comp_thresh) = params;
    let empty = StereoBlock::with_capacity(0);
    let mut pad_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut eq_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut comp_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut pad_ev = EventBuffer::with_capacity(16, 4);
    let mut eq_ev = EventBuffer::with_capacity(0, 4);
    let mut comp_ev = EventBuffer::with_capacity(0, 4);
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let (mut max_peak, mut all_ok) = (0.0_f32, true);
    for b in 0..200_usize {
        pad_ev.clear();
        eq_ev.clear();
        comp_ev.clear();
        if b == 0 {
            push_chord_on(&mut pad_ev, chord, 2, 0.8);
        } else if b == 40 {
            pad_ev.push_param(ParamEvent::new(4, pad_width, 1.8));
        } else if b == 50 {
            eq_ev.push_param(ParamEvent::new(8, eq_mid_gain, 6.0));
        } else if b == 60 {
            comp_ev.push_param(ParamEvent::new(12, comp_thresh, -28.0));
        } else if b == 130 {
            push_chord_off(&mut pad_ev, chord);
        }
        let ctx = make_ctx(b);
        let ok1 = pad
            .process(&ctx, empty.as_slice(), pad_out.as_slice_mut(), &pad_ev)
            .is_ok();
        let ok2 = eq3
            .process(&ctx, pad_out.as_slice(), eq_out.as_slice_mut(), &eq_ev)
            .is_ok();
        let ok3 = comp
            .process(&ctx, eq_out.as_slice(), comp_out.as_slice_mut(), &comp_ev)
            .is_ok();
        let (pl, pr) = comp_out.peak();
        if !ok1 || !ok2 || !ok3 || !pl.is_finite() || !pr.is_finite() {
            all_ok = false;
            break;
        }
        max_peak = max_peak.max(pl).max(pr);
    }
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    (all_ok, max_peak)
}

fn bench_instrument_ms(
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

fn bench_pad_chain_ms(
    pad: &mut CompiledGroupProcessor,
    eq3: &mut CompiledGroupProcessor,
    comp: &mut CompiledGroupProcessor,
    chord: [MidiPitch; 8],
    blocks: usize,
) -> Result<f64, BoxError> {
    pad.reset();
    eq3.reset();
    comp.reset();
    let empty = StereoBlock::with_capacity(0);
    let mut pad_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut eq_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut comp_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut pad_ev = EventBuffer::with_capacity(16, 0);
    let fx_ev = EventBuffer::default();
    push_chord_on(&mut pad_ev, chord, 0, 0.8);
    let start = Instant::now();
    for b in 0..blocks {
        let ctx = make_ctx(b);
        pad.process(&ctx, empty.as_slice(), pad_out.as_slice_mut(), &pad_ev)?;
        eq3.process(&ctx, pad_out.as_slice(), eq_out.as_slice_mut(), &fx_ev)?;
        comp.process(&ctx, eq_out.as_slice(), comp_out.as_slice_mut(), &fx_ev)?;
        pad_ev.clear();
    }
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

fn verify_piano_reverb_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
    chord: [MidiPitch; 8],
) -> Result<(), BoxError> {
    let (mut piano_interp, mut piano_jit) =
        compile_pair_for_zero_alloc(groups, PRESET_PIANO_TRANSPARENT, DEFAULT_POLYPHONY)?;
    let (_, mut reverb_jit) = compile_pair_for_zero_alloc(groups, PRESET_FX_REVERB, 1)?;
    let mix = reverb_jit.param_id("mix").ok_or("reverb 缺少 mix 参数")?;

    let (all_ok, peak) = run_piano_chain(&mut piano_jit, &mut reverb_jit, mix, chord);
    let (allocs, deallocs) = (
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    );
    assert!(all_ok && peak > 0.05, "处理失败或峰值过低：{peak}");
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "piano+reverb 200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );
    println!(
        "[zero_alloc] piano+reverb (8 voices, 200 blocks): allocs={allocs}, deallocs={deallocs}, peak={peak:.4}"
    );

    let blocks = 2000;
    let interp_ms = bench_instrument_ms(&mut piano_interp, chord, blocks)?;
    let jit_ms = bench_instrument_ms(&mut piano_jit, chord, blocks)?;
    println!(
        "[bench] preset.piano.transparent (8 voices, {blocks} blocks): interpreter={interp_ms:.2} ms, jit={jit_ms:.2} ms, speedup={:.2}x",
        interp_ms / jit_ms.max(0.001)
    );
    Ok(())
}

fn verify_pad_eq3_compressor_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
    chord: [MidiPitch; 8],
) -> Result<(), BoxError> {
    let (mut pad_interp, mut pad_jit) =
        compile_pair_for_zero_alloc(groups, PRESET_SYNTH_PAD, DEFAULT_POLYPHONY)?;
    let (mut eq3_interp, mut eq3_jit) = compile_pair_for_zero_alloc(groups, PRESET_FX_EQ3, 1)?;
    let (mut comp_interp, mut comp_jit) =
        compile_pair_for_zero_alloc(groups, PRESET_FX_COMPRESSOR, 1)?;
    let pad_width = pad_jit.param_id("width").ok_or("pad 缺少 width 参数")?;
    let eq_mid = eq3_jit
        .param_id("mid_gain_db")
        .ok_or("eq3 缺少 mid_gain_db 参数")?;
    let comp_thresh = comp_jit
        .param_id("threshold_db")
        .ok_or("compressor 缺少 threshold_db 参数")?;

    let (all_ok, peak) = run_pad_eq3_comp_chain(
        &mut pad_jit,
        &mut eq3_jit,
        &mut comp_jit,
        (pad_width, eq_mid, comp_thresh),
        chord,
    );
    let (allocs, deallocs) = (
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    );
    assert!(
        all_ok && peak > 0.02,
        "pad+eq3+compressor 处理失败或峰值过低：{peak}"
    );
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "pad+eq3+compressor 200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );
    println!(
        "[zero_alloc] pad+eq3+compressor (8 voices, 200 blocks): allocs={allocs}, deallocs={deallocs}, peak={peak:.4}"
    );

    let blocks = 1000;
    let interp_ms = bench_pad_chain_ms(
        &mut pad_interp,
        &mut eq3_interp,
        &mut comp_interp,
        chord,
        blocks,
    )?;
    let jit_ms = bench_pad_chain_ms(&mut pad_jit, &mut eq3_jit, &mut comp_jit, chord, blocks)?;
    println!(
        "[bench] pad(8v)+eq3+compressor ({blocks} blocks): interpreter={interp_ms:.2} ms, jit={jit_ms:.2} ms, speedup={:.2}x",
        interp_ms / jit_ms.max(0.001)
    );
    Ok(())
}

fn verify_sidechain_compressor_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    let (_, mut sc_jit) = compile_pair_for_zero_alloc(groups, PRESET_FX_SIDECHAIN_COMPRESSOR, 1)?;
    assert!(sc_jit.has_sidechain_input());
    let thresh_id = sc_jit
        .param_id("threshold_db")
        .ok_or("sidechain_compressor 缺少 threshold_db 参数")?;

    let mut pad = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut kick = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut ev = EventBuffer::with_capacity(0, 4);
    pad.left_mut().fill(0.5);
    pad.right_mut().fill(-0.5);
    kick.left_mut().fill(1.0);
    kick.right_mut().fill(1.0);

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let (mut max_peak, mut all_ok) = (0.0_f32, true);
    for b in 0..200_usize {
        ev.clear();
        if b == 50 {
            ev.push_param(ParamEvent::new(8, thresh_id, -30.0));
        }
        let sc = if b % 8 < 4 {
            Some(kick.as_slice())
        } else {
            None
        };
        let ok = sc_jit
            .process_with_sidechain(&make_ctx(b), pad.as_slice(), sc, out.as_slice_mut(), &ev)
            .is_ok();
        let (pl, pr) = out.peak();
        if !ok || !pl.is_finite() || !pr.is_finite() {
            all_ok = false;
            break;
        }
        max_peak = max_peak.max(pl).max(pr);
    }
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let (allocs, deallocs) = (
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    );
    assert!(
        all_ok && max_peak > 0.05,
        "sidechain_compressor 处理失败或峰值过低：{max_peak}"
    );
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "sidechain_compressor 200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );
    println!(
        "[zero_alloc] preset.fx.sidechain_compressor (200 blocks): allocs={allocs}, deallocs={deallocs}, peak={max_peak:.4}"
    );
    Ok(())
}

fn verify_drum_kit_and_midi_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    let (_, mut kit_jit) = compile_pair_for_zero_alloc(groups, PRESET_DRUM_KIT, DEFAULT_POLYPHONY)?;
    let hat_decay_id = kit_jit
        .param_id("hat_decay")
        .ok_or("preset.drum.kit 缺少 hat_decay 参数")?;
    let empty = StereoBlock::with_capacity(0);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut ev = EventBuffer::with_capacity(16, 4);
    let drum_notes = [36_u8, 38, 42, 46].map(|m| MidiPitch::new(m).ok().unwrap_or(MidiPitch::C4));

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);

    let (mut max_peak, mut all_ok) = (0.0_f32, true);
    for b in 0..200_usize {
        ev.clear();
        let slot = (b / 24) % drum_notes.len();
        let pitch = drum_notes[slot];
        if b % 24 == 0 {
            ev.push_note(NoteEvent::ControlChange {
                sample_offset: 0,
                controller: 64,
                value: if b % 48 == 0 { 1.0 } else { 0.0 },
            });
            ev.push_note(NoteEvent::ControlChange {
                sample_offset: 4,
                controller: 1,
                value: ((b % 100) as f32) * 0.01,
            });
            ev.push_note(NoteEvent::PitchBend {
                sample_offset: 8,
                value: if b % 48 == 0 { 0.5 } else { -0.5 },
            });
            ev.push_note(NoteEvent::NoteOn {
                sample_offset: 12,
                note_id: (slot + 1) as u32,
                pitch,
                velocity: Velocity::new(0.9),
            });
        } else if b % 24 == 10 {
            ev.push_note(NoteEvent::NoteOff {
                sample_offset: 6,
                note_id: (slot + 1) as u32,
                pitch,
            });
        } else if b == 80 {
            ev.push_param(ParamEvent::new(16, hat_decay_id, 0.4));
        }

        let ok = kit_jit
            .process(&make_ctx(b), empty.as_slice(), out.as_slice_mut(), &ev)
            .is_ok();
        let (pl, pr) = out.peak();
        if !ok || !pl.is_finite() || !pr.is_finite() {
            all_ok = false;
            break;
        }
        max_peak = max_peak.max(pl).max(pr);
    }
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    let (allocs, deallocs) = (
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    );
    assert!(
        all_ok && max_peak > 0.1,
        "preset.drum.kit 处理失败或峰值过低：{max_peak}"
    );
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "preset.drum.kit + CC/PitchBend/Sustain 200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );
    println!(
        "[zero_alloc] preset.drum.kit + CC/PitchBend/Sustain (200 blocks): allocs={allocs}, deallocs={deallocs}, peak={max_peak:.4}"
    );
    Ok(())
}

fn with_counting<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    COUNTING_ENABLED.store(true, Ordering::SeqCst);
    let out = f();
    COUNTING_ENABLED.store(false, Ordering::SeqCst);
    (
        out,
        ALLOC_COUNT.load(Ordering::SeqCst),
        DEALLOC_COUNT.load(Ordering::SeqCst),
    )
}

// 多个零分配链路检查共享单一 `#[test]` 入口串行运行，避免 `libtest` 并发工作线程在
// `COUNTING_ENABLED == true` 期间向进程全局 `CountingAlloc` 注入无关堆分配。
#[test]
fn jit_zero_alloc_piano_plus_reverb_200_blocks() -> Result<(), BoxError> {
    let groups = builtin_groups();
    let chord =
        [48, 55, 60, 64, 67, 71, 74, 79].map(|m| MidiPitch::new(m).ok().unwrap_or(MidiPitch::C4));
    verify_piano_reverb_zero_alloc(&groups, chord)?;
    verify_pad_eq3_compressor_zero_alloc(&groups, chord)?;
    verify_sidechain_compressor_zero_alloc(&groups)?;
    verify_drum_kit_and_midi_zero_alloc(&groups)?;
    m9::verify_m9_pluck_phaser_limiter_zero_alloc(&groups, chord)?;
    Ok(())
}
