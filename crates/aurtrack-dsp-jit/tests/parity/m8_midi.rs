use std::collections::BTreeMap;

use aurtrack_core::{
    BlockProcessor, EventBuffer, GroupId, MidiPitch, NodeId, NoteEvent, ParamEvent, StereoBlock,
    Velocity,
};
use aurtrack_dsp::{
    CompileOptions, DEFAULT_POLYPHONY, IrOp, SampleBank, ValType, compile_graph_ir,
    compile_group_ir,
};
use aurtrack_dsp_jit::{JitError, compile_jit_backend};
use aurtrack_graph::{
    Connection, IO_MIDI_CC, IO_PITCH_BEND, Node, NodeGraph, NodeGroup, PRESET_DRUM_KIT, PortRef,
    node_types as nt,
};

use super::{BLOCK_SIZES, BoxError, compare_block, make_ctx, make_pair};

fn nid(id: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(id)?)
}

fn wire(g: &mut NodeGraph, edges: &[(&str, &str, &str, &str)]) -> Result<(), BoxError> {
    for &(fn_, fp, tn, tp) in edges {
        g.connect(Connection::new(
            PortRef::new(nid(fn_)?, fp),
            PortRef::new(nid(tn)?, tp),
        ))?;
    }
    Ok(())
}

/// 构造组合 `io.pitch_bend` + `io.midi_cc`（含常量 CC 1 / 74 与音符索引驱动的动态 CC 读取）的自定义测试图。
fn build_midi_io_graph() -> Result<NodeGraph, BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("note", nt::NOTE_INPUT),
        ("sep", nt::NOTE_SEPARATE),
        ("pb", IO_PITCH_BEND),
        ("cc_mod", IO_MIDI_CC),
        ("cc_dyn", IO_MIDI_CC),
        ("pb_scale", nt::MATH_MUL),
        ("freq_mod", nt::MATH_ADD),
        ("osc", nt::OSC_SINE),
        ("adsr", nt::ENV_ADSR),
        ("env_vel", nt::MATH_MUL),
        ("cc_bias", nt::MATH_ADD),
        ("gain_mod", nt::MATH_MUL),
        ("sig", nt::MATH_MUL),
        ("pan", nt::STEREO_PAN),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    g.add_node(Node::new(nid("cc_filter")?, IO_MIDI_CC).with_param("cc", 74.0))?;
    if let Some(n) = g.nodes.get_mut(&nid("pb_scale")?) {
        n.params.insert("b".to_owned(), 40.0);
    }
    if let Some(n) = g.nodes.get_mut(&nid("cc_bias")?) {
        n.params.insert("b".to_owned(), 0.25);
    }
    if let Some(n) = g.nodes.get_mut(&nid("adsr")?) {
        n.params.insert("attack".to_owned(), 0.005);
        n.params.insert("decay".to_owned(), 0.12);
        n.params.insert("sustain".to_owned(), 0.7);
        n.params.insert("release".to_owned(), 0.15);
    }
    wire(
        &mut g,
        &[
            ("note", "note", "sep", "note"),
            ("sep", "note_index", "cc_dyn", "cc"),
            ("pb", "out", "pb_scale", "a"),
            ("sep", "pitch_hz", "freq_mod", "a"),
            ("pb_scale", "out", "freq_mod", "b"),
            ("freq_mod", "out", "osc", "freq"),
            ("sep", "gate", "adsr", "gate"),
            ("adsr", "out", "env_vel", "a"),
            ("sep", "velocity", "env_vel", "b"),
            ("cc_mod", "out", "cc_bias", "a"),
            ("env_vel", "out", "gain_mod", "a"),
            ("cc_bias", "out", "gain_mod", "b"),
            ("osc", "out", "sig", "a"),
            ("gain_mod", "out", "sig", "b"),
            ("sig", "out", "pan", "audio"),
            ("cc_filter", "out", "pan", "pan"),
            ("pan", "out", "out", "audio"),
        ],
    )?;
    // 将 cc_dyn 合并入右/主路径避免被 DCE 消除：改为叠加进 pan 前的信号。
    g.add_node(Node::new(nid("dyn_scale")?, nt::MATH_MUL).with_param("b", 0.2))?;
    g.add_node(Node::new(nid("sig_sum")?, nt::MATH_ADD))?;
    g.disconnect(
        &PortRef::new(nid("sig")?, "out"),
        &PortRef::new(nid("pan")?, "audio"),
    );
    wire(
        &mut g,
        &[
            ("cc_dyn", "out", "dyn_scale", "a"),
            ("sig", "out", "sig_sum", "a"),
            ("dyn_scale", "out", "sig_sum", "b"),
            ("sig_sum", "out", "pan", "audio"),
        ],
    )?;
    Ok(g)
}

