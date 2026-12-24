#[path = "parity/edges.rs"]
mod edges;
#[path = "parity/m4_edges.rs"]
mod m4_edges;
#[path = "parity/m4_validate.rs"]
mod m4_validate;
#[path = "parity/m8_midi.rs"]
mod m8_midi;
#[path = "parity/m9_presets.rs"]
mod m9_presets;

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::process::Command;

use aurtrack_core::{
    BlockProcessor, EventBuffer, Frame, GroupId, MidiPitch, NoteEvent, ParamEvent, ProcessContext,
    SampleRate, StereoBlock, Tempo, Velocity,
};
use aurtrack_dsp::{
    CompileOptions, CompiledGraph, CompiledGroupProcessor, DEFAULT_POLYPHONY, IrOp, SampleBank,
    SampleData, ValId, compile_graph_ir, compile_group_ir,
};
use aurtrack_dsp_jit::{
    BACKEND_ENV_VAR, JitError, compile_jit_backend, compile_processor_with_jit,
    compile_with_env_policy, is_jit_supported,
};
use aurtrack_graph::{
    NodeGroup, PRESET_DRUM_KICK, PRESET_DRUM_KIT, PRESET_FX_BITCRUSHER, PRESET_FX_CHORUS,
    PRESET_FX_COMPRESSOR, PRESET_FX_DELAY, PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_GATE,
    PRESET_FX_LIMITER, PRESET_FX_LOWPASS, PRESET_FX_PHASER, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC,
    PRESET_SYNTH_BASIC, PRESET_SYNTH_FM, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, PRESET_SYNTH_PLUCK,
    builtin_groups,
};

pub(crate) type BoxError = Box<dyn std::error::Error>;
type TestResult = Result<(), BoxError>;

const MAX_PARITY_DIFF: f32 = 1.0e-5;
pub(crate) const BLOCK_SIZES: &[usize] = &[37, 64, 100, 64, 19, 128, 63, 65];
const ALL_PRESETS: &[&str] = &[
    PRESET_PIANO_TRANSPARENT,
    PRESET_SYNTH_BASIC,
    PRESET_SYNTH_FM,
    PRESET_SYNTH_LEAD,
    PRESET_SYNTH_PAD,
    PRESET_SYNTH_PLUCK,
    PRESET_DRUM_KICK,
    PRESET_DRUM_KIT,
    PRESET_SAMPLER_BASIC,
    PRESET_FX_LOWPASS,
    PRESET_FX_DELAY,
    PRESET_FX_REVERB,
    PRESET_FX_CHORUS,
    PRESET_FX_GAIN,
    PRESET_FX_EQ3,
    PRESET_FX_COMPRESSOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR,
    PRESET_FX_SATURATOR,
    PRESET_FX_LIMITER,
    PRESET_FX_GATE,
    PRESET_FX_PHASER,
    PRESET_FX_BITCRUSHER,
];
const UNOPT_PRESETS: &[&str] = &[
    PRESET_PIANO_TRANSPARENT,
    PRESET_FX_REVERB,
    PRESET_SYNTH_PAD,
    PRESET_SYNTH_PLUCK,
    PRESET_FX_EQ3,
    PRESET_FX_COMPRESSOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR,
    PRESET_FX_SATURATOR,
    PRESET_FX_LIMITER,
    PRESET_FX_GATE,
    PRESET_FX_PHASER,
    PRESET_FX_BITCRUSHER,
    PRESET_SYNTH_LEAD,
    PRESET_DRUM_KICK,
    PRESET_DRUM_KIT,
];

fn group_by_id(groups: &BTreeMap<GroupId, NodeGroup>, raw_id: &str) -> Result<NodeGroup, BoxError> {
    let id = GroupId::new(raw_id)?;
    groups
        .get(&id)
        .cloned()
        .ok_or_else(|| format!("内置预设缺少 {raw_id}").into())
}

pub(crate) fn make_ctx(frames: usize, frame_pos: usize) -> ProcessContext {
    ProcessContext::new(
        SampleRate::DEFAULT,
        frames,
        Frame(frame_pos as i64),
        Tempo::DEFAULT,
        true,
    )
}

