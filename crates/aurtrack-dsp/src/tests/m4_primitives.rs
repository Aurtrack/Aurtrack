use std::collections::BTreeMap;
use std::f32::consts::TAU;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NodeId, NoteEvent, ParamEvent,
    SampleRate, StereoBlock, Velocity,
};
use aurtrack_graph::{
    Connection, Node, NodeGraph, PRESET_SYNTH_PAD, PortRef, builtin_groups, node_types,
};

use super::{BoxError, TestResult, group_by_id, make_ctx, render_sine_rms};
use crate::{
    CompileOptions, CompiledGroupProcessor, DEFAULT_POLYPHONY, IrOp, SampleBank, UnaryOp,
    compile_graph, compile_graph_ir, compile_group,
};

fn nid(id: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(id)?)
}

fn wire(from_n: &str, from_p: &str, to_n: &str, to_p: &str) -> Result<Connection, BoxError> {
    Ok(Connection::new(
        PortRef::new(nid(from_n)?, from_p),
        PortRef::new(nid(to_n)?, to_p),
    ))
}

fn build_mono_effect(
    node_type: &str,
    params: &[(&str, f64)],
) -> Result<CompiledGroupProcessor, BoxError> {
    let mut g = NodeGraph::new();
    g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    g.add_node(Node::new(nid("split")?, node_types::MONO_TO_STEREO_SPLIT))?;
    let mut fx = Node::new(nid("fx")?, node_type);
    for &(k, v) in params {
        fx = fx.with_param(k, v);
    }
    g.add_node(fx)?;
    g.add_node(Node::new(nid("stereo")?, node_types::STEREO_FROM_MONO))?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    for c in [
        wire("in", "audio", "split", "audio")?,
        wire("split", "left", "fx", "audio")?,
        wire("fx", "out", "stereo", "audio")?,
        wire("stereo", "out", "out", "audio")?,
    ] {
        g.connect(c)?;
    }
    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    Ok(proc)
}

fn render_osc(
    node_type: &str,
    params: &[(&str, f64)],
    blocks: usize,
) -> Result<Vec<f32>, BoxError> {
    let mut g = NodeGraph::new();
    let mut osc = Node::new(nid("osc")?, node_type);
    for &(k, v) in params {
        osc = osc.with_param(k, v);
    }
    g.add_node(osc)?;
    g.add_node(Node::new(nid("stereo")?, node_types::STEREO_FROM_MONO))?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    g.connect(wire("osc", "out", "stereo", "audio")?)?;
    g.connect(wire("stereo", "out", "out", "audio")?)?;
    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let mut samples = Vec::with_capacity(blocks * DEFAULT_BLOCK_SIZE);
    for b in 0..blocks {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        samples.extend_from_slice(output.left());
    }
    Ok(samples)
}

