use std::collections::BTreeMap;

use aurtrack_core::{
    BlockProcessor, EventBuffer, GroupId, NodeId, ParamEvent, ParameterUnit, StereoBlock,
};
use aurtrack_dsp::{CompileOptions, IrOp, SampleBank, ValType, compile_graph_ir, compile_group_ir};
use aurtrack_dsp_jit::{JitError, compile_jit_backend};
use aurtrack_graph::{
    Connection, GroupSocket, Node, NodeGraph, NodeGroup, NodeGroupInterface, PRESET_FX_COMPRESSOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PortRef, SocketType, node_types as nt,
};

use super::{BoxError, compare_block, make_ctx, make_pair};

fn nid(id: &str) -> Result<NodeId, BoxError> {
    Ok(NodeId::new(id)?)
}

fn connect_all(g: &mut NodeGraph, edges: &[(&str, &str, &str, &str)]) -> Result<(), BoxError> {
    for &(fn_, fp, tn, tp) in edges {
        g.connect(Connection::new(
            PortRef::new(nid(fn_)?, fp),
            PortRef::new(nid(tn)?, tp),
        ))?;
    }
    Ok(())
}

fn build_width_param_group() -> Result<NodeGroup, BoxError> {
    let iface = NodeGroupInterface::new(
        vec![
            GroupSocket::new("audio", "输入", SocketType::AudioStereo),
            GroupSocket::new("width", "宽度", SocketType::Control).with_range(
                1.0,
                -10.0,
                10.0,
                ParameterUnit::Generic,
            ),
        ],
        vec![GroupSocket::new("audio", "输出", SocketType::AudioStereo)],
    );
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("in", nt::GROUP_INPUT),
        ("w", nt::STEREO_WIDTH),
        ("out", nt::GROUP_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    connect_all(
        &mut g,
        &[
            ("in", "audio", "w", "audio"),
            ("in", "width", "w", "width"),
            ("w", "out", "out", "audio"),
        ],
    )?;
    Ok(NodeGroup::new(
        GroupId::new("test.m4.width_param")?,
        "宽度参数测试组",
        false,
        iface,
        g,
    ))
}

/// 专项校验 `stereo.width` 在参数平滑与静止态遍历 `0.0/0.5/1.0/2.0/-5.0/9.0/NaN/±Inf` 的一致性，
/// 以及 `IrOp::Const(NaN/±Inf)` 注入 `StereoWidth` 与 `UnaryOp::Tanh` 时的按位一致与有限输出。
pub(crate) fn run_width_and_tanh_nan_parity() -> Result<f32, BoxError> {
    let group = build_width_param_group()?;
    let empty_groups = BTreeMap::new();
    let bank = SampleBank::new();
    let mut max_diff = 0.0_f32;
    let mut input = StereoBlock::with_capacity(64);
    for i in 0..64 {
        input.left_mut()[i] = 0.8 * ((i as f32) * 0.17).sin();
        input.right_mut()[i] = -0.3 * ((i as f32) * 0.29).cos();
    }
    let width_cases: &[(f64, f32)] = &[
        (0.0, 0.0),
        (0.5, 0.5),
        (1.0, 1.0),
        (2.0, 2.0),
        (-5.0, 0.0),
        (9.0, 2.0),
        (f64::NAN, 0.0),
        (f64::INFINITY, 0.0),
        (f64::NEG_INFINITY, 0.0),
    ];

    for options in [CompileOptions::optimized(), CompileOptions::unoptimized()] {
        let compiled = compile_group_ir(&group, &empty_groups, &bank, options)?;
        let width_pid = compiled.param_id("width").ok_or("缺少 width 参数")?;
        let (mut reference, mut candidate) = make_pair(compiled, 1)?;
        let mut ref_out = StereoBlock::with_capacity(64);
        let mut jit_out = StereoBlock::with_capacity(64);
        let mut events = EventBuffer::with_capacity(0, 4);
        let mut frame_pos = 0_usize;

        for &(target, expected_w) in width_cases {
            for step in 0..48_usize {
                events.clear();
                if step == 0 {
                    events.push_param(ParamEvent::new(0, width_pid, target));
                }
                let ctx = make_ctx(64, frame_pos);
                reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
                candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
                let mut peak = 0.0_f32;
                compare_block(
                    "width_param",
                    step,
                    64,
                    &ref_out,
                    &jit_out,
                    &mut max_diff,
                    &mut peak,
                );
                if step == 47 {
                    let (l, r) = (input.left()[10], input.right()[10]);
                    let mid = f32::midpoint(l, r);
                    let side = 0.5 * (l - r) * expected_w;
                    assert!((jit_out.left()[10] - (mid + side)).abs() < 1.0e-5);
                    assert!((jit_out.right()[10] - (mid - side)).abs() < 1.0e-5);
                }
                frame_pos += 64;
            }
        }
    }

    max_diff = max_diff.max(run_patched_nan_const_parity(&input)?);
    Ok(max_diff)
}

fn run_patched_nan_const_parity(input: &StereoBlock) -> Result<f32, BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("in", nt::AUDIO_INPUT),
        ("w", nt::STEREO_WIDTH),
        ("t", nt::MATH_TANH),
        ("ts", nt::STEREO_FROM_MONO),
        ("mix", nt::STEREO_MIX),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    g.add_node(Node::new(nid("sentinel")?, nt::VALUE_FLOAT).with_param("value", 1.2345))?;
    connect_all(
        &mut g,
        &[
            ("in", "audio", "w", "audio"),
            ("sentinel", "value", "w", "width"),
            ("sentinel", "value", "t", "x"),
            ("t", "out", "ts", "audio"),
            ("w", "out", "mix", "audio"),
            ("ts", "out", "mix", "audio"),
            ("mix", "out", "out", "audio"),
        ],
    )?;

    let base = compile_graph_ir(
        &g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::unoptimized(),
    )?;
    let mut max_diff = 0.0_f32;
    let mut ref_out = StereoBlock::with_capacity(64);
    let mut jit_out = StereoBlock::with_capacity(64);
    let events = EventBuffer::default();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0e30, -1.0e30] {
        let mut patched = base.clone();
        let mut patched_count = 0_usize;
        for instr in &mut patched.instructions {
            if let IrOp::Const(ref mut v) = instr.op
                && (*v - 1.2345).abs() < 1.0e-4
            {
                *v = bad;
                patched_count += 1;
            }
        }
        assert!(patched_count >= 1, "未找到待替换的哨兵常量指令");
        let (mut reference, mut candidate) = make_pair(patched, 1)?;
        let ctx = make_ctx(64, 0);
        reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
        candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
        let mut peak = 0.0_f32;
        compare_block(
            "nan_const_m4",
            0,
            64,
            &ref_out,
            &jit_out,
            &mut max_diff,
            &mut peak,
        );
    }
    Ok(max_diff)
}