fn sample_bank_with_default() -> Result<SampleBank, BoxError> {
    let sr = SampleRate::DEFAULT;
    let wave: Vec<f32> = (0..256)
        .map(|i| (TAU * (i as f32 / 256.0)).sin() * 0.8)
        .collect();
    let sample = SampleData::from_mono(sr, wave)?.with_loop(true);
    let mut bank = SampleBank::new();
    bank.set_default(sample);
    Ok(bank)
}

pub(crate) fn make_pair(
    compiled: CompiledGraph,
    polyphony: u16,
) -> Result<(CompiledGroupProcessor, CompiledGroupProcessor), BoxError> {
    let mut reference = CompiledGroupProcessor::from_compiled(compiled.clone(), polyphony)?;
    let mut candidate = if is_jit_supported() {
        let backend = compile_jit_backend(&compiled)?;
        CompiledGroupProcessor::from_compiled(compiled, polyphony)?.with_backend(Some(backend))
    } else {
        compile_processor_with_jit(compiled, polyphony)?
    };
    assert_eq!(candidate.has_custom_backend(), is_jit_supported());
    reference.prepare(SampleRate::DEFAULT, 128)?;
    candidate.prepare(SampleRate::DEFAULT, 128)?;
    Ok((reference, candidate))
}

pub(crate) fn compare_block(
    label: &str,
    block_idx: usize,
    frames: usize,
    ref_out: &StereoBlock,
    jit_out: &StereoBlock,
    max_diff: &mut f32,
    max_peak: &mut f32,
) {
    for i in 0..frames {
        let (rl, rr) = (ref_out.left()[i], ref_out.right()[i]);
        let (jl, jr) = (jit_out.left()[i], jit_out.right()[i]);
        assert!(
            jl.is_finite() && jr.is_finite() && rl.is_finite() && rr.is_finite(),
            "{label} 第 {block_idx} 块第 {i} 帧非有限：ref=({rl}, {rr}), jit=({jl}, {jr})"
        );
        let (dl, dr) = ((jl - rl).abs(), (jr - rr).abs());
        *max_diff = max_diff.max(dl).max(dr);
        *max_peak = max_peak.max(jl.abs()).max(jr.abs());
        assert!(
            dl < MAX_PARITY_DIFF && dr < MAX_PARITY_DIFF,
            "{label} 第 {block_idx} 块第 {i} 帧偏差超限：diff=({dl}, {dr})"
        );
    }
}

fn fill_preset_events(
    block_idx: usize,
    frames: usize,
    is_instrument: bool,
    param_targets: &[(u32, f64)],
    events: &mut EventBuffer,
) -> TestResult {
    const CHORD: [u8; 5] = [57, 60, 64, 67, 72];
    events.clear();
    if is_instrument && block_idx == 0 {
        for (idx, &midi) in CHORD.iter().enumerate() {
            events.push_note(NoteEvent::NoteOn {
                sample_offset: ((idx * 7) % frames) as u32,
                note_id: (idx + 1) as u32,
                pitch: MidiPitch::new(midi)?,
                velocity: Velocity::new(0.75 + 0.04 * idx as f32),
            });
        }
    } else if is_instrument && block_idx == 40 {
        for (idx, &midi) in CHORD.iter().enumerate() {
            events.push_note(NoteEvent::NoteOff {
                sample_offset: ((idx * 3) % frames) as u32,
                note_id: (idx + 1) as u32,
                pitch: MidiPitch::new(midi)?,
            });
        }
    }
    if block_idx == 10 {
        for &(pid, target) in param_targets {
            events.push_param(ParamEvent::new((7 % frames) as u32, pid, target));
        }
    }
    Ok(())
}

