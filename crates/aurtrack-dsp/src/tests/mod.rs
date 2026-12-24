mod edge_cases;
mod jit_abi;
mod m4_presets;
mod m4_primitives;
mod m9;
mod midi_and_drum_kit;
mod presets_extended;
mod sidechain;

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use aurtrack_core::{
    AssetId, BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, Frame, GroupId, MidiPitch, NodeId,
    ProcessContext, SampleRate, StereoBlock, Tempo, Velocity,
};
use aurtrack_graph::{
    PRESET_FX_DELAY, PRESET_FX_GAIN, PRESET_FX_LOWPASS, PRESET_PIANO_TRANSPARENT,
    PRESET_SAMPLER_BASIC, PRESET_SYNTH_BASIC, builtin_groups,
};

use crate::{
    CompileOptions, DEFAULT_POLYPHONY, DspError, SampleBank, SampleData, compile_group,
    compile_group_with_options,
};

pub(super) type BoxError = Box<dyn std::error::Error>;
pub(super) type TestResult = Result<(), BoxError>;

pub(super) fn group_by_id(
    groups: &BTreeMap<GroupId, aurtrack_graph::NodeGroup>,
    raw_id: &str,
) -> Result<aurtrack_graph::NodeGroup, BoxError> {
    let id = GroupId::new(raw_id)?;
    let Some(group) = groups.get(&id) else {
        panic!("内置预设库中缺少 {raw_id}");
    };
    Ok(group.clone())
}

pub(super) fn make_ctx(frames: usize, frame_pos: i64) -> ProcessContext {
    ProcessContext::new(
        SampleRate::DEFAULT,
        frames,
        Frame(frame_pos),
        Tempo::DEFAULT,
        true,
    )
}

pub(super) fn render_sine_rms(
    proc: &mut impl BlockProcessor,
    freq_hz: f32,
    blocks: usize,
) -> Result<(f32, f32), BoxError> {
    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::with_capacity(4, 4);

    let mut in_sq = 0.0_f64;
    let mut out_sq = 0.0_f64;
    let mut counted = 0usize;

    for block_idx in 0..blocks {
        let base = block_idx * DEFAULT_BLOCK_SIZE;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let t = (base + i) as f32 / sr;
            let sample = (TAU * freq_hz * t).sin();
            input.left_mut()[i] = sample;
            input.right_mut()[i] = sample;
        }
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, base as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;

        // 跳过前 10 个过渡块，仅统计稳态响应能量。
        if block_idx >= 10 {
            for i in 0..DEFAULT_BLOCK_SIZE {
                in_sq += f64::from(input.left()[i]).powi(2);
                out_sq += f64::from(output.left()[i]).powi(2);
                counted += 1;
            }
        }
    }
    let in_rms = (in_sq / counted as f64).sqrt() as f32;
    let out_rms = (out_sq / counted as f64).sqrt() as f32;
    Ok((in_rms, out_rms))
}

#[test]
fn preset_synth_basic_note_lifecycle_and_release() -> TestResult {
    let groups = builtin_groups();
    let synth_group = group_by_id(&groups, PRESET_SYNTH_BASIC)?;
    let mut proc = compile_group(&synth_group, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    assert!(proc.is_instrument());
    assert!(proc.param_id("cutoff").is_some());
    assert!(proc.param_id("release").is_some());
    assert_eq!(proc.active_voices(), 0);

    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 8);

    events.push_note(aurtrack_core::NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(0.85),
    });

    let mut max_peak_l = 0.0_f32;
    let mut max_peak_r = 0.0_f32;
    for block_idx in 0..40 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
        let (pl, pr) = output.peak();
        assert!(pl.is_finite() && pr.is_finite());
        max_peak_l = max_peak_l.max(pl);
        max_peak_r = max_peak_r.max(pr);
    }

    assert_eq!(proc.active_voices(), 1);
    assert!(max_peak_l > 0.05 && max_peak_r > 0.05);

    // 触发 NoteOff 后等待超过 0.25s 释音时间，确认包络归零且声部完全释放。
    events.push_note(aurtrack_core::NoteEvent::NoteOff {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
    });
    for block_idx in 40..360 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
    }

    assert_eq!(proc.active_voices(), 0);
    let (tail_l, tail_r) = output.peak();
    assert!(tail_l < 1.0e-6 && tail_r < 1.0e-6);
    Ok(())
}

