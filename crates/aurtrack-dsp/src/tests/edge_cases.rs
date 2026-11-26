use std::collections::BTreeMap;
use std::f32::consts::TAU;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, GroupId, MidiPitch, NodeId, NoteEvent,
    ParamEvent, SampleRate, StereoBlock, Velocity,
};
use aurtrack_graph::{
    Connection, Node, NodeGraph, PRESET_FX_GAIN, PRESET_FX_LOWPASS, PRESET_SYNTH_BASIC, PortRef,
    builtin_groups, node_types,
};

use super::{BoxError, TestResult, group_by_id, make_ctx};
use crate::{SampleBank, compile_graph, compile_group};

fn nid(id: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(id)?)
}

fn wire(
    from_node: &str,
    from_port: &str,
    to_node: &str,
    to_port: &str,
) -> Result<Connection, BoxError> {
    Ok(Connection::new(
        PortRef::new(nid(from_node)?, from_port),
        PortRef::new(nid(to_node)?, to_port),
    ))
}

#[test]
fn param_smoothing_prevents_step_click_and_converges() -> TestResult {
    let groups = builtin_groups();
    let gain_group = group_by_id(&groups, PRESET_FX_GAIN)?;
    let mut proc = compile_group(&gain_group, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    proc.set_initial_params([("gain", 1.0)])?;

    let Some(gain_id) = proc.param_id("gain") else {
        panic!("preset.fx.gain 应导出 gain 参数");
    };

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(1.0);
    input.right_mut().fill(1.0);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(4, 4);
    events.push_param(ParamEvent::new(16, gain_id, 0.0));

    let ctx0 = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    proc.process(&ctx0, input.as_slice(), output.as_slice_mut(), &events)?;

    // 偏移 16 之前保持 1.0，采样精确响应且之后无突跳咔嗒声。
    for &sample in &output.left()[..16] {
        assert!((sample - 1.0).abs() < 1.0e-6);
    }
    let mut max_step = 0.0_f32;
    for i in 1..DEFAULT_BLOCK_SIZE {
        max_step = max_step.max((output.left()[i] - output.left()[i - 1]).abs());
    }
    assert!(
        max_step < 0.02,
        "参数突变经一阶平滑后不应产生大阶跃咔嗒，实测最大逐帧跳变 {max_step}"
    );
    assert!(output.left()[DEFAULT_BLOCK_SIZE - 1] < 0.9);

    // 持续运行约 45 ms 后收敛至目标 0.0。
    events.clear();
    for b in 1..35 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
    }
    assert!(output.left()[DEFAULT_BLOCK_SIZE - 1] < 1.0e-3);
    Ok(())
}