fn run_preset_parity(
    preset_id: &str,
    groups: &BTreeMap<GroupId, NodeGroup>,
    bank: &SampleBank,
    options: CompileOptions,
) -> Result<(f32, f32), BoxError> {
    let group = group_by_id(groups, preset_id)?;
    let compiled = compile_group_ir(&group, groups, bank, options)?;
    let is_instrument = compiled.is_instrument;
    let param_targets: Vec<(u32, f64)> = compiled
        .parameters()
        .iter()
        .take(2)
        .map(|d| {
            let span = d.max - d.min;
            let t = if (d.default - d.min) > (d.max - d.default) {
                d.min + 0.2 * span
            } else {
                d.max - 0.2 * span
            };
            (d.id, t.clamp(d.min, d.max))
        })
        .collect();
    let poly = if is_instrument { DEFAULT_POLYPHONY } else { 1 };
    let (mut reference, mut candidate) = make_pair(compiled, poly)?;

    let sr = SampleRate::DEFAULT.as_f32();
    let empty_in = StereoBlock::with_capacity(0);
    let mut input = StereoBlock::with_capacity(128);
    let mut ref_out = StereoBlock::with_capacity(128);
    let mut jit_out = StereoBlock::with_capacity(128);
    let mut events = EventBuffer::with_capacity(16, 8);
    let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);

    for block_idx in 0..96_usize {
        let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
        fill_preset_events(
            block_idx,
            frames,
            is_instrument,
            &param_targets,
            &mut events,
        )?;
        if !is_instrument {
            input.clear();
            if block_idx < 16 {
                for i in 0..frames {
                    let t = (frame_pos + i) as f32 / sr;
                    input.left_mut()[i] = (TAU * 440.0 * t).sin() * 0.7;
                    input.right_mut()[i] = (TAU * 660.0 * t).cos() * 0.5;
                }
            }
        }
        let ctx = make_ctx(frames, frame_pos);
        let in_slice = if is_instrument {
            empty_in.as_slice()
        } else {
            input.as_slice()
        };
        reference.process(&ctx, in_slice, ref_out.as_slice_mut(), &events)?;
        candidate.process(&ctx, in_slice, jit_out.as_slice_mut(), &events)?;
        assert_eq!(candidate.active_voices(), reference.active_voices());
        compare_block(
            preset_id,
            block_idx,
            frames,
            &ref_out,
            &jit_out,
            &mut max_diff,
            &mut max_peak,
        );
        frame_pos += frames;
    }
    Ok((max_diff, max_peak))
}

#[test]
fn all_twenty_two_builtin_presets_match_interpreter() -> TestResult {
    let groups = builtin_groups();
    assert_eq!(groups.len(), 22, "内置预设总数应为 22");
    assert_eq!(groups.len(), ALL_PRESETS.len(), "内置预设总数与列表不一致");
    let bank = sample_bank_with_default()?;
    let mut global_max = 0.0_f32;
    for &preset_id in ALL_PRESETS {
        let (diff, peak) =
            run_preset_parity(preset_id, &groups, &bank, CompileOptions::optimized())?;
        assert!(peak > 1.0e-4, "{preset_id} 输出峰值过低：{peak}");
        println!("[parity] {preset_id} (opt): max_diff={diff:.3e}, peak={peak:.4}");
        global_max = global_max.max(diff);
    }
    for &preset_id in UNOPT_PRESETS {
        let (diff, peak) =
            run_preset_parity(preset_id, &groups, &bank, CompileOptions::unoptimized())?;
        assert!(peak > 1.0e-4, "{preset_id} (unopt) 输出峰值过低：{peak}");
        println!("[parity] {preset_id} (unopt): max_diff={diff:.3e}, peak={peak:.4}");
        global_max = global_max.max(diff);
    }
    println!("[parity] global_max_diff={global_max:.3e}");
    assert_eq!(global_max, 0.0, "全 22 预设 JIT 偏差必须为 0.000e0");
    Ok(())
}

#[test]
fn m9_five_new_presets_dedicated_parity() -> TestResult {
    m9_presets::run_m9_presets_parity(&builtin_groups())
}

#[test]
fn drum_kit_four_zones_and_midi_io_match_interpreter() -> TestResult {
    let groups = builtin_groups();
    m8_midi::run_drum_kit_and_midi_io_parity(&groups)
}