#[test]
fn preset_piano_transparent_chord_release_and_licm_equivalence() -> TestResult {
    let groups = builtin_groups();
    let piano_group = group_by_id(&groups, PRESET_PIANO_TRANSPARENT)?;
    let bank = SampleBank::new();

    let mut opt = compile_group_with_options(
        &piano_group,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::optimized(),
    )?;
    let mut unopt = compile_group_with_options(
        &piano_group,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::unoptimized(),
    )?;
    opt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    unopt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    // 验证 LICM、常量折叠、标量提升与指令精简均真实生效。
    let stats = opt.compiled().stats();
    assert!(
        stats.licm_hoisted > 0,
        "期望 RepeatZone LICM 提升至少 1 条不变式"
    );
    assert!(stats.const_folded > 0, "期望常量折叠归约泛音阶数运算");
    assert!(
        stats.scalar_promoted > 0,
        "期望不变泛音频率计算被提升为标量速率"
    );
    assert!(opt.compiled().instruction_count() < unopt.compiled().instruction_count());

    let chord = [60_u8, 64, 67, 71];
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_opt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_unopt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 4);

    for (idx, &midi) in chord.iter().enumerate() {
        events.push_note(aurtrack_core::NoteEvent::NoteOn {
            sample_offset: 0,
            note_id: (idx + 1) as u32,
            pitch: MidiPitch::new(midi)?,
            velocity: Velocity::new(0.8),
        });
    }

    let mut max_peak = 0.0_f32;
    let mut max_diff = 0.0_f32;

    for block_idx in 0..480 {
        if block_idx == 60 {
            assert_eq!(opt.active_voices(), chord.len());
            assert_eq!(unopt.active_voices(), chord.len());
            for (idx, &midi) in chord.iter().enumerate() {
                events.push_note(aurtrack_core::NoteEvent::NoteOff {
                    sample_offset: 0,
                    note_id: (idx + 1) as u32,
                    pitch: MidiPitch::new(midi)?,
                });
            }
        }
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        opt.process(&ctx, input.as_slice(), out_opt.as_slice_mut(), &events)?;
        unopt.process(&ctx, input.as_slice(), out_unopt.as_slice_mut(), &events)?;
        events.clear();

        for i in 0..DEFAULT_BLOCK_SIZE {
            let dl = (out_opt.left()[i] - out_unopt.left()[i]).abs();
            let dr = (out_opt.right()[i] - out_unopt.right()[i]).abs();
            max_diff = max_diff.max(dl).max(dr);
            max_peak = max_peak.max(out_opt.left()[i].abs());
        }
    }

    assert!(max_peak > 0.05, "透明钢琴和弦应产生清晰音频信号");
    assert!(
        max_diff < 1.0e-4,
        "LICM + 常量折叠 + 标量提升优化结果与未优化结果偏差过大：{max_diff}"
    );
    assert_eq!(opt.active_voices(), 0);
    assert_eq!(unopt.active_voices(), 0);
    Ok(())
}

#[test]
fn preset_sampler_basic_pitch_playback_and_loop() -> TestResult {
    let groups = builtin_groups();
    let base_group = group_by_id(&groups, PRESET_SAMPLER_BASIC)?;

    // 未绑定采样资源时编译应明确返回中文错误。
    let err = compile_group(&base_group, &groups, &SampleBank::new(), 8);
    assert!(matches!(err, Err(DspError::UnboundSampleAsset { .. })));

    // 构造 1 秒 C4（261.625565 Hz）标准正弦立体声采样并显式绑定到 sampler 节点。
    let sr = SampleRate::DEFAULT;
    let root_hz = 261.625_58_f32;
    let frames = sr.as_u32() as usize;
    let wave: Vec<f32> = (0..frames)
        .map(|i| (TAU * root_hz * (i as f32 / sr.as_f32())).sin())
        .collect();
    let sample = SampleData::from_mono(sr, wave)?;

    let asset_id = AssetId::new("ast.test.sine_c4")?;
    let mut bank = SampleBank::new();
    bank.insert(asset_id.clone(), sample);

    let mut bound_group = base_group.clone();
    let sampler_id = NodeId::new("sampler")?;
    if let Some(node) = bound_group.graph.nodes.get_mut(&sampler_id) {
        node.asset_ref = Some(asset_id);
    }

    let mut proc = compile_group(&bound_group, &groups, &bank, 8)?;
    proc.prepare(sr, DEFAULT_BLOCK_SIZE)?;

    let count_crossings =
        |p: &mut crate::CompiledGroupProcessor, midi: u8| -> Result<usize, BoxError> {
            p.reset();
            let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
            let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
            let mut events = EventBuffer::with_capacity(4, 4);
            events.push_note(aurtrack_core::NoteEvent::NoteOn {
                sample_offset: 0,
                note_id: 1,
                pitch: MidiPitch::new(midi)?,
                velocity: Velocity::new(1.0),
            });
            let mut prev = 0.0_f32;
            let mut crossings = 0usize;
            for b in 0..80 {
                let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
                p.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
                events.clear();
                for &s in output.left() {
                    if prev <= 0.0 && s > 0.0 {
                        crossings += 1;
                    }
                    prev = s;
                }
            }
            Ok(crossings)
        };

    let base_crossings = count_crossings(&mut proc, 60)?;
    let octave_crossings = count_crossings(&mut proc, 72)?;
    let ratio = octave_crossings as f32 / base_crossings.max(1) as f32;
    assert!(
        (ratio - 2.0).abs() < 0.15,
        "高八度回放频率比应接近 2.0，实测 {ratio}（C4={base_crossings}, C5={octave_crossings}）"
    );

    // 验证短采样循环播放与默认采样回退绑定。
    let short_wave: Vec<f32> = (0..128).map(|i| (TAU * (i as f32 / 128.0)).sin()).collect();
    let loop_sample = SampleData::from_mono(sr, short_wave)?.with_loop(true);
    let mut default_bank = SampleBank::new();
    default_bank.set_default(loop_sample);

    let mut loop_proc = compile_group(&base_group, &groups, &default_bank, 4)?;
    loop_proc.prepare(sr, DEFAULT_BLOCK_SIZE)?;
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(4, 4);
    events.push_note(aurtrack_core::NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
        velocity: Velocity::new(1.0),
    });
    for b in 0..40 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
        loop_proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
    }
    let (loop_peak, _) = output.peak();
    assert!(
        loop_peak > 0.2,
        "循环采样超出原始长度后仍应持续输出有效信号"
    );
    Ok(())
}

