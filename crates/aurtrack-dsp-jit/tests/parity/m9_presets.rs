use std::collections::BTreeMap;
use std::f32::consts::TAU;

use aurtrack_core::{
    BlockProcessor, EventBuffer, GroupId, MidiPitch, NoteEvent, ParamEvent, SampleRate,
    StereoBlock, Velocity,
};
use aurtrack_dsp::{
    CompileOptions, DEFAULT_POLYPHONY, IrOp, SampleBank, ValType, compile_group_ir,
};
use aurtrack_dsp_jit::{JitError, compile_jit_backend};
use aurtrack_graph::{
    NodeGroup, PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_PHASER,
    PRESET_SYNTH_PLUCK,
};

use super::{BLOCK_SIZES, BoxError, compare_block, make_ctx, make_pair};

fn group_ref<'a>(
    groups: &'a BTreeMap<GroupId, NodeGroup>,
    raw_id: &str,
) -> Result<&'a NodeGroup, BoxError> {
    let id = GroupId::new(raw_id)?;
    groups
        .get(&id)
        .ok_or_else(|| format!("内置预设缺少 {raw_id}").into())
}

/// 专项校验 M9 五个新透明预设的 JIT 按位一致性与核心声学行为。
pub(crate) fn run_m9_presets_parity(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    verify_limiter_parity(groups)?;
    verify_gate_parity(groups)?;
    verify_phaser_and_bitcrusher_parity(groups)?;
    verify_pluck_parity(groups)?;
    Ok(())
}

fn verify_limiter_parity(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    let group = group_ref(groups, PRESET_FX_LIMITER)?;
    let bank = SampleBank::new();
    let sr = SampleRate::DEFAULT.as_f32();
    let ceiling_lin = 10.0_f32.powf(-1.5 / 20.0);

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(group, groups, &bank, options)?;
        let drive_id = compiled.param_id("drive_db").ok_or("缺少 drive_db")?;
        let ceil_id = compiled.param_id("ceiling_db").ok_or("缺少 ceiling_db")?;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        reference.set_initial_params([("drive_db", 18.0), ("ceiling_db", -1.5)])?;
        candidate.set_initial_params([("drive_db", 18.0), ("ceiling_db", -1.5)])?;

        let mut input = StereoBlock::with_capacity(128);
        let mut ref_out = StereoBlock::with_capacity(128);
        let mut jit_out = StereoBlock::with_capacity(128);
        let mut events = EventBuffer::with_capacity(0, 4);
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);

        for block_idx in 0..64_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            if block_idx == 28 {
                events.push_param(ParamEvent::new(0, drive_id, 12.0));
                events.push_param(ParamEvent::new(4 % frames as u32, ceil_id, -3.0));
            }
            for i in 0..frames {
                let t = (frame_pos + i) as f32 / sr;
                input.left_mut()[i] = 0.9 * (TAU * 330.0 * t).sin();
                input.right_mut()[i] = 0.5 * (TAU * 440.0 * t).cos();
            }
            let ctx = make_ctx(frames, frame_pos);
            reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
            compare_block(
                "preset.fx.limiter",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            if block_idx < 28 {
                let (pl, pr) = jit_out.peak();
                assert!(pl <= ceiling_lin + 1.0e-5 && pr <= ceiling_lin + 1.0e-5);
            }
            frame_pos += frames;
        }
        assert!(max_peak > ceiling_lin * 0.9);
        assert_eq!(max_diff, 0.0, "limiter JIT 偏差必须为 0.000e0");
        println!(
            "[parity] preset.fx.limiter (opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
            options.optimize
        );
    }
    Ok(())
}