#[test]
fn sidechain_compressor_parity_with_and_without_kick_pulse() -> TestResult {
    let groups = builtin_groups();
    let sc_group = group_by_id(&groups, PRESET_FX_SIDECHAIN_COMPRESSOR)?;
    let bank = SampleBank::new();
    let sr = SampleRate::DEFAULT.as_f32();
    let pad_amp = 10.0_f32.powf(-6.0 / 20.0);

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(&sc_group, &groups, &bank, options)?;
        assert!(compiled.has_sidechain_input());
        let thresh_id = compiled
            .param_id("threshold_db")
            .ok_or("缺少 threshold_db")?;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        assert!(candidate.has_sidechain_input());

        let mut pad = StereoBlock::with_capacity(128);
        let mut kick = StereoBlock::with_capacity(128);
        let mut ref_out = StereoBlock::with_capacity(128);
        let mut jit_out = StereoBlock::with_capacity(128);
        let mut events = EventBuffer::with_capacity(0, 4);
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);
        let (mut unducked_peak, mut ducked_peak) = (0.0_f32, 0.0_f32);

        for block_idx in 0..96_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            pad.clear();
            kick.clear();
            for i in 0..frames {
                let t = (frame_pos + i) as f32 / sr;
                pad.left_mut()[i] = (TAU * 220.0 * t).sin() * pad_amp;
                pad.right_mut()[i] = (TAU * 330.0 * t).cos() * pad_amp;
            }
            if block_idx == 20 {
                events.push_param(ParamEvent::new((5 % frames) as u32, thresh_id, -30.0));
            }
            let sc_slice = if block_idx < 16 {
                None
            } else if block_idx < 56 {
                for i in 0..frames {
                    kick.left_mut()[i] = if block_idx == 24 && i == 3 {
                        f32::NAN
                    } else if block_idx == 24 && i == 4 {
                        f32::INFINITY
                    } else {
                        1.0
                    };
                    kick.right_mut()[i] = -0.95;
                }
                Some(kick.as_slice())
            } else {
                Some(kick.as_slice())
            };

            let ctx = make_ctx(frames, frame_pos);
            reference.process_with_sidechain(
                &ctx,
                pad.as_slice(),
                sc_slice,
                ref_out.as_slice_mut(),
                &events,
            )?;
            candidate.process_with_sidechain(
                &ctx,
                pad.as_slice(),
                sc_slice,
                jit_out.as_slice_mut(),
                &events,
            )?;
            compare_block(
                "sidechain_compressor",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            if block_idx == 15 {
                let (pl, pr) = jit_out.peak();
                unducked_peak = pl.max(pr);
            } else if block_idx == 55 {
                let (pl, pr) = jit_out.peak();
                ducked_peak = pl.max(pr);
            }
            frame_pos += frames;
        }
        let duck_db = 20.0 * (unducked_peak / ducked_peak.max(1.0e-9)).log10();
        assert!(duck_db > 6.0, "侧链脉冲闪避不足：{duck_db:.2} dB");
        assert_eq!(max_diff, 0.0, "侧链压缩器 JIT 偏差必须为 0.000e0");
        println!(
            "[parity] preset.fx.sidechain_compressor (opt={}, None+kick): max_diff={max_diff:.3e}, duck_db={duck_db:.2}",
            options.optimize
        );
    }
    Ok(())
}

