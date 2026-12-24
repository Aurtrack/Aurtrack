use std::collections::BTreeMap;
use std::f32::consts::TAU;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NodeId, NoteEvent, SampleRate,
    StereoBlock, Velocity,
};
use aurtrack_graph::{
    Connection, Node, NodeGraph, PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER,
    PRESET_FX_PHASER, PRESET_SYNTH_PLUCK, PortRef, builtin_groups, node_types,
};

use super::{BoxError, TestResult, group_by_id, make_ctx, render_sine_rms};
use crate::{
    CompileOptions, CompiledGroupProcessor, DEFAULT_POLYPHONY, SampleBank, compile_graph,
    compile_group, compile_group_with_options,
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

fn build_stereo_primitive_fx(
    node_type: &str,
    params: &[(&str, f64)],
    with_sidechain: bool,
) -> Result<CompiledGroupProcessor, BoxError> {
    let mut g = NodeGraph::new();
    g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    let mut fx = Node::new(nid("fx")?, node_type);
    for &(k, v) in params {
        fx = fx.with_param(k, v);
    }
    g.add_node(fx)?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    g.connect(wire("in", "audio", "fx", "audio")?)?;
    g.connect(wire("fx", "out", "out", "audio")?)?;
    if with_sidechain {
        g.add_node(Node::new(nid("sc")?, node_types::IO_SIDECHAIN_IN))?;
        g.connect(wire("sc", "out", "fx", "sidechain")?)?;
    }
    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    Ok(proc)
}

#[test]
fn filter_biquad_allpass_preserves_unity_gain_and_shifts_phase() -> TestResult {
    let mut g = NodeGraph::new();
    g.add_node(Node::new(nid("in")?, node_types::AUDIO_INPUT))?;
    g.add_node(Node::new(nid("split")?, node_types::MONO_TO_STEREO_SPLIT))?;
    g.add_node(
        Node::new(nid("ap")?, node_types::FILTER_BIQUAD_ALLPASS)
            .with_param("cutoff", 1000.0)
            .with_param("q", 0.707),
    )?;
    g.add_node(Node::new(nid("st")?, node_types::STEREO_FROM_MONO))?;
    g.add_node(Node::new(nid("out")?, node_types::AUDIO_OUTPUT))?;
    for c in [
        wire("in", "audio", "split", "audio")?,
        wire("split", "left", "ap", "audio")?,
        wire("ap", "out", "st", "audio")?,
        wire("st", "out", "out", "audio")?,
    ] {
        g.connect(c)?;
    }

    let mut proc = compile_graph(&g, &BTreeMap::new(), &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    // 任意频率均保持单位幅频响应（|H| == 1）。
    for freq in [200.0_f32, 1000.0, 5000.0] {
        proc.reset();
        let (in_rms, out_rms) = render_sine_rms(&mut proc, freq, 40)?;
        assert!(
            (out_rms / in_rms - 1.0).abs() < 1.0e-2,
            "全通滤波器在 {freq} Hz 处幅频响应应为 1.0，实测 {}",
            out_rms / in_rms
        );
    }

    // 在中心频率 1000 Hz 处产生 180 度相移：稳态下 `out + in` 几乎完全抵消。
    proc.reset();
    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let (mut sum_sq, mut diff_sq) = (0.0_f64, 0.0_f64);
    for b in 0..40_usize {
        let base = b * DEFAULT_BLOCK_SIZE;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let s = (TAU * 1000.0 * ((base + i) as f32 / sr)).sin();
            input.left_mut()[i] = s;
            input.right_mut()[i] = s;
        }
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, base as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        if b >= 20 {
            for i in 0..DEFAULT_BLOCK_SIZE {
                let x = f64::from(input.left()[i]);
                let y = f64::from(output.left()[i]);
                sum_sq += (x + y).powi(2);
                diff_sq += (x - y).powi(2);
            }
        }
    }
    let cancel_ratio = (sum_sq / diff_sq.max(1.0e-12)).sqrt();
    assert!(
        cancel_ratio < 0.03,
        "全通滤波器在 cutoff=1000 Hz 应产生约 180° 相移，实测抵消比 {cancel_ratio}"
    );
    Ok(())
}

#[test]
fn dynamics_limiter_enforces_ceiling_under_heavy_drive() -> TestResult {
    let ceiling_db = -1.0_f64;
    let ceiling_lin = 10.0_f32.powf(ceiling_db as f32 / 20.0);
    let mut proc = build_stereo_primitive_fx(
        node_types::DYNAMICS_LIMITER,
        &[
            ("drive_db", 18.0),
            ("ceiling_db", ceiling_db),
            ("release_ms", 80.0),
        ],
        false,
    )?;
    assert_eq!(proc.compiled().state_layout().limiters, 1);

    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    let mut peak = 0.0_f32;
    for b in 0..40_usize {
        let base = b * DEFAULT_BLOCK_SIZE;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let t = (base + i) as f32 / sr;
            input.left_mut()[i] = 0.9 * (TAU * 440.0 * t).sin();
            input.right_mut()[i] = 0.3 * (TAU * 440.0 * t).sin();
        }
        proc.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, base as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let (l, r) = (output.left()[i], output.right()[i]);
            assert!(l.is_finite() && r.is_finite());
            assert!(
                l.abs() <= ceiling_lin + 1.0e-6 && r.abs() <= ceiling_lin + 1.0e-6,
                "限制器输出超出上限 {ceiling_lin}：({l}, {r})"
            );
            peak = peak.max(l.abs()).max(r.abs());
        }
    }
    assert!(
        peak > ceiling_lin * 0.95,
        "重驱动限制器输出峰值过低：{peak}"
    );
    Ok(())
}

