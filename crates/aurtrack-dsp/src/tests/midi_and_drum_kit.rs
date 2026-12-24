use std::collections::BTreeMap;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NodeId, NoteEvent, SampleRate,
    StereoBlock, Velocity,
};
use aurtrack_graph::{
    Connection, IO_MIDI_CC, IO_PITCH_BEND, Node, NodeGraph, PRESET_DRUM_KIT, PRESET_SYNTH_BASIC,
    PortRef, builtin_groups, node_types,
};

use super::{BoxError, TestResult, group_by_id, make_ctx};
use crate::{
    CompileOptions, DEFAULT_POLYPHONY, IrOp, SampleBank, compile_graph, compile_graph_ir,
    compile_group,
};

fn nid(name: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(name)?)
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

#[test]
fn sustain_pedal_cc64_holds_released_note_until_pedal_up_and_all_notes_off_clears() -> TestResult {
    let groups = builtin_groups();
    let synth = group_by_id(&groups, PRESET_SYNTH_BASIC)?;
    let mut proc = compile_group(&synth, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let input = StereoBlock::with_capacity(0);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);

    // 按下 C4 并踩下延音踏板（CC 64 = 1.0）。
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
        velocity: Velocity::new(0.85),
    });
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 64,
        value: 1.0,
    });
    for b in 0..20 {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        events.clear();
    }
    assert_eq!(proc.active_voices(), 1);

    // 释放琴键（NoteOff），因延音踏板仍踩下，声部必须持续保持发声超过释音时长（0.25s = ~188 块）。
    events.push_note(NoteEvent::NoteOff {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
    });
    for b in 20..320 {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        events.clear();
    }
    let (held_l, held_r) = output.peak();
    assert_eq!(proc.active_voices(), 1, "延音踏板踩下期间声部不得提前释放");
    assert!(
        held_l > 0.05 && held_r > 0.05,
        "延音保持期间应持续输出稳定信号：({held_l}, {held_r})"
    );

    // 抬起延音踏板（CC 64 = 0.0）后，声部应立即进入 Release 并最终归零回收。
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 64,
        value: 0.0,
    });
    for b in 320..650 {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        events.clear();
    }
    assert_eq!(proc.active_voices(), 0, "延音踏板抬起后声部应完全释放");
    let (tail_l, tail_r) = output.peak();
    assert!(tail_l < 1.0e-6 && tail_r < 1.0e-6);

    // 验证 AllNotesOff 同时清除延音状态并释放延音中的声部。
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 64,
        value: 1.0,
    });
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 2,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(0.8),
    });
    events.push_note(NoteEvent::NoteOff {
        sample_offset: 16,
        note_id: 2,
        pitch: MidiPitch::A4,
    });
    for b in 650..670 {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        events.clear();
    }
    assert_eq!(proc.active_voices(), 1);

    events.push_note(NoteEvent::AllNotesOff { sample_offset: 0 });
    for b in 670..1020 {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        events.clear();
    }
    assert_eq!(
        proc.active_voices(),
        0,
        "AllNotesOff 必须清除延音踏板并释放全部声部"
    );
    Ok(())
}

#[test]
fn pitch_bend_shifts_oscillator_frequency_by_two_semitones() -> TestResult {
    // 构造纯净正弦乐器图，精确测量弯音 ±1.0 对应的 ±2 半音频率比。
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("note", node_types::NOTE_INPUT),
        ("sep", node_types::NOTE_SEPARATE),
        ("osc", node_types::OSC_SINE),
        ("st", node_types::STEREO_FROM_MONO),
        ("out", node_types::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    wire(
        &mut g,
        &[
            ("note", "note", "sep", "note"),
            ("sep", "pitch_hz", "osc", "freq"),
            ("osc", "out", "st", "audio"),
            ("st", "out", "out", "audio"),
        ],
    )?;

    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 4)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let measure_crossings =
        |p: &mut crate::CompiledGroupProcessor, bend: f32| -> Result<usize, BoxError> {
            p.reset();
            let empty = StereoBlock::with_capacity(0);
            let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
            let mut events = EventBuffer::with_capacity(4, 0);
            events.push_note(NoteEvent::PitchBend {
                sample_offset: 0,
                value: bend,
            });
            events.push_note(NoteEvent::NoteOn {
                sample_offset: 0,
                note_id: 1,
                pitch: MidiPitch::A4,
                velocity: Velocity::new(1.0),
            });
            let mut prev = 0.0_f32;
            let mut crossings = 0usize;
            for b in 0..375 {
                p.process(
                    &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
                    empty.as_slice(),
                    out.as_slice_mut(),
                    &events,
                )?;
                events.clear();
                for &s in out.left() {
                    if prev <= 0.0 && s > 0.0 {
                        crossings += 1;
                    }
                    prev = s;
                }
            }
            Ok(crossings)
        };

    let c_zero = measure_crossings(&mut proc, 0.0)?;
    let c_up = measure_crossings(&mut proc, 1.0)?;
    let c_down = measure_crossings(&mut proc, -1.0)?;

    let expected_up = 2.0_f64.powf(2.0 / 12.0);
    let expected_down = 2.0_f64.powf(-2.0 / 12.0);
    let ratio_up = c_up as f64 / c_zero.max(1) as f64;
    let ratio_down = c_down as f64 / c_zero.max(1) as f64;

    assert!(
        (ratio_up - expected_up).abs() < 0.01,
        "+1.0 弯音频率比应为 2^(2/12)≈{expected_up:.5}，实测 {ratio_up:.5}（zero={c_zero}, up={c_up}）"
    );
    assert!(
        (ratio_down - expected_down).abs() < 0.01,
        "-1.0 弯音频率比应为 2^(-2/12)≈{expected_down:.5}，实测 {ratio_down:.5}（zero={c_zero}, down={c_down}）"
    );
    Ok(())
}