#[test]
fn osc_square_pwm_and_triangle_polyblamp_semantics() -> TestResult {
    let s50 = render_osc(
        node_types::OSC_SQUARE,
        &[("freq", 440.0), ("pulse_width", 0.5)],
        75,
    )?;
    let s25 = render_osc(
        node_types::OSC_SQUARE,
        &[("freq", 440.0), ("pulse_width", 0.25)],
        75,
    )?;

    let mean50 = s50.iter().map(|&x| f64::from(x)).sum::<f64>() / s50.len() as f64;
    let mean25 = s25.iter().map(|&x| f64::from(x)).sum::<f64>() / s25.len() as f64;
    let transitions50 = s50.iter().filter(|&&x| x.abs() < 0.95).count();
    assert!(s50.iter().all(|x| x.is_finite() && x.abs() <= 1.05));
    assert!(s25.iter().all(|x| x.is_finite() && x.abs() <= 1.05));
    assert!(mean50.abs() < 0.03, "50% 方波均值应接近 0，实测 {mean50}");
    assert!(
        (mean25 + 0.5).abs() < 0.04,
        "25% 方波均值应接近 -0.5，实测 {mean25}"
    );
    assert!(
        transitions50 > 10,
        "PolyBLEP 跳变沿应存在平滑过渡样本：{transitions50}"
    );

    let st = render_osc(node_types::OSC_TRIANGLE, &[("freq", 440.0)], 75)?;
    let tri_mean = st.iter().map(|&x| f64::from(x)).sum::<f64>() / st.len() as f64;
    let tri_peak = st.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    let tri_rms = (st.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / st.len() as f64).sqrt();
    assert!(st.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    assert!(tri_mean.abs() < 0.02, "三角波直流偏置应接近 0：{tri_mean}");
    assert!(tri_peak > 0.95, "三角波峰值应接近 1.0：{tri_peak}");
    assert!((tri_rms - (1.0_f64 / 3.0).sqrt()).abs() < 0.03);
    Ok(())
}

#[test]
fn math_tanh_bounds_constant_folding_and_nan_safety() -> TestResult {
    // 1. 编译期常量折叠：VALUE_FLOAT(1.5) -> MATH_TANH 应折叠为常量。
    let mut const_g = NodeGraph::new();
    const_g.add_node(Node::new(nid("c")?, node_types::VALUE_FLOAT).with_param("value", 1.5))?;
    const_g.add_node(Node::new(nid("t")?, node_types::MATH_TANH))?;
    const_g.add_node(Node::new(nid("st")?, node_types::STEREO_FROM_MONO))?;
    const_g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    for c in [
        wire("c", "value", "t", "x")?,
        wire("t", "out", "st", "audio")?,
        wire("st", "out", "out", "audio")?,
    ] {
        const_g.connect(c)?;
    }

    let ir = compile_graph_ir(
        &const_g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    assert!(ir.stats().const_folded > 0);
    assert!(!ir.instructions.iter().any(|i| matches!(
        i.op,
        IrOp::Unary {
            op: UnaryOp::Tanh,
            ..
        }
    )));

    let mut proc = compile_graph(&const_g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE).as_slice(),
        out.as_slice_mut(),
        &EventBuffer::default(),
    )?;
    assert!((out.left()[0] - 1.5_f32.tanh()).abs() < 1.0e-6);

    // 2. 动态音频路径：极端输入有界于 [-1, 1]，NaN 归零。
    let mut dyn_g = NodeGraph::new();
    dyn_g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    dyn_g.add_node(Node::new(nid("split")?, node_types::MONO_TO_STEREO_SPLIT))?;
    dyn_g.add_node(Node::new(nid("t")?, node_types::MATH_TANH))?;
    dyn_g.add_node(Node::new(nid("st")?, node_types::STEREO_FROM_MONO))?;
    dyn_g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    for c in [
        wire("in", "audio", "split", "audio")?,
        wire("split", "left", "t", "x")?,
        wire("t", "out", "st", "audio")?,
        wire("st", "out", "out", "audio")?,
    ] {
        dyn_g.connect(c)?;
    }
    let mut dyn_proc = compile_graph(&dyn_g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    dyn_proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut()[0] = 25.0;
    input.left_mut()[1] = -25.0;
    input.left_mut()[2] = f32::NAN;
    input.left_mut()[3] = 0.5;
    dyn_proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        input.as_slice(),
        out.as_slice_mut(),
        &EventBuffer::default(),
    )?;
    assert!((out.left()[0] - 1.0).abs() < 1.0e-6 && (out.left()[1] + 1.0).abs() < 1.0e-6);
    assert_eq!(out.left()[2], 0.0);
    assert!((out.left()[3] - 0.5_f32.tanh()).abs() < 1.0e-6);
    Ok(())
}

#[test]
fn biquad_all_five_new_modes_frequency_responses() -> TestResult {
    let mut bp = build_mono_effect(
        node_types::FILTER_BIQUAD_BANDPASS,
        &[("cutoff", 1000.0), ("q", 2.0)],
    )?;
    let (i_c, o_c) = render_sine_rms(&mut bp, 1000.0, 35)?;
    bp.reset();
    let (i_lo, o_lo) = render_sine_rms(&mut bp, 100.0, 35)?;
    bp.reset();
    let (i_hi, o_hi) = render_sine_rms(&mut bp, 10_000.0, 35)?;
    assert!((o_c / i_c - 1.0).abs() < 0.05 && o_lo / i_lo < 0.12 && o_hi / i_hi < 0.12);

    let mut notch = build_mono_effect(
        node_types::FILTER_BIQUAD_NOTCH,
        &[("cutoff", 1000.0), ("q", 2.0)],
    )?;
    let (ni_c, no_c) = render_sine_rms(&mut notch, 1000.0, 35)?;
    notch.reset();
    let (ni_lo, no_lo) = render_sine_rms(&mut notch, 100.0, 35)?;
    notch.reset();
    let (ni_hi, no_hi) = render_sine_rms(&mut notch, 10_000.0, 35)?;
    assert!(no_c / ni_c < 0.05 && no_lo / ni_lo > 0.95 && no_hi / ni_hi > 0.95);

    let cases = [
        (node_types::FILTER_BIQUAD_PEAKING, 1000.0, 1.5, 1000.0, 80.0),
        (
            node_types::FILTER_BIQUAD_LOWSHELF,
            300.0,
            0.707,
            50.0,
            8000.0,
        ),
        (
            node_types::FILTER_BIQUAD_HIGHSHELF,
            3000.0,
            0.707,
            12_000.0,
            100.0,
        ),
    ];
    for (kind, cutoff, q, target_hz, far_hz) in cases {
        let mut flat = build_mono_effect(kind, &[("cutoff", cutoff), ("q", q), ("gain_db", 0.0)])?;
        let (fi, fo) = render_sine_rms(&mut flat, target_hz, 35)?;
        assert!((fo / fi - 1.0).abs() < 1.0e-4, "{kind} 0dB 应精确直通");

        let mut boost =
            build_mono_effect(kind, &[("cutoff", cutoff), ("q", q), ("gain_db", 12.0)])?;
        let (bi, bo) = render_sine_rms(&mut boost, target_hz, 35)?;
        boost.reset();
        let (bfi, bfo) = render_sine_rms(&mut boost, far_hz, 35)?;
        assert!(bo / bi > 3.2 && bo / bi < 4.5 && (bfo / bfi - 1.0).abs() < 0.15);

        let mut cut = build_mono_effect(kind, &[("cutoff", cutoff), ("q", q), ("gain_db", -12.0)])?;
        let (ci, co) = render_sine_rms(&mut cut, target_hz, 35)?;
        assert!(co / ci > 0.20 && co / ci < 0.34);
    }
    Ok(())
}

#[test]
fn env_follower_tracks_tone_burst_and_decays_in_silence() -> TestResult {
    let mut proc = build_mono_effect(
        node_types::ENV_FOLLOWER,
        &[("attack_ms", 5.0), ("release_ms", 40.0)],
    )?;
    assert_eq!(proc.compiled().state_layout().env_followers, 1);

    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let mut ends = Vec::with_capacity(80);

    for b in 0..80 {
        input.clear();
        if b < 25 {
            let base = b * DEFAULT_BLOCK_SIZE;
            for i in 0..DEFAULT_BLOCK_SIZE {
                let s = 0.8 * (TAU * 1000.0 * ((base + i) as f32 / sr)).sin();
                input.left_mut()[i] = s;
                input.right_mut()[i] = s;
            }
        }
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        assert!(output.left().iter().all(|&x| x.is_finite() && x >= 0.0));
        ends.push(output.left()[DEFAULT_BLOCK_SIZE - 1]);
    }
    assert!(ends[24] > 0.45 && ends[24] > ends[1]);
    assert!(ends[79] < ends[24] * 0.2 && ends[45] < ends[30] && ends[65] < ends[45]);
    Ok(())
}

fn run_compressor_dc(
    params: &[(&str, f64)],
    in_l: f32,
    in_r: f32,
    blocks: usize,
) -> Result<(f32, f32, usize), BoxError> {
    let mut g = NodeGraph::new();
    g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    let mut comp = Node::new(nid("comp")?, node_types::DYNAMICS_COMPRESSOR);
    for &(k, v) in params {
        comp = comp.with_param(k, v);
    }
    g.add_node(comp)?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    g.connect(wire("in", "audio", "comp", "audio")?)?;
    g.connect(wire("comp", "out", "out", "audio")?)?;

    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let slots = proc.compiled().state_layout().compressors;
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(in_l);
    input.right_mut().fill(in_r);
    for b in 0..blocks {
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &EventBuffer::default(),
        )?;
    }
    Ok((
        output.left()[DEFAULT_BLOCK_SIZE - 1],
        output.right()[DEFAULT_BLOCK_SIZE - 1],
        slots,
    ))
}