/// 专项校验 `preset.drum.kit` 敲击 GM 四声部（36/38/42/46）及自定义 `io.pitch_bend` / `io.midi_cc`
/// 在延音、弯音、CC 与边缘值下的 JIT 按位一致性（`max_diff == 0.0`）。
pub(crate) fn run_drum_kit_and_midi_io_parity(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    verify_drum_kit_four_zones_parity(groups)?;
    verify_custom_midi_io_parity()?;
    Ok(())
}

fn verify_drum_kit_four_zones_parity(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    let kit_id = GroupId::new(PRESET_DRUM_KIT)?;
    let kit = groups.get(&kit_id).ok_or("缺少 preset.drum.kit")?;
    let bank = SampleBank::new();
    let empty = StereoBlock::with_capacity(0);
    let mut ref_out = StereoBlock::with_capacity(128);
    let mut jit_out = StereoBlock::with_capacity(128);
    let mut events = EventBuffer::with_capacity(16, 8);
    let hits: [(usize, u8, u32); 4] = [(0, 36, 1), (18, 38, 2), (36, 42, 3), (54, 46, 4)];

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(kit, groups, &bank, options)?;
        let hat_decay_id = compiled.param_id("hat_decay").ok_or("缺少 hat_decay")?;
        let drive_id = compiled.param_id("drive").ok_or("缺少 drive")?;
        let (mut reference, mut candidate) = make_pair(compiled, DEFAULT_POLYPHONY)?;
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);

        for block_idx in 0..120_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            for &(start_b, midi, note_id) in &hits {
                if block_idx == start_b {
                    events.push_note(NoteEvent::NoteOn {
                        sample_offset: (note_id * 3) % (frames as u32),
                        note_id,
                        pitch: MidiPitch::new(midi)?,
                        velocity: Velocity::new(0.9),
                    });
                } else if block_idx == start_b + 8 {
                    events.push_note(NoteEvent::NoteOff {
                        sample_offset: 0,
                        note_id,
                        pitch: MidiPitch::new(midi)?,
                    });
                }
            }
            if block_idx == 24 {
                events.push_param(ParamEvent::new((5 % frames) as u32, drive_id, 2.4));
            } else if block_idx == 56 {
                events.push_param(ParamEvent::new((9 % frames) as u32, hat_decay_id, 0.45));
            }

            let ctx = make_ctx(frames, frame_pos);
            reference.process(&ctx, empty.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, empty.as_slice(), jit_out.as_slice_mut(), &events)?;
            assert_eq!(candidate.active_voices(), reference.active_voices());
            compare_block(
                "preset.drum.kit(36/38/42/46)",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            frame_pos += frames;
        }
        assert!(max_peak > 0.1, "鼓组四声部输出峰值过低：{max_peak}");
        assert_eq!(max_diff, 0.0, "鼓组四声部 JIT 偏差必须为 0.000e0");
        println!(
            "[parity] preset.drum.kit(36/38/42/46, opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
            options.optimize
        );
    }
    Ok(())
}