#[test]
fn dynamics_gate_attenuates_quiet_opens_loud_and_tracks_sidechain() -> TestResult {
    // 1. 自检测模式（未连接 sidechain）：静音低于阈值衰减至 range_db，大信号开启。
    let mut self_gate = build_stereo_primitive_fx(
        node_types::DYNAMICS_GATE,
        &[
            ("threshold_db", -40.0),
            ("ratio", 10.0),
            ("attack_ms", 1.0),
            ("hold_ms", 20.0),
            ("release_ms", 60.0),
            ("range_db", -60.0),
        ],
        false,
    )?;
    assert_eq!(self_gate.compiled().state_layout().gates, 1);

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::default();
    input.left_mut().fill(0.001);
    input.right_mut().fill(0.001);
    for b in 0..20_usize {
        self_gate.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
    }
    let quiet_gain = output.left()[DEFAULT_BLOCK_SIZE - 1] / 0.001;
    assert!(
        (quiet_gain - 0.001).abs() < 5.0e-4,
        "低于阈值时应衰减至 range_db(-60 dB=0.001)，实测增益 {quiet_gain}"
    );

    input.left_mut().fill(0.5);
    input.right_mut().fill(-0.5);
    for b in 20..40_usize {
        self_gate.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &events,
        )?;
    }
    let open_gain = output.left()[DEFAULT_BLOCK_SIZE - 1] / 0.5;
    assert!(open_gain > 0.98, "高于阈值时噪声门应完全开启：{open_gain}");

    // 2. 外部侧链键控模式：静音侧链抑制主信号，脉冲侧链打开主信号。
    let mut sc_gate = build_stereo_primitive_fx(
        node_types::DYNAMICS_GATE,
        &[
            ("threshold_db", -30.0),
            ("ratio", 12.0),
            ("attack_ms", 1.0),
            ("hold_ms", 10.0),
            ("release_ms", 40.0),
            ("range_db", -60.0),
        ],
        true,
    )?;
    let silent_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut pulse_sc = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    pulse_sc.left_mut().fill(0.8);
    pulse_sc.right_mut().fill(0.8);

    for b in 0..15_usize {
        sc_gate.process_with_sidechain(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            Some(silent_sc.as_slice()),
            output.as_slice_mut(),
            &events,
        )?;
    }
    let closed_sc_gain = output.left()[DEFAULT_BLOCK_SIZE - 1] / 0.5;
    assert!(
        closed_sc_gain < 0.005,
        "静音外部侧链下噪声门应保持关闭：{closed_sc_gain}"
    );

    for b in 15..35_usize {
        sc_gate.process_with_sidechain(
            &make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64),
            input.as_slice(),
            Some(pulse_sc.as_slice()),
            output.as_slice_mut(),
            &events,
        )?;
    }
    let opened_sc_gain = output.left()[DEFAULT_BLOCK_SIZE - 1] / 0.5;
    assert!(
        opened_sc_gain > 0.98,
        "强外部侧链脉冲应打开噪声门：{opened_sc_gain}"
    );
    Ok(())
}