#[test]
fn synthetic_m4_primitives_edge_cases_match() -> TestResult {
    let graph = m4_edges::build_m4_primitives_graph()?;
    let input = m4_edges::make_m4_input();
    let mut ref_out = StereoBlock::with_capacity(128);
    let mut jit_out = StereoBlock::with_capacity(128);
    let events = EventBuffer::default();
    for options in [CompileOptions::unoptimized(), CompileOptions::optimized()] {
        let compiled = compile_graph_ir(&graph, &BTreeMap::new(), &SampleBank::new(), options)?;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        let (mut max_diff, mut max_peak, mut frame_pos) = (0.0_f32, 0.0_f32, 0_usize);
        for (idx, frames) in [37_usize, 64, 100, 128, 19, 65].into_iter().enumerate() {
            let ctx = make_ctx(frames, frame_pos);
            reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
            compare_block(
                "m4_edges",
                idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            frame_pos += frames;
        }
        assert!(max_peak > 0.05, "m4_edges 输出峰值过低：{max_peak}");
        println!(
            "[parity] m4_edges (opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
            options.optimize
        );
    }
    let width_nan_diff = m4_validate::run_width_and_tanh_nan_parity()?;
    println!("[parity] m4_width_and_tanh_nan: max_diff={width_nan_diff:.3e}");
    Ok(())
}

#[test]
fn synthetic_edge_cases_and_audio_input_modes_match() -> TestResult {
    let graph = edges::build_edge_effect_graph()?;
    let input = edges::make_edge_input();
    let empty = StereoBlock::with_capacity(0);
    let mut ref_out = StereoBlock::with_capacity(100);
    let mut jit_out = StereoBlock::with_capacity(100);
    let events = EventBuffer::default();
    for options in [CompileOptions::unoptimized(), CompileOptions::optimized()] {
        let mut compiled = compile_graph_ir(&graph, &BTreeMap::new(), &SampleBank::new(), options)?;
        compiled.uses_audio_input = false;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        let (mut max_diff, mut max_peak) = (0.0_f32, 0.0_f32);
        for (idx, (frames, use_empty)) in [(37, false), (64, true), (100, false)]
            .into_iter()
            .enumerate()
        {
            let ctx = make_ctx(frames, idx * 64);
            let slice = if use_empty {
                empty.as_slice()
            } else {
                input.as_slice()
            };
            reference.process(&ctx, slice, ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, slice, jit_out.as_slice_mut(), &events)?;
            compare_block(
                "edge_fx",
                idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
        }
        assert!(max_peak > 0.1);
        println!(
            "[parity] edge_fx (opt={}): max_diff={max_diff:.3e}",
            options.optimize
        );
    }
    Ok(())
}

#[test]
fn note_field_time_and_mixed_stereo_mix_match() -> TestResult {
    let graph = edges::build_note_mix_graph()?;
    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_graph_ir(&graph, &BTreeMap::new(), &SampleBank::new(), options)?;
        let (mut reference, mut candidate) = make_pair(compiled, 4)?;
        let empty = StereoBlock::with_capacity(0);
        let mut ref_out = StereoBlock::with_capacity(100);
        let mut jit_out = StereoBlock::with_capacity(100);
        let mut events = EventBuffer::with_capacity(4, 0);
        events.push_note(NoteEvent::NoteOn {
            sample_offset: 0,
            note_id: 1,
            pitch: MidiPitch::C4,
            velocity: Velocity::new(0.5),
        });
        let (mut max_diff, mut max_peak, mut elapsed) = (0.0_f32, 0.0_f32, 0_usize);
        for (idx, frames) in [37_usize, 64, 100].into_iter().enumerate() {
            let ctx = make_ctx(frames, elapsed);
            reference.process(&ctx, empty.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, empty.as_slice(), jit_out.as_slice_mut(), &events)?;
            events.clear();
            compare_block(
                "note_time",
                idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            let expected = (elapsed + frames - 1) as f32 / SampleRate::DEFAULT.as_f32() + 60.5;
            assert!((jit_out.left()[frames - 1] - expected).abs() < 1.0e-4);
            elapsed += frames;
        }
        println!(
            "[parity] note_time (opt={}): max_diff={max_diff:.3e}",
            options.optimize
        );
    }
    Ok(())
}

#[test]
fn env_policy_and_invalid_graph_validation() -> TestResult {
    const CHILD_MARKER: &str = "AURTRACK_JIT_ENV_POLICY_CHILD";
    let groups = builtin_groups();
    let gain = group_by_id(&groups, PRESET_FX_GAIN)?;
    let compiled = compile_group_ir(
        &gain,
        &groups,
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    if std::env::var_os(CHILD_MARKER).is_some() {
        assert!(compile_with_env_policy(&compiled)?.is_none());
        return Ok(());
    }
    let status = Command::new(std::env::current_exe()?)
        .env(CHILD_MARKER, "1")
        .env(BACKEND_ENV_VAR, "InTeRpReTeR")
        .args(["--exact", "env_policy_and_invalid_graph_validation"])
        .status()?;
    assert!(status.success(), "子进程环境变量策略验证失败：{status}");

    let proc = compile_processor_with_jit(compiled.clone(), 1)?;
    assert_eq!(proc.has_custom_backend(), is_jit_supported());
    if is_jit_supported() {
        let mut bad_out = compiled.clone();
        bad_out.output = ValId(u32::MAX);
        assert!(matches!(
            compile_jit_backend(&bad_out),
            Err(JitError::InvalidGraph(_))
        ));
        let mut bad_param = compiled;
        if let Some(first) = bad_param.instructions.first_mut() {
            first.op = IrOp::LoadParam(999);
            assert!(matches!(
                compile_jit_backend(&bad_param),
                Err(JitError::InvalidGraph(_))
            ));
        }
        m4_validate::verify_m4_invalid_graphs(&groups)?;
        m8_midi::verify_m8_invalid_graphs()?;
        m9_presets::verify_m9_invalid_graphs(&groups)?;
    }
    Ok(())
}