#[test]
fn extreme_math_and_nan_inputs_never_panic() -> TestResult {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    graph.add_node(Node::new(nid("split")?, node_types::MONO_TO_STEREO_SPLIT))?;
    // 除零、负数开方、非法幂、反转 clamp(min=5 > max=1)、零宽 map_range、超大 exp。
    graph.add_node(Node::new(nid("div0")?, node_types::MATH_DIV).with_param("b", 0.0))?;
    graph.add_node(Node::new(nid("neg")?, node_types::VALUE_FLOAT).with_param("value", -9.0))?;
    graph.add_node(Node::new(nid("sqrt_neg")?, node_types::MATH_SQRT))?;
    graph.add_node(
        Node::new(nid("pow_bad")?, node_types::MATH_POW)
            .with_param("base", -2.0)
            .with_param("exponent", 0.5),
    )?;
    graph.add_node(
        Node::new(nid("clamp_rev")?, node_types::MATH_CLAMP)
            .with_param("min", 5.0)
            .with_param("max", 1.0),
    )?;
    graph.add_node(
        Node::new(nid("map_deg")?, node_types::MATH_MAP_RANGE)
            .with_param("from_min", 2.0)
            .with_param("from_max", 2.0)
            .with_param("to_min", 0.25)
            .with_param("to_max", 1.0),
    )?;
    graph.add_node(Node::new(nid("exp_hi")?, node_types::MATH_EXP).with_param("x", 1000.0))?;
    graph.add_node(Node::new(nid("sum1")?, node_types::MATH_ADD))?;
    graph.add_node(Node::new(nid("sum2")?, node_types::MATH_ADD))?;
    graph.add_node(Node::new(nid("sum3")?, node_types::MATH_ADD))?;
    graph.add_node(Node::new(nid("sum4")?, node_types::MATH_ADD))?;
    graph.add_node(Node::new(nid("hpf")?, node_types::FILTER_BIQUAD_HIGHPASS))?;
    graph.add_node(Node::new(nid("stereo")?, node_types::STEREO_FROM_MONO))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;

    for conn in [
        wire("in", "audio", "split", "audio")?,
        wire("split", "left", "div0", "a")?,
        wire("neg", "value", "sqrt_neg", "x")?,
        wire("split", "right", "clamp_rev", "value")?,
        wire("div0", "out", "sum1", "a")?,
        wire("sqrt_neg", "out", "sum1", "b")?,
        wire("pow_bad", "out", "sum2", "a")?,
        wire("clamp_rev", "out", "sum2", "b")?,
        wire("sum1", "out", "sum3", "a")?,
        wire("sum2", "out", "sum3", "b")?,
        wire("map_deg", "out", "sum4", "a")?,
        wire("sum3", "out", "sum4", "b")?,
        wire("sum4", "out", "hpf", "audio")?,
        wire("exp_hi", "out", "hpf", "cutoff")?,
        wire("hpf", "out", "stereo", "audio")?,
        wire("stereo", "out", "out", "audio")?,
    ] {
        graph.connect(conn)?;
    }

    let mut proc = compile_graph(&graph, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(f32::NAN);
    input.right_mut().fill(f32::INFINITY);
    input.left_mut()[5] = f32::NEG_INFINITY;
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);

    let ctx = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    proc.process(
        &ctx,
        input.as_slice(),
        output.as_slice_mut(),
        &EventBuffer::default(),
    )?;

    for (&left, &right) in output.left().iter().zip(output.right()) {
        assert!(left.is_finite());
        assert!(right.is_finite());
    }

    // 再验证向低通滤波注入 NaN / -Inf 参数事件同样零 panic 且输出有限。
    let groups = builtin_groups();
    let lpf_group = group_by_id(&groups, PRESET_FX_LOWPASS)?;
    let mut lpf = compile_group(&lpf_group, &groups, &SampleBank::new(), 1)?;
    lpf.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mut bad_events = EventBuffer::with_capacity(0, 4);
    if let Some(cutoff_id) = lpf.param_id("cutoff") {
        bad_events.push_param(ParamEvent::new(0, cutoff_id, f64::NAN));
    }
    if let Some(q_id) = lpf.param_id("q") {
        bad_events.push_param(ParamEvent::new(4, q_id, f64::NEG_INFINITY));
    }
    lpf.process(&ctx, input.as_slice(), output.as_slice_mut(), &bad_events)?;
    for (&left, &right) in output.left().iter().zip(output.right()) {
        assert!(left.is_finite());
        assert!(right.is_finite());
    }
    Ok(())
}

#[test]
fn voice_stealing_is_deterministic_and_smooth() -> TestResult {
    let groups = builtin_groups();
    let synth_group = group_by_id(&groups, PRESET_SYNTH_BASIC)?;
    let mut proc = compile_group(&synth_group, &groups, &SampleBank::new(), 2)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);

    // 占满 2 复音槽位。
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
        velocity: Velocity::new(0.8),
    });
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 2,
        pitch: MidiPitch::new(64)?,
        velocity: Velocity::new(0.8),
    });
    for b in 0..16 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
    }
    assert_eq!(proc.active_voices(), 2);

    // 释放音符 1 使其进入 Release，再触发音符 3 应优先抢占 Release 槽且保持平滑连续。
    events.push_note(NoteEvent::NoteOff {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
    });
    let ctx_rel = make_ctx(DEFAULT_BLOCK_SIZE, (16 * DEFAULT_BLOCK_SIZE) as i64);
    proc.process(&ctx_rel, input.as_slice(), output.as_slice_mut(), &events)?;
    let prev_last = output.left()[DEFAULT_BLOCK_SIZE - 1];
    events.clear();

    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 3,
        pitch: MidiPitch::new(67)?,
        velocity: Velocity::new(0.9),
    });
    let ctx_steal = make_ctx(DEFAULT_BLOCK_SIZE, (17 * DEFAULT_BLOCK_SIZE) as i64);
    proc.process(&ctx_steal, input.as_slice(), output.as_slice_mut(), &events)?;
    assert_eq!(proc.active_voices(), 2);

    let boundary_jump = (output.left()[0] - prev_last).abs();
    assert!(
        boundary_jump < 0.35,
        "抢占声部时 2 ms 短淡出应避免大幅跳变爆音，边界差={boundary_jump}"
    );
    Ok(())
}