#[test]
fn dynamics_bitcrush_quantizes_downsamples_and_passes_dry_at_zero_mix() -> TestResult {
    let mut dry_proc = build_stereo_primitive_fx(
        node_types::DYNAMICS_BITCRUSH,
        &[("bits", 2.0), ("downsample", 16.0), ("mix", 0.0)],
        false,
    )?;
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    for i in 0..DEFAULT_BLOCK_SIZE {
        let v = (i as f32 / DEFAULT_BLOCK_SIZE as f32) * 1.6 - 0.8;
        input.left_mut()[i] = v;
        input.right_mut()[i] = -v * 0.5;
    }
    dry_proc.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        input.as_slice(),
        output.as_slice_mut(),
        &EventBuffer::default(),
    )?;
    for i in 0..DEFAULT_BLOCK_SIZE {
        assert!((output.left()[i] - input.left()[i]).abs() < 1.0e-6);
        assert!((output.right()[i] - input.right()[i]).abs() < 1.0e-6);
    }

    // bits=3 -> levels = 2^(3-1) = 4 (步长 0.25)，downsample=8 -> 每 8 帧采样保持一致。
    let mut crush = build_stereo_primitive_fx(
        node_types::DYNAMICS_BITCRUSH,
        &[("bits", 3.0), ("downsample", 8.0), ("mix", 1.0)],
        false,
    )?;
    assert_eq!(crush.compiled().state_layout().bitcrushers, 1);
    crush.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        input.as_slice(),
        output.as_slice_mut(),
        &EventBuffer::default(),
    )?;
    for chunk in output.left().as_chunks::<8>().0 {
        let held = chunk[0];
        assert!(
            (held * 4.0 - (held * 4.0).round()).abs() < 1.0e-6,
            "3-bit 量化值应为 0.25 整数倍，实测 {held}"
        );
        for &s in chunk {
            assert_eq!(s.to_bits(), held.to_bits(), "8 倍降采样段内样本应保持一致");
        }
    }
    Ok(())
}

#[test]
fn m9_effect_presets_compile_and_render_finite_stereo_audio() -> TestResult {
    let groups = builtin_groups();
    let bank = SampleBank::new();

    // 1. preset.fx.limiter
    let lim_g = group_by_id(&groups, PRESET_FX_LIMITER)?;
    let mut lim = compile_group(&lim_g, &groups, &bank, 1)?;
    lim.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    lim.set_initial_params([("drive_db", 18.0), ("ceiling_db", -2.0)])?;
    let (_, lim_rms) = render_sine_rms(&mut lim, 440.0, 30)?;
    assert!(lim_rms.is_finite() && lim_rms > 0.2 && lim_rms <= 0.85);

    // 2. preset.fx.gate（含外部侧链入口声明，None 回退自检测，Some(pulse) 响应侧链）
    let gate_g = group_by_id(&groups, PRESET_FX_GATE)?;
    let mut gate = compile_group(&gate_g, &groups, &bank, 1)?;
    gate.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    assert!(gate.has_sidechain_input());
    let (_, gate_rms) = render_sine_rms(&mut gate, 440.0, 30)?;
    assert!(gate_rms.is_finite() && gate_rms > 0.5);

    // 3. preset.fx.phaser（4 级双声道全通 + 反相 LFO -> 立体声左右差异显著）
    let phaser_g = group_by_id(&groups, PRESET_FX_PHASER)?;
    let mut phaser = compile_group(&phaser_g, &groups, &bank, 1)?;
    phaser.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    assert_eq!(phaser.compiled().state_layout().biquads, 8);
    assert_eq!(phaser.compiled().state_layout().osc_tones, 2);
    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let (mut max_lr_diff, mut peak) = (0.0_f32, 0.0_f32);
    for b in 0..80_usize {
        let base = b * DEFAULT_BLOCK_SIZE;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let s = 0.6 * (TAU * 900.0 * ((base + i) as f32 / sr)).sin();
            input.left_mut()[i] = s;
            input.right_mut()[i] = s;
        }
        phaser.process(
            &make_ctx(DEFAULT_BLOCK_SIZE, base as i64),
            input.as_slice(),
            output.as_slice_mut(),
            &EventBuffer::default(),
        )?;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let (l, r) = (output.left()[i], output.right()[i]);
            assert!(l.is_finite() && r.is_finite());
            peak = peak.max(l.abs()).max(r.abs());
            max_lr_diff = max_lr_diff.max((l - r).abs());
        }
    }
    assert!(peak > 0.2 && max_lr_diff > 0.05);

    // 4. preset.fx.bitcrusher（降低 tone 低通明显衰减破碎高频）
    let bc_g = group_by_id(&groups, PRESET_FX_BITCRUSHER)?;
    let mut bc = compile_group(&bc_g, &groups, &bank, 1)?;
    bc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    bc.set_initial_params([("bits", 4.0), ("downsample", 8.0), ("tone", 18_000.0)])?;
    let (_, bright) = render_sine_rms(&mut bc, 3500.0, 30)?;
    bc.reset();
    bc.set_initial_params([("bits", 4.0), ("downsample", 8.0), ("tone", 800.0)])?;
    let (_, dark) = render_sine_rms(&mut bc, 3500.0, 30)?;
    assert!(bright.is_finite() && bright > 0.2 && dark < bright * 0.45);
    Ok(())
}