#[test]
fn io_pitch_bend_and_io_midi_cc_sample_accurate_cse_and_reset() -> TestResult {
    // 左声道输出 io.pitch_bend（双节点测试 CSE 合并），右声道输出 io.midi_cc(1) + io.midi_cc(74)。
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("pb1", IO_PITCH_BEND),
        ("pb2", IO_PITCH_BEND),
        ("pb_sum", node_types::MATH_ADD),
        ("cc1", IO_MIDI_CC),
        ("cc_sum", node_types::MATH_ADD),
        ("st_l", node_types::STEREO_PAN),
        ("st_r", node_types::STEREO_PAN),
        ("mix", node_types::STEREO_MIX),
        ("out", node_types::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    g.add_node(Node::new(nid("cc74")?, IO_MIDI_CC).with_param("cc", 74.0))?;
    if let Some(n) = g.nodes.get_mut(&nid("st_l")?) {
        n.params.insert("pan".to_owned(), -1.0);
    }
    if let Some(n) = g.nodes.get_mut(&nid("st_r")?) {
        n.params.insert("pan".to_owned(), 1.0);
    }
    wire(
        &mut g,
        &[
            ("pb1", "out", "pb_sum", "a"),
            ("pb2", "out", "pb_sum", "b"),
            ("cc1", "out", "cc_sum", "a"),
            ("cc74", "out", "cc_sum", "b"),
            ("pb_sum", "out", "st_l", "audio"),
            ("cc_sum", "out", "st_r", "audio"),
            ("st_l", "out", "mix", "audio"),
            ("st_r", "out", "mix", "audio"),
            ("mix", "out", "out", "audio"),
        ],
    )?;

    // 验证 CSE 合并重复的 io.pitch_bend 节点。
    let ir = compile_graph_ir(
        &g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    let pb_count = ir
        .instructions
        .iter()
        .filter(|i| matches!(i.op, IrOp::PitchBendInput))
        .count();
    assert_eq!(pb_count, 1, "CSE 应合并重复的 IrOp::PitchBendInput");

    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let empty = StereoBlock::with_capacity(0);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 0);

    // 块内偏移 19 触发 PitchBend=0.5，偏移 37 触发 CC1=0.25 与 CC74=0.6。
    events.push_note(NoteEvent::PitchBend {
        sample_offset: 19,
        value: 0.5,
    });
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 37,
        controller: 1,
        value: 0.25,
    });
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 37,
        controller: 74,
        value: 0.6,
    });
    proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        empty.as_slice(),
        out.as_slice_mut(),
        &events,
    )?;

    for i in 0..19 {
        assert_eq!(out.left()[i], 0.0);
        assert_eq!(out.right()[i], 0.0);
    }
    for i in 19..37 {
        assert!((out.left()[i] - 1.0).abs() < 1.0e-5);
        assert!(out.right()[i].abs() < 1.0e-6);
    }
    for i in 37..DEFAULT_BLOCK_SIZE {
        assert!((out.left()[i] - 1.0).abs() < 1.0e-5);
        assert!((out.right()[i] - 0.85).abs() < 1.0e-5);
    }

    // 非有限数与超界输入必须安全清洗，reset() 后归零。
    events.clear();
    events.push_note(NoteEvent::PitchBend {
        sample_offset: 0,
        value: f32::NAN,
    });
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 1,
        value: 2.5,
    });
    events.push_note(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 74,
        value: -0.5,
    });
    proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, DEFAULT_BLOCK_SIZE as i64),
        empty.as_slice(),
        out.as_slice_mut(),
        &events,
    )?;
    assert!(out.left()[0].abs() < 1.0e-6);
    assert!((out.right()[0] - 1.0).abs() < 1.0e-5);

    proc.reset();
    events.clear();
    proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        empty.as_slice(),
        out.as_slice_mut(),
        &events,
    )?;
    assert_eq!(out.left()[0], 0.0);
    assert_eq!(out.right()[0], 0.0);
    Ok(())
}