#[test]
fn nested_node_group_inlining_and_bypass_work() -> TestResult {
    let groups = builtin_groups();
    let mut top = NodeGraph::new();
    top.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    top.add_node(
        Node::new(nid("gain_fx")?, node_types::NODE_GROUP)
            .with_group_ref(GroupId::new(PRESET_FX_GAIN)?)
            .with_param("gain", 0.5),
    )?;
    top.add_node(
        Node::new(nid("bypassed_lpf")?, node_types::NODE_GROUP)
            .with_group_ref(GroupId::new(PRESET_FX_LOWPASS)?)
            .with_param("cutoff", 200.0)
            .with_bypassed(true),
    )?;
    top.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    top.connect(wire("in", "audio", "gain_fx", "audio")?)?;
    top.connect(wire("gain_fx", "audio", "bypassed_lpf", "audio")?)?;
    top.connect(wire("bypassed_lpf", "audio", "out", "audio")?)?;

    let mut proc = compile_graph(&top, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    for i in 0..DEFAULT_BLOCK_SIZE {
        let s = (TAU * 6000.0 * (i as f32 / sr)).sin();
        input.left_mut()[i] = s;
        input.right_mut()[i] = -s;
    }

    let ctx = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    proc.process(
        &ctx,
        input.as_slice(),
        output.as_slice_mut(),
        &EventBuffer::default(),
    )?;

    for i in 0..DEFAULT_BLOCK_SIZE {
        assert!((output.left()[i] - input.left()[i] * 0.5).abs() < 1.0e-5);
        assert!((output.right()[i] - input.right()[i] * 0.5).abs() < 1.0e-5);
    }
    Ok(())
}

#[test]
fn deterministic_noise_select_and_highpass_primitives() -> TestResult {
    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(nid("seed")?, node_types::VALUE_INT).with_param("value", 42.0))?;
    graph.add_node(Node::new(nid("noise")?, node_types::OSC_NOISE))?;
    graph.add_node(
        Node::new(nid("hpf")?, node_types::FILTER_BIQUAD_HIGHPASS).with_param("cutoff", 1000.0),
    )?;
    graph.add_node(
        Node::new(nid("sel")?, node_types::MATH_SELECT)
            .with_param("condition", 1.0)
            .with_param("when_false", 0.0),
    )?;
    graph.add_node(Node::new(nid("stereo")?, node_types::STEREO_FROM_MONO))?;
    graph.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;

    for conn in [
        wire("seed", "value", "noise", "seed")?,
        wire("noise", "out", "hpf", "audio")?,
        wire("hpf", "out", "sel", "when_true")?,
        wire("sel", "out", "stereo", "audio")?,
        wire("stereo", "out", "out", "audio")?,
    ] {
        graph.connect(conn)?;
    }

    let mut proc = compile_graph(&graph, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut first = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut second = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let ctx = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    let empty_events = EventBuffer::default();

    proc.process(&ctx, input.as_slice(), first.as_slice_mut(), &empty_events)?;
    proc.reset();
    proc.process(&ctx, input.as_slice(), second.as_slice_mut(), &empty_events)?;

    let (peak, _) = first.peak();
    assert!(peak > 0.05 && peak <= 2.0);
    for (&lhs, &rhs) in first.left().iter().zip(second.left()) {
        assert!((lhs - rhs).abs() < 1.0e-7);
    }
    Ok(())
}