fn verify_gate_parity(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    let group = group_ref(groups, PRESET_FX_GATE)?;
    let bank = SampleBank::new();
    let sr = SampleRate::DEFAULT.as_f32();

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(group, groups, &bank, options)?;
        assert!(compiled.has_sidechain_input());
        let thresh_id = compiled
            .param_id("threshold_db")
            .ok_or("缺少 threshold_db")?;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        reference.set_initial_params([("threshold_db", -30.0), ("hold_ms", 10.0)])?;
        candidate.set_initial_params([("threshold_db", -30.0), ("hold_ms", 10.0)])?;

        let mut audio = StereoBlock::with_capacity(128);
        let mut sc_buf = StereoBlock::with_capacity(128);
        let mut ref_out = StereoBlock::with_capacity(128);
        let mut jit_out = StereoBlock::with_capacity(128);
        let mut events = EventBuffer::with_capacity(0, 4);
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);
        let (mut closed_peak, mut open_peak) = (0.0_f32, 0.0_f32);

        for block_idx in 0..96_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            sc_buf.clear();
            for i in 0..frames {
                let t = (frame_pos + i) as f32 / sr;
                audio.left_mut()[i] = 0.6 * (TAU * 260.0 * t).sin();
                audio.right_mut()[i] = 0.6 * (TAU * 390.0 * t).cos();
            }
            if block_idx == 48 {
                events.push_param(ParamEvent::new(3 % frames as u32, thresh_id, -24.0));
            }
            // 0..24: 静音外部侧链（关闭）；24..60: 脉冲外部侧链（含 NaN/Inf 防御，打开）；60..96: None 回退自检测。
            let sc_slice = if block_idx < 24 {
                Some(sc_buf.as_slice())
            } else if block_idx < 60 {
                for i in 0..frames {
                    sc_buf.left_mut()[i] = if block_idx == 32 && i == 2 {
                        f32::NAN
                    } else if block_idx == 32 && i == 3 {
                        f32::INFINITY
                    } else {
                        0.9
                    };
                    sc_buf.right_mut()[i] = -0.85;
                }
                Some(sc_buf.as_slice())
            } else {
                None
            };

            let ctx = make_ctx(frames, frame_pos);
            reference.process_with_sidechain(
                &ctx,
                audio.as_slice(),
                sc_slice,
                ref_out.as_slice_mut(),
                &events,
            )?;
            candidate.process_with_sidechain(
                &ctx,
                audio.as_slice(),
                sc_slice,
                jit_out.as_slice_mut(),
                &events,
            )?;
            compare_block(
                "preset.fx.gate",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            if block_idx == 20 {
                let (pl, pr) = jit_out.peak();
                closed_peak = pl.max(pr);
            } else if block_idx == 44 {
                let (pl, pr) = jit_out.peak();
                open_peak = pl.max(pr);
            }
            frame_pos += frames;
        }
        assert!(closed_peak < 0.01 && open_peak > 0.45);
        assert_eq!(max_diff, 0.0, "gate JIT 偏差必须为 0.000e0");
        println!(
            "[parity] preset.fx.gate (opt={}, sc+None): max_diff={max_diff:.3e}, closed={closed_peak:.4}, open={open_peak:.4}",
            options.optimize
        );
    }
    Ok(())
}

fn verify_phaser_and_bitcrusher_parity(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    let bank = SampleBank::new();
    let sr = SampleRate::DEFAULT.as_f32();
    let cases = [
        (PRESET_FX_PHASER, "rate", 2.5, "depth", 0.9),
        (PRESET_FX_BITCRUSHER, "bits", 5.0, "tone", 2400.0),
    ];

    for (preset_id, p1, v1, p2, v2) in cases {
        let group = group_ref(groups, preset_id)?;
        for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
            let compiled = compile_group_ir(group, groups, &bank, options)?;
            let id1 = compiled.param_id(p1).ok_or("缺少参数 1")?;
            let id2 = compiled.param_id(p2).ok_or("缺少参数 2")?;
            let (mut reference, mut candidate) = make_pair(compiled, 1)?;

            let mut input = StereoBlock::with_capacity(128);
            let mut ref_out = StereoBlock::with_capacity(128);
            let mut jit_out = StereoBlock::with_capacity(128);
            let mut events = EventBuffer::with_capacity(0, 4);
            let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);
            let mut max_lr_diff = 0.0_f32;

            for block_idx in 0..80_usize {
                let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
                events.clear();
                if block_idx == 20 {
                    events.push_param(ParamEvent::new(5 % frames as u32, id1, v1));
                    events.push_param(ParamEvent::new(9 % frames as u32, id2, v2));
                }
                for i in 0..frames {
                    let t = (frame_pos + i) as f32 / sr;
                    let s = 0.65 * (TAU * 880.0 * t).sin();
                    input.left_mut()[i] = s;
                    input.right_mut()[i] = s;
                }
                let ctx = make_ctx(frames, frame_pos);
                reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
                candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
                compare_block(
                    preset_id,
                    block_idx,
                    frames,
                    &ref_out,
                    &jit_out,
                    &mut max_diff,
                    &mut max_peak,
                );
                for i in 0..frames {
                    max_lr_diff = max_lr_diff.max((jit_out.left()[i] - jit_out.right()[i]).abs());
                }
                frame_pos += frames;
            }
            assert!(max_peak > 0.1);
            if preset_id == PRESET_FX_PHASER {
                assert!(max_lr_diff > 0.05, "移相器反相 LFO 应产生明显立体声差异");
            }
            assert_eq!(max_diff, 0.0, "{preset_id} JIT 偏差必须为 0.000e0");
            println!(
                "[parity] {preset_id} (opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
                options.optimize
            );
        }
    }
    Ok(())
}