#[test]
fn dynamics_compressor_threshold_ratio_knee_makeup_and_stereo_link() -> TestResult {
    let (sub_l, sub_r, slots) = run_compressor_dc(
        &[("threshold_db", -18.0), ("ratio", 4.0), ("knee_db", 0.0)],
        0.05,
        0.025,
        20,
    )?;
    assert_eq!(slots, 1);
    assert!((sub_l - 0.05).abs() < 1.0e-5 && (sub_r - 0.025).abs() < 1.0e-5);

    let (loud_l, loud_r, _) = run_compressor_dc(
        &[
            ("threshold_db", -20.0),
            ("ratio", 4.0),
            ("attack_ms", 1.0),
            ("knee_db", 0.0),
            ("makeup_db", 0.0),
        ],
        0.8,
        0.2,
        40,
    )?;
    let expected_gr = (20.0 * 0.8_f64.log10() + 20.0) * 0.75;
    let expected_l = (0.8 * 10.0_f64.powf(-expected_gr / 20.0)) as f32;
    assert!((loud_l - expected_l).abs() < 0.005);
    assert!((loud_l / loud_r - 4.0).abs() < 1.0e-4);

    let at_thresh = 10.0_f32.powf(-18.0 / 20.0);
    let (hard_at, _, _) = run_compressor_dc(
        &[
            ("threshold_db", -18.0),
            ("ratio", 4.0),
            ("attack_ms", 1.0),
            ("knee_db", 0.0),
        ],
        at_thresh,
        at_thresh,
        40,
    )?;
    let (soft_at, _, _) = run_compressor_dc(
        &[
            ("threshold_db", -18.0),
            ("ratio", 4.0),
            ("attack_ms", 1.0),
            ("knee_db", 12.0),
        ],
        at_thresh,
        at_thresh,
        40,
    )?;
    assert!((hard_at - at_thresh).abs() < 1.0e-4 && soft_at < at_thresh * 0.9);

    let (made_up_l, _, _) = run_compressor_dc(
        &[
            ("threshold_db", -20.0),
            ("ratio", 4.0),
            ("attack_ms", 1.0),
            ("knee_db", 0.0),
            ("makeup_db", 12.0),
        ],
        0.8,
        0.2,
        40,
    )?;
    assert!((made_up_l / loud_l - 10.0_f32.powf(12.0 / 20.0)).abs() < 0.02);
    Ok(())
}

