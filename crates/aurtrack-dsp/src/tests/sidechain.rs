use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::sync::Arc;

use aurtrack_core::{
    BlockProcessor, CoreError, DEFAULT_BLOCK_SIZE, EventBuffer, NodeId, SampleRate, StereoBlock,
};
use aurtrack_graph::{
    Connection, Node, NodeGraph, PRESET_FX_COMPRESSOR, PRESET_FX_SIDECHAIN_COMPRESSOR, PortRef,
    builtin_groups, node_types,
};

use super::{BoxError, TestResult, group_by_id, make_ctx};
use crate::jit_abi::{JitCallFrame, JitEvalHost, jit_eval_instr};
use crate::{
    CompileOptions, IrOp, SampleBank, SubblockBackend, compile_graph_ir, compile_group,
    compile_group_with_options,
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

#[derive(Debug)]
struct SidechainTrampoline(u32);

impl SubblockBackend for SidechainTrampoline {
    fn evaluate(&self, frame: &mut JitCallFrame, host: &mut JitEvalHost<'_>) {
        if frame.has_sidechain_in != 0 {
            assert!(!frame.sidechain_in_left.is_null());
            assert!(!frame.sidechain_in_right.is_null());
        } else {
            assert!(frame.sidechain_in_left.is_null());
            assert!(frame.sidechain_in_right.is_null());
        }
        for idx in 0..self.0 {
            jit_eval_instr(frame, host, idx);
        }
    }
}

fn fill_pad_sine(block: &mut StereoBlock, base_frame: usize, amp: f32) {
    let sr = SampleRate::DEFAULT.as_f32();
    for i in 0..block.frames() {
        let t = (base_frame + i) as f32 / sr;
        block.left_mut()[i] = (TAU * 220.0 * t).sin() * amp;
        block.right_mut()[i] = (TAU * 330.0 * t).cos() * amp;
    }
}

fn block_rms(block: &StereoBlock) -> f32 {
    let frames = block.frames();
    let mut sum = 0.0_f64;
    for i in 0..frames {
        let l = f64::from(block.left()[i]);
        let r = f64::from(block.right()[i]);
        sum += f64::midpoint(l * l, r * r);
    }
    (sum / frames as f64).sqrt() as f32
}

fn assert_passthrough_with_sidechain(
    proc: &mut impl BlockProcessor,
    tramp: &mut impl BlockProcessor,
    sc_block: Option<&StereoBlock>,
    start_block: usize,
    blocks: usize,
    label: &str,
) -> TestResult {
    let pad_amp = 10.0_f32.powf(-6.0 / 20.0);
    let mut pad = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_tramp = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let mut max_err = 0.0_f32;
    let sc_slice = sc_block.map(StereoBlock::as_slice);

    for b in start_block..(start_block + blocks) {
        let base = b * DEFAULT_BLOCK_SIZE;
        fill_pad_sine(&mut pad, base, pad_amp);
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, base as i64);
        proc.process_with_sidechain(&ctx, pad.as_slice(), sc_slice, out.as_slice_mut(), &events)?;
        tramp.process_with_sidechain(
            &ctx,
            pad.as_slice(),
            sc_slice,
            out_tramp.as_slice_mut(),
            &events,
        )?;
        for i in 0..DEFAULT_BLOCK_SIZE {
            max_err = max_err
                .max((out.left()[i] - pad.left()[i]).abs())
                .max((out.right()[i] - pad.right()[i]).abs());
            assert_eq!(out.left()[i].to_bits(), out_tramp.left()[i].to_bits());
            assert_eq!(out.right()[i].to_bits(), out_tramp.right()[i].to_bits());
        }
    }
    assert!(
        max_err < 1.0e-5,
        "{label} 应干净直通，实测最大误差 {max_err}"
    );
    Ok(())
}

#[test]
fn compressor_without_sidechain_is_bit_exact_and_ignores_external_sidechain() -> TestResult {
    let groups = builtin_groups();
    let comp_g = group_by_id(&groups, PRESET_FX_COMPRESSOR)?;
    let bank = SampleBank::new();

    let mut proc_plain = compile_group(&comp_g, &groups, &bank, 1)?;
    let mut proc_sc = compile_group(&comp_g, &groups, &bank, 1)?;
    assert!(!proc_plain.has_sidechain_input());
    assert!(!proc_plain.compiled().has_sidechain_input());
    proc_plain.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    proc_sc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut loud_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    loud_sc.left_mut().fill(1.0);
    loud_sc.right_mut().fill(-1.0);
    let mut out_plain = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();

    for b in 0..32_usize {
        let base = b * DEFAULT_BLOCK_SIZE;
        fill_pad_sine(&mut input, base, 0.5);
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, base as i64);
        proc_plain.process(&ctx, input.as_slice(), out_plain.as_slice_mut(), &events)?;
        proc_sc.process_with_sidechain(
            &ctx,
            input.as_slice(),
            Some(loud_sc.as_slice()),
            out_sc.as_slice_mut(),
            &events,
        )?;
        for i in 0..DEFAULT_BLOCK_SIZE {
            assert_eq!(out_plain.left()[i].to_bits(), out_sc.left()[i].to_bits());
            assert_eq!(out_plain.right()[i].to_bits(), out_sc.right()[i].to_bits());
        }
    }
    Ok(())
}