fn render_drum_hit(
    proc: &mut crate::CompiledGroupProcessor,
    midi: u8,
    total_blocks: usize,
) -> Result<(Vec<f32>, f32, usize), BoxError> {
    proc.reset();
    let empty = StereoBlock::with_capacity(0);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(4, 0);
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::new(midi)?,
        velocity: Velocity::new(0.95),
    });

    let mut samples = Vec::with_capacity(total_blocks * DEFAULT_BLOCK_SIZE);
    let mut peak = 0.0_f32;
    for b in 0..total_blocks {
        if b == 12 {
            events.push_note(NoteEvent::NoteOff {
                sample_offset: 0,
                note_id: 1,
                pitch: MidiPitch::new(midi)?,
            });
        }
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            empty.as_slice(),
            out.as_slice_mut(),
            &events,
        )?;
        events.clear();
        for &s in out.left() {
            assert!(s.is_finite());
            peak = peak.max(s.abs());
            samples.push(s);
        }
    }

    // 统计前 40 ms（1920 帧）内的过零次数以区分频谱重心。
    let zc_window = samples.len().min(1920);
    let mut crossings = 0usize;
    for w in samples[..zc_window].windows(2) {
        if (w[0] <= 0.0 && w[1] > 0.0) || (w[0] >= 0.0 && w[1] < 0.0) {
            crossings += 1;
        }
    }
    Ok((samples, peak, crossings))
}

fn window_rms(samples: &[f32], start: usize, end: usize) -> f32 {
    let slice = &samples[start.min(samples.len())..end.min(samples.len())];
    if slice.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = slice.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / slice.len() as f64).sqrt() as f32
}

#[test]
fn preset_drum_kit_four_gm_voices_are_distinct_and_open_hat_sustains_longer() -> TestResult {
    let groups = builtin_groups();
    let kit = group_by_id(&groups, PRESET_DRUM_KIT)?;
    let mut proc = compile_group(&kit, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    // 48 kHz 下 420 块 = 560 ms，足以覆盖底鼓/开镲完整衰减并验证声部回收。
    let (kick, kick_peak, kick_zc) = render_drum_hit(&mut proc, 36, 420)?;
    assert_eq!(proc.active_voices(), 0, "底鼓应自然衰减回收声部");
    let (snare, snare_peak, snare_zc) = render_drum_hit(&mut proc, 38, 420)?;
    assert_eq!(proc.active_voices(), 0, "军鼓应自然衰减回收声部");
    let (chat, chat_peak, chat_zc) = render_drum_hit(&mut proc, 42, 420)?;
    assert_eq!(proc.active_voices(), 0, "闭镲应自然衰减回收声部");
    let (ohat, ohat_peak, ohat_zc) = render_drum_hit(&mut proc, 46, 420)?;
    assert_eq!(proc.active_voices(), 0, "开镲应自然衰减回收声部");

    assert!(kick_peak > 0.25, "底鼓峰值过低：{kick_peak}");
    assert!(snare_peak > 0.15, "军鼓峰值过低：{snare_peak}");
    assert!(chat_peak > 0.10, "闭镲峰值过低：{chat_peak}");
    assert!(ohat_peak > 0.10, "开镲峰值过低：{ohat_peak}");

    // 频谱区分度：底鼓过零最少 < 军鼓 < 高通金属踩镲。
    assert!(
        kick_zc < snare_zc && snare_zc < chat_zc,
        "四鼓声部频谱重心应明显区分：kick_zc={kick_zc}, snare_zc={snare_zc}, chat_zc={chat_zc}, ohat_zc={ohat_zc}"
    );
    assert!(
        ohat_zc > snare_zc,
        "开镲应明显高频于军鼓：{ohat_zc} vs {snare_zc}"
    );

    // 尾音对比（60..240 ms = 2880..11520 帧 @ 48 kHz）：开镲持续能量应远大于闭镲。
    let chat_tail_rms = window_rms(&chat, 2880, 11_520);
    let ohat_tail_rms = window_rms(&ohat, 2880, 11_520);
    assert!(
        ohat_tail_rms > chat_tail_rms * 5.0 && ohat_tail_rms > 0.01,
        "开镲持续时长应显著长于闭镲：open_rms={ohat_tail_rms:.5}, closed_rms={chat_tail_rms:.5}"
    );

    // 确认底鼓与军鼓波形明显不同。
    let diff_ks: f32 = kick[..1024]
        .iter()
        .zip(&snare[..1024])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(diff_ks > 0.2, "底鼓与军鼓波形差异过小：{diff_ks}");
    Ok(())
}