#[test]
fn stereo_width_mono_identity_wide_cse_and_nan_clamp() -> TestResult {
    let run_width = |width: f64| -> Result<(f32, f32), BoxError> {
        let mut g = NodeGraph::new();
        g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
        g.add_node(Node::new(nid("wv")?, node_types::VALUE_FLOAT).with_param("value", width))?;
        g.add_node(Node::new(nid("w")?, node_types::STEREO_WIDTH))?;
        g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
        for c in [
            wire("in", "audio", "w", "audio")?,
            wire("wv", "value", "w", "width")?,
            wire("w", "out", "out", "audio")?,
        ] {
            g.connect(c)?;
        }
        let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
        proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
        let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
        let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
        input.left_mut().fill(0.8);
        input.right_mut().fill(-0.2);
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, 0),
            input.as_slice(),
            output.as_slice_mut(),
            &EventBuffer::default(),
        )?;
        Ok((output.left()[0], output.right()[0]))
    };

    for (w, exp_l, exp_r) in [
        (0.0, 0.3, 0.3),
        (1.0, 0.8, -0.2),
        (2.0, 1.3, -0.7),
        (-5.0, 0.3, 0.3),
        (10.0, 1.3, -0.7),
    ] {
        let (l, r) = run_width(w)?;
        assert!((l - exp_l).abs() < 1.0e-6 && (r - exp_r).abs() < 1.0e-6);
    }

    // 验证纯无状态 StereoWidth 参与 CSE 合并。
    let mut cse_g = NodeGraph::new();
    cse_g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    cse_g.add_node(Node::new(nid("w1")?, node_types::STEREO_WIDTH).with_param("width", 1.5))?;
    cse_g.add_node(Node::new(nid("w2")?, node_types::STEREO_WIDTH).with_param("width", 1.5))?;
    cse_g.add_node(Node::new(nid("mix")?, node_types::STEREO_MIX))?;
    cse_g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    for c in [
        wire("in", "audio", "w1", "audio")?,
        wire("in", "audio", "w2", "audio")?,
        wire("w1", "out", "mix", "audio")?,
        wire("w2", "out", "mix", "audio")?,
        wire("mix", "out", "out", "audio")?,
    ] {
        cse_g.connect(c)?;
    }
    let ir = compile_graph_ir(
        &cse_g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    assert!(ir.stats().cse_eliminated >= 1);
    assert_eq!(
        ir.instructions
            .iter()
            .filter(|i| matches!(i.op, IrOp::StereoWidth { .. }))
            .count(),
        1
    );

    // 验证运行期注入 NaN 宽度参数安全钳制，零 panic。
    let groups = builtin_groups();
    let pad_g = group_by_id(&groups, PRESET_SYNTH_PAD)?;
    let mut pad = compile_group(&pad_g, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    pad.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mut events = EventBuffer::with_capacity(4, 4);
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(0.8),
    });
    if let Some(width_id) = pad.param_id("width") {
        events.push_param(ParamEvent::new(0, width_id, f64::NAN));
    }
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    pad.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE).as_slice(),
        output.as_slice_mut(),
        &events,
    )?;
    assert!(
        output
            .left()
            .iter()
            .zip(output.right())
            .all(|(l, r)| l.is_finite() && r.is_finite())
    );
    Ok(())
}