/// 校验 M4 新增静态校验规则：`env_followers` / `compressors` 状态槽越界、非立体声
/// `StereoWidth` / `CompressorStereo` 操作数及结果类型均被拒绝为 `JitError::InvalidGraph`。
pub(crate) fn verify_m4_invalid_graphs(
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Result<(), BoxError> {
    verify_invalid_compressor_graph(groups)?;
    verify_invalid_sidechain_graph(groups)?;
    verify_invalid_env_and_width_graph()?;
    Ok(())
}

fn verify_invalid_sidechain_graph(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    let sc_id = GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?;
    let sc_group = groups.get(&sc_id).ok_or("内置预设缺少侧链压缩器")?;
    let sc_ir = compile_group_ir(
        sc_group,
        groups,
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;

    let mut bad_sc_res = sc_ir.clone();
    let mut mutated_res = false;
    for instr in &mut bad_sc_res.instructions {
        if matches!(instr.op, IrOp::SidechainInput) {
            instr.val_type = ValType::Scalar;
            mutated_res = true;
            break;
        }
    }
    assert!(mutated_res, "未找到 SidechainInput 指令");
    assert!(matches!(
        compile_jit_backend(&bad_sc_res),
        Err(JitError::InvalidGraph(_))
    ));

    let mut bad_sc_op = sc_ir;
    let mut mutated_op = false;
    for instr in &mut bad_sc_op.instructions {
        if let IrOp::CompressorStereo {
            ref mut sidechain,
            threshold_db,
            ..
        } = instr.op
        {
            *sidechain = Some(threshold_db);
            mutated_op = true;
            break;
        }
    }
    assert!(mutated_op, "未找到带侧链的 CompressorStereo 指令");
    assert!(matches!(
        compile_jit_backend(&bad_sc_op),
        Err(JitError::InvalidGraph(_))
    ));
    Ok(())
}

fn verify_invalid_compressor_graph(groups: &BTreeMap<GroupId, NodeGroup>) -> Result<(), BoxError> {
    let comp_id = GroupId::new(PRESET_FX_COMPRESSOR)?;
    let comp_group = groups.get(&comp_id).ok_or("内置预设缺少压缩器")?;
    let comp_ir = compile_group_ir(
        comp_group,
        groups,
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;

    let mut bad_slot = comp_ir.clone();
    bad_slot.state_layout.compressors = 0;
    assert!(matches!(
        compile_jit_backend(&bad_slot),
        Err(JitError::InvalidGraph(ref msg)) if msg.contains("CompressorStereo")
    ));

    let mut bad_op = comp_ir.clone();
    let mut mutated = false;
    for instr in &mut bad_op.instructions {
        if let IrOp::CompressorStereo {
            ref mut audio,
            threshold_db,
            ..
        } = instr.op
        {
            *audio = threshold_db;
            mutated = true;
            break;
        }
    }
    assert!(mutated, "未找到 CompressorStereo 指令");
    assert!(matches!(
        compile_jit_backend(&bad_op),
        Err(JitError::InvalidGraph(_))
    ));

    let mut bad_res = comp_ir;
    for instr in &mut bad_res.instructions {
        if matches!(instr.op, IrOp::CompressorStereo { .. }) {
            instr.val_type = ValType::Scalar;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_res),
        Err(JitError::InvalidGraph(_))
    ));
    Ok(())
}

fn verify_invalid_env_and_width_graph() -> Result<(), BoxError> {
    let mut g = NodeGraph::new();
    for (id, ty) in [
        ("in", nt::AUDIO_INPUT),
        ("split", nt::MONO_TO_STEREO_SPLIT),
        ("env", nt::ENV_FOLLOWER),
        ("w", nt::STEREO_WIDTH),
        ("out", nt::AUDIO_OUTPUT),
    ] {
        g.add_node(Node::new(nid(id)?, ty))?;
    }
    connect_all(
        &mut g,
        &[
            ("in", "audio", "split", "audio"),
            ("split", "left", "env", "audio"),
            ("in", "audio", "w", "audio"),
            ("env", "out", "w", "width"),
            ("w", "out", "out", "audio"),
        ],
    )?;
    let ir = compile_graph_ir(
        &g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;

    let mut bad_env_slot = ir.clone();
    bad_env_slot.state_layout.env_followers = 0;
    assert!(matches!(
        compile_jit_backend(&bad_env_slot),
        Err(JitError::InvalidGraph(ref msg)) if msg.contains("EnvFollower")
    ));

    let mut bad_width_op = ir.clone();
    let mut mutated_w = false;
    for instr in &mut bad_width_op.instructions {
        if let IrOp::StereoWidth {
            ref mut audio,
            width,
        } = instr.op
        {
            *audio = width;
            mutated_w = true;
            break;
        }
    }
    assert!(mutated_w, "未找到 StereoWidth 指令");
    assert!(matches!(
        compile_jit_backend(&bad_width_op),
        Err(JitError::InvalidGraph(_))
    ));

    let mut bad_width_res = ir;
    for instr in &mut bad_width_res.instructions {
        if matches!(instr.op, IrOp::StereoWidth { .. }) {
            instr.val_type = ValType::Scalar;
            break;
        }
    }
    assert!(matches!(
        compile_jit_backend(&bad_width_res),
        Err(JitError::InvalidGraph(_))
    ));
    Ok(())
}