fn verify_custom_midi_io_parity() -> Result<(), BoxError> {
    let graph = build_midi_io_graph()?;
    let empty_groups = BTreeMap::new();
    let bank = SampleBank::new();
    let empty = StereoBlock::with_capacity(0);
    let mut ref_out = StereoBlock::with_capacity(128);
    let mut jit_out = StereoBlock::with_capacity(128);
    let mut events = EventBuffer::with_capacity(16, 0);

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_graph_ir(&graph, &empty_groups, &bank, options)?;
        let (mut reference, mut candidate) = make_pair(compiled, DEFAULT_POLYPHONY)?;
        let (mut frame_pos, mut max_diff, mut max_peak) = (0_usize, 0.0_f32, 0.0_f32);

        for block_idx in 0..96_usize {
            let frames = BLOCK_SIZES[block_idx % BLOCK_SIZES.len()];
            events.clear();
            match block_idx {
                0 => {
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 0,
                        controller: 64,
                        value: 1.0,
                    });
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 5 % frames as u32,
                        controller: 1,
                        value: 0.75,
                    });
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 7 % frames as u32,
                        controller: 60,
                        value: 0.45,
                    });
                    events.push_note(NoteEvent::NoteOn {
                        sample_offset: 0,
                        note_id: 1,
                        pitch: MidiPitch::C4,
                        velocity: Velocity::new(0.85),
                    });
                },
                12 => {
                    events.push_note(NoteEvent::PitchBend {
                        sample_offset: 11 % frames as u32,
                        value: 0.8,
                    });
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 17 % frames as u32,
                        controller: 74,
                        value: 0.65,
                    });
                },
                24 => {
                    // 踩延音期间松手，声部应继续保持。
                    events.push_note(NoteEvent::NoteOff {
                        sample_offset: 3 % frames as u32,
                        note_id: 1,
                        pitch: MidiPitch::C4,
                    });
                },
                36 => {
                    events.push_note(NoteEvent::PitchBend {
                        sample_offset: 9 % frames as u32,
                        value: -1.0,
                    });
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 9 % frames as u32,
                        controller: 1,
                        value: f32::NAN,
                    });
                },
                48 => {
                    events.push_note(NoteEvent::PitchBend {
                        sample_offset: 0,
                        value: f32::INFINITY,
                    });
                    events.push_note(NoteEvent::ControlChange {
                        sample_offset: 5 % frames as u32,
                        controller: 64,
                        value: 0.0,
                    });
                },
                _ => {},
            }

            let ctx = make_ctx(frames, frame_pos);
            reference.process(&ctx, empty.as_slice(), ref_out.as_slice_mut(), &events)?;
            candidate.process(&ctx, empty.as_slice(), jit_out.as_slice_mut(), &events)?;
            assert_eq!(candidate.active_voices(), reference.active_voices());
            compare_block(
                "midi_io_graph",
                block_idx,
                frames,
                &ref_out,
                &jit_out,
                &mut max_diff,
                &mut max_peak,
            );
            frame_pos += frames;
        }
        assert!(max_peak > 0.1, "自定义 MIDI I/O 图峰值过低：{max_peak}");
        assert_eq!(max_diff, 0.0, "自定义 MIDI I/O 图 JIT 偏差必须为 0.000e0");
        println!(
            "[parity] custom_midi_io (opt={}): max_diff={max_diff:.3e}, peak={max_peak:.4}",
            options.optimize
        );
    }
    Ok(())
}

/// 校验 `PitchBendInput` / `MidiCcInput` 的非法结果类型与立体声操作数被静态校验拒绝。
pub(crate) fn verify_m8_invalid_graphs() -> Result<(), BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("in", nt::AUDIO_INPUT),
        ("pb", IO_PITCH_BEND),
        ("cc", IO_MIDI_CC),
        ("sum", nt::MATH_ADD),
        ("st", nt::STEREO_FROM_MONO),
        ("mix", nt::STEREO_MIX),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    wire(
        &mut g,
        &[
            ("pb", "out", "sum", "a"),
            ("cc", "out", "sum", "b"),
            ("sum", "out", "st", "audio"),
            ("in", "audio", "mix", "audio"),
            ("st", "out", "mix", "audio"),
            ("mix", "out", "out", "audio"),
        ],
    )?;
    let ir = compile_graph_ir(
        &g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;

    let mut bad_pb = ir.clone();
    let mut patched = false;
    for instr in &mut bad_pb.instructions {
        if matches!(instr.op, IrOp::PitchBendInput) {
            instr.val_type = ValType::Stereo;
            patched = true;
            break;
        }
    }
    assert!(patched, "未找到 PitchBendInput 指令");
    assert!(matches!(
        compile_jit_backend(&bad_pb),
        Err(JitError::InvalidGraph(_))
    ));

    let stereo_val = ir
        .instructions
        .iter()
        .find(|i| matches!(i.op, IrOp::AudioInput))
        .map(|i| i.result)
        .ok_or("未找到 AudioInput 指令")?;
    let mut bad_cc_op = ir.clone();
    let mut patched_cc = false;
    for instr in &mut bad_cc_op.instructions {
        if let IrOp::MidiCcInput { ref mut cc } = instr.op {
            *cc = stereo_val;
            patched_cc = true;
            break;
        }
    }
    assert!(patched_cc, "未找到 MidiCcInput 指令");
    assert!(matches!(
        compile_jit_backend(&bad_cc_op),
        Err(JitError::InvalidGraph(_))
    ));

    let mut bad_cc_res = ir;
    for instr in &mut bad_cc_res.instructions {
        if matches!(instr.op, IrOp::MidiCcInput { .. }) {
            instr.val_type = ValType::Stereo;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_cc_res),
        Err(JitError::InvalidGraph(_))
    ));
    Ok(())
}