#[test]
fn preset_fx_lowpass_attenuates_high_and_preserves_low() -> TestResult {
    let groups = builtin_groups();
    let lpf_group = group_by_id(&groups, PRESET_FX_LOWPASS)?;
    let mut proc = compile_group(&lpf_group, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    proc.set_initial_params([("cutoff", 600.0), ("q", 0.707)])?;

    let (low_in, low_out) = render_sine_rms(&mut proc, 100.0, 35)?;
    let low_ratio = low_out / low_in;
    assert!(
        low_ratio > 0.90,
        "100 Hz 低频应保留，实测通过率 {low_ratio}"
    );

    proc.reset();
    let (high_in, high_out) = render_sine_rms(&mut proc, 8000.0, 35)?;
    let high_ratio = high_out / high_in;
    assert!(
        high_ratio < 0.05,
        "8 kHz 高频应被显著衰减，实测通过率 {high_ratio}"
    );
    Ok(())
}

#[test]
fn preset_fx_delay_produces_sample_accurate_echo() -> TestResult {
    let groups = builtin_groups();
    let delay_group = group_by_id(&groups, PRESET_FX_DELAY)?;
    let mut proc = compile_group(&delay_group, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    // 10 ms @ 48 kHz = 480 帧。
    proc.set_initial_params([("time_ms", 10.0), ("feedback", 0.5), ("mix", 0.5)])?;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::with_capacity(4, 4);
    let mut left_trace = Vec::new();
    let mut right_trace = Vec::new();

    for block_idx in 0..20 {
        input.clear();
        if block_idx == 0 {
            input.left_mut()[0] = 1.0;
            input.right_mut()[0] = 0.5;
        }
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        left_trace.extend_from_slice(output.left());
        right_trace.extend_from_slice(output.right());
    }

    assert!((left_trace[0] - 0.5).abs() < 1.0e-5);
    assert!((right_trace[0] - 0.25).abs() < 1.0e-5);
    assert!(left_trace[200].abs() < 1.0e-6);
    assert!((left_trace[480] - 0.5).abs() < 1.0e-5);
    assert!((right_trace[480] - 0.25).abs() < 1.0e-5);
    assert!((left_trace[960] - 0.25).abs() < 1.0e-5);
    assert!((right_trace[960] - 0.125).abs() < 1.0e-5);
    Ok(())
}

#[test]
fn preset_fx_gain_exact_scaling() -> TestResult {
    let groups = builtin_groups();
    let gain_group = group_by_id(&groups, PRESET_FX_GAIN)?;
    let mut proc = compile_group(&gain_group, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    proc.set_initial_params([("gain", 0.25)])?;

    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    input.left_mut().fill(0.8);
    input.right_mut().fill(-0.4);

    let ctx = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    proc.process(
        &ctx,
        input.as_slice(),
        output.as_slice_mut(),
        &EventBuffer::default(),
    )?;

    for (&left, &right) in output.left().iter().zip(output.right()) {
        assert!((left - 0.2).abs() < 1.0e-6);
        assert!((right + 0.1).abs() < 1.0e-6);
    }
    Ok(())
}