fn verify_pluck_parity(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    let group = group_ref(groups, PRESET_SYNTH_PLUCK)?;
    let bank = SampleBank::new();
    let empty = StereoBlock::with_capacity(0);
    let mut ref_out = StereoBlock::with_capacity(128);
    let mut jit_out = StereoBlock::with_capacity(128);
    let mut events = EventBuffer::with_capacity(16, 4);
    let notes: [(usize, u8, u32); 3] = [(0, 21, 1), (16, 60, 2), (32, 108, 3)];

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(group, groups, &bank, options)?;
        let bright_id = compiled.param_id("brightness").ok_or("缺少 brightness")?;
        let (mut reference, mut candidate) = make_pair(compiled, DEFAULT_POLYPHONY)?;
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);

        for block_idx in 0..100_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            for &(start_b, midi, note_id) in &notes {
                if block_idx == start_b {
                    events.push_note(NoteEvent::NoteOn {
                        sample_offset: (note_id * 5) % frames as u32,
                        note_id,
                        pitch: MidiPitch::new(midi)?,
                        velocity: Velocity::new(0.85),
                    });
                } else if block_idx == start_b + 24 {
                    events.push_note(NoteEvent::NoteOff {
                        sample_offset: 0,
                        note_id,
                        pitch: MidiPitch::new(midi)?,
                    });
                }
            }
            if block_idx == 20 {
                events.push_param(ParamEvent::new(4 % frames as u32, bright_id, 0.25));
            }
            let ctx = make_ctx(frames, frame_pos);
            reference.process(&ctx, empty.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, empty.as_slice(), jit_out.as_slice_mut(), &events)?;
            assert_eq!(candidate.active_voices(), reference.active_voices());
            compare_block(
                "preset.synth.pluck",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            frame_pos += frames;
        }
        assert!(max_peak > 0.1, "拨弦合成器输出峰值过低：{max_peak}");
        assert_eq!(max_diff, 0.0, "pluck JIT 偏差必须为 0.000e0");
        println!(
            "[parity] preset.synth.pluck (MIDI 21/60/108, opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
            options.optimize
        );
    }
    Ok(())
}

/// 校验 M9 新增 `Limiter` / `Gate` / `Bitcrush` 状态槽越界、操作数与结果类型不合法均被静态校验拒绝。
pub(crate) fn verify_m9_invalid_graphs(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    let bank = SampleBank::new();

    // 1. Limiter
    let lim_ir = compile_group_ir(
        group_ref(groups, PRESET_FX_LIMITER)?,
        groups,
        &bank,
        CompileOptions::optimized(),
    )?;
    let mut bad_lim_slot = lim_ir.clone();
    bad_lim_slot.state_layout.limiters = 0;
    assert!(matches!(
        compile_jit_backend(&bad_lim_slot),
        Err(JitError::InvalidGraph(ref msg)) if msg.contains("Limiter")
    ));
    let mut bad_lim_op = lim_ir.clone();
    for instr in &mut bad_lim_op.instructions {
        if let IrOp::Limiter {
            ref mut audio,
            drive_db,
            ..
        } = instr.op
        {
            *audio = drive_db;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_lim_op),
        Err(JitError::InvalidGraph(_))
    ));
    let mut bad_lim_res = lim_ir;
    for instr in &mut bad_lim_res.instructions {
        if matches!(instr.op, IrOp::Limiter { .. }) {
            instr.val_type = ValType::Scalar;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_lim_res),
        Err(JitError::InvalidGraph(_))
    ));

    // 2. Gate（含侧链端口类型校验）
    let gate_ir = compile_group_ir(
        group_ref(groups, PRESET_FX_GATE)?,
        groups,
        &bank,
        CompileOptions::optimized(),
    )?;
    let mut bad_gate_slot = gate_ir.clone();
    bad_gate_slot.state_layout.gates = 0;
    assert!(matches!(
        compile_jit_backend(&bad_gate_slot),
        Err(JitError::InvalidGraph(ref msg)) if msg.contains("Gate")
    ));
    let mut bad_gate_sc = gate_ir;
    for instr in &mut bad_gate_sc.instructions {
        if let IrOp::Gate {
            ref mut sidechain,
            threshold_db,
            ..
        } = instr.op
        {
            *sidechain = Some(threshold_db);
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_gate_sc),
        Err(JitError::InvalidGraph(_))
    ));

    // 3. Bitcrush
    let bc_ir = compile_group_ir(
        group_ref(groups, PRESET_FX_BITCRUSHER)?,
        groups,
        &bank,
        CompileOptions::optimized(),
    )?;
    let mut bad_bc_slot = bc_ir.clone();
    bad_bc_slot.state_layout.bitcrushers = 0;
    assert!(matches!(
        compile_jit_backend(&bad_bc_slot),
        Err(JitError::InvalidGraph(ref msg)) if msg.contains("Bitcrush")
    ));
    let mut bad_bc_op = bc_ir;
    for instr in &mut bad_bc_op.instructions {
        if let IrOp::Bitcrush {
            ref mut audio,
            bits,
            ..
        } = instr.op
        {
            *audio = bits;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_bc_op),
        Err(JitError::InvalidGraph(_))
    ));
    Ok(())
}