#[test]
fn preset_sidechain_compressor_ducks_pad_only_with_loud_sidechain_pulse() -> TestResult {
    let groups = builtin_groups();
    let sc_g = group_by_id(&groups, PRESET_FX_SIDECHAIN_COMPRESSOR)?;
    let bank = SampleBank::new();

    let mut proc = compile_group(&sc_g, &groups, &bank, 1)?;
    let mut unopt =
        compile_group_with_options(&sc_g, &groups, &bank, 1, CompileOptions::unoptimized())?;
    let tramp_proc = compile_group(&sc_g, &groups, &bank, 1)?;
    let tramp_backend = Arc::new(SidechainTrampoline(
        tramp_proc.compiled().instruction_count() as u32,
    ));
    let mut tramp = tramp_proc.with_backend(Some(tramp_backend));

    assert!(proc.has_sidechain_input());
    assert!(proc.compiled().has_sidechain_input());
    assert!(!proc.is_instrument());
    assert_eq!(proc.compiled().state_layout().compressors, 1);

    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    unopt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    tramp.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    // 1. sidechain = None 与 Some(silent) 时：-6 dBFS Pad 应精确直通，零闪避衰减。
    let silent_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    assert_passthrough_with_sidechain(&mut proc, &mut tramp, None, 0, 20, "无侧链")?;
    assert_passthrough_with_sidechain(&mut proc, &mut tramp, Some(&silent_sc), 20, 20, "静音侧链")?;

    // 2. sidechain = Some(0 dBFS pulse)：Pad 应被压低 > 6 dB，并与未优化/跳板后端按位一致。
    proc.reset();
    unopt.reset();
    tramp.reset();
    let pad_amp = 10.0_f32.powf(-6.0 / 20.0);
    let mut pad = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut pulse_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    pulse_sc.left_mut().fill(1.0);
    pulse_sc.right_mut().fill(1.0);
    let mut out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_unopt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_tramp = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let (mut dry_rms, mut ducked_rms) = (0.0_f32, 0.0_f32);

    for b in 0..30_usize {
        let base = b * DEFAULT_BLOCK_SIZE;
        fill_pad_sine(&mut pad, base, pad_amp);
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, base as i64);
        let sc = Some(pulse_sc.as_slice());
        proc.process_with_sidechain(&ctx, pad.as_slice(), sc, out.as_slice_mut(), &events)?;
        unopt.process_with_sidechain(
            &ctx,
            pad.as_slice(),
            sc,
            out_unopt.as_slice_mut(),
            &events,
        )?;
        tramp.process_with_sidechain(
            &ctx,
            pad.as_slice(),
            sc,
            out_tramp.as_slice_mut(),
            &events,
        )?;
        for i in 0..DEFAULT_BLOCK_SIZE {
            assert_eq!(out.left()[i].to_bits(), out_tramp.left()[i].to_bits());
            assert_eq!(out.right()[i].to_bits(), out_tramp.right()[i].to_bits());
            assert!((out.left()[i] - out_unopt.left()[i]).abs() < 1.0e-6);
            assert!((out.right()[i] - out_unopt.right()[i]).abs() < 1.0e-6);
        }
        if b == 29 {
            dry_rms = block_rms(&pad);
            ducked_rms = block_rms(&out);
        }
    }
    let duck_db = 20.0 * (dry_rms / ducked_rms.max(1.0e-9)).log10();
    assert!(
        duck_db > 6.0,
        "0 dBFS 侧链脉冲应将 -6 dBFS Pad 闪避 > 6 dB，实测 {duck_db:.2} dB"
    );

    // 3. 侧链切片长度不足时返回 BlockSizeExceeded。
    let short_sc = StereoBlock::with_capacity(16);
    let err = proc.process_with_sidechain(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        pad.as_slice(),
        Some(short_sc.as_slice()),
        out.as_slice_mut(),
        &events,
    );
    assert!(matches!(
        err,
        Err(CoreError::BlockSizeExceeded {
            actual: DEFAULT_BLOCK_SIZE,
            max: 16
        })
    ));
    Ok(())
}

#[test]
fn duplicate_sidechain_in_nodes_are_cse_merged() -> TestResult {
    let mut g = NodeGraph::new();
    g.add_node(Node::new(nid("sc1")?, node_types::IO_SIDECHAIN_IN))?;
    g.add_node(Node::new(nid("sc2")?, node_types::IO_SIDECHAIN_IN))?;
    g.add_node(Node::new(nid("mix")?, node_types::STEREO_MIX))?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    g.connect(wire("sc1", "out", "mix", "audio")?)?;
    g.connect(wire("sc2", "out", "mix", "audio")?)?;
    g.connect(wire("mix", "out", "out", "audio")?)?;

    let ir = compile_graph_ir(
        &g,
        &BTreeMap::new(),
        &SampleBank::new(),
        CompileOptions::optimized(),
    )?;
    assert!(ir.has_sidechain_input());
    assert!(!ir.uses_audio_input);
    assert!(ir.stats().cse_eliminated >= 1);
    assert_eq!(
        ir.instructions
            .iter()
            .filter(|i| matches!(i.op, IrOp::SidechainInput))
            .count(),
        1
    );
    Ok(())
}