#[test]
fn m9_pluck_preset_renders_full_midi_range_and_reclaims_voices() -> TestResult {
    let groups = builtin_groups();
    let pluck_g = group_by_id(&groups, PRESET_SYNTH_PLUCK)?;
    let bank = SampleBank::new();

    let mut opt = compile_group_with_options(
        &pluck_g,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::optimized(),
    )?;
    let mut unopt = compile_group_with_options(
        &pluck_g,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::unoptimized(),
    )?;
    assert!(opt.is_instrument());
    assert_eq!(opt.compiled().state_layout().osc_tones, 5);
    assert_eq!(opt.compiled().state_layout().osc_noises, 1);
    assert!(opt.compiled().stats().licm_hoisted > 0);

    opt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    unopt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_opt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_unopt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);

    // 验证全音域（MIDI 21 A0、60 C4、108 C8）均可正常发声、优化等价并彻底回收声部。
    for (idx, midi) in [21_u8, 60, 108].into_iter().enumerate() {
        opt.reset();
        unopt.reset();
        events.clear();
        events.push_note(NoteEvent::NoteOn {
            sample_offset: 0,
            note_id: (idx + 1) as u32,
            pitch: MidiPitch::new(midi)?,
            velocity: Velocity::new(0.85),
        });
        let (mut peak, mut max_diff) = (0.0_f32, 0.0_f32);
        for b in 0..45_usize {
            let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
            opt.process(&ctx, input.as_slice(), out_opt.as_slice_mut(), &events)?;
            unopt.process(&ctx, input.as_slice(), out_unopt.as_slice_mut(), &events)?;
            events.clear();
            for i in 0..DEFAULT_BLOCK_SIZE {
                let (l, r) = (out_opt.left()[i], out_opt.right()[i]);
                assert!(l.is_finite() && r.is_finite());
                peak = peak.max(l.abs()).max(r.abs());
                max_diff = max_diff
                    .max((l - out_unopt.left()[i]).abs())
                    .max((r - out_unopt.right()[i]).abs());
            }
        }
        assert!(peak > 0.05, "MIDI {midi} 拨弦合成器输出峰值过低：{peak}");
        assert!(
            max_diff < 1.0e-4,
            "MIDI {midi} 优化前后偏差过大：{max_diff}"
        );

        events.push_note(NoteEvent::NoteOff {
            sample_offset: 0,
            note_id: (idx + 1) as u32,
            pitch: MidiPitch::new(midi)?,
        });
        for b in 45..320_usize {
            let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
            opt.process(&ctx, input.as_slice(), out_opt.as_slice_mut(), &events)?;
            events.clear();
        }
        assert_eq!(opt.active_voices(), 0, "MIDI {midi} 释音后声部应彻底回收");
    }
    Ok(())
}
