use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NoteEvent, ParamEvent, SampleRate,
    StereoBlock, Velocity,
};
use aurtrack_graph::{
    PRESET_DRUM_KICK, PRESET_FX_COMPRESSOR, PRESET_FX_EQ3, PRESET_FX_SATURATOR, PRESET_SYNTH_LEAD,
    PRESET_SYNTH_PAD, builtin_groups,
};

use super::{BoxError, TestResult, group_by_id, make_ctx, render_sine_rms};
use crate::{
    CompileOptions, DEFAULT_POLYPHONY, SampleBank, compile_group, compile_group_with_options,
};

#[test]
fn m4_builtin_effect_presets_compile_render_and_respond() -> TestResult {
    let groups = builtin_groups();
    let bank = SampleBank::new();

    // 1. preset.fx.eq3：默认 0 dB 直通，提升中段增益后响应明显放大。
    let eq3_g = group_by_id(&groups, PRESET_FX_EQ3)?;
    let mut eq3 = compile_group(&eq3_g, &groups, &bank, 1)?;
    eq3.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    assert_eq!(eq3.compiled().state_layout().biquads, 6);
    let (flat_in, flat_out) = render_sine_rms(&mut eq3, 1000.0, 35)?;
    assert!((flat_out / flat_in - 1.0).abs() < 0.02);
    eq3.reset();
    eq3.set_initial_params([("mid_gain_db", 12.0)])?;
    let (boost_in, boost_out) = render_sine_rms(&mut eq3, 1000.0, 35)?;
    assert!(boost_out / boost_in > 3.0);

    // 2. preset.fx.compressor：mix=1 压缩大信号，mix=0 精确直通干声。
    let comp_g = group_by_id(&groups, PRESET_FX_COMPRESSOR)?;
    let mut comp = compile_group(&comp_g, &groups, &bank, 1)?;
    comp.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    assert_eq!(comp.compiled().state_layout().compressors, 1);
    comp.set_initial_params([("threshold_db", -24.0), ("ratio", 8.0), ("mix", 1.0)])?;
    let (ci, co) = render_sine_rms(&mut comp, 440.0, 40)?;
    assert!(co.is_finite() && co > 0.02 && co < ci * 0.5);
    comp.reset();
    comp.set_initial_params([("mix", 0.0)])?;
    let (di, do_rms) = render_sine_rms(&mut comp, 440.0, 20)?;
    assert!((do_rms / di - 1.0).abs() < 1.0e-4);

    // 3. preset.fx.saturator：高驱动削波保持有限且音色低通衰减高频。
    let sat_g = group_by_id(&groups, PRESET_FX_SATURATOR)?;
    let mut sat = compile_group(&sat_g, &groups, &bank, 1)?;
    sat.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    sat.set_initial_params([("drive", 8.0), ("tone", 16_000.0), ("mix", 1.0)])?;
    let (_, bright_rms) = render_sine_rms(&mut sat, 4000.0, 35)?;
    sat.reset();
    sat.set_initial_params([("drive", 8.0), ("tone", 1000.0), ("mix", 1.0)])?;
    let (_, dark_rms) = render_sine_rms(&mut sat, 4000.0, 35)?;
    assert!(bright_rms.is_finite() && bright_rms > 0.2);
    assert!(dark_rms < bright_rms * 0.45);
    Ok(())
}

fn verify_instrument_preset(
    preset_id: &str,
    param_overrides: &[(&str, f64)],
    hold_blocks: usize,
    release_blocks: usize,
) -> Result<(f32, f32), BoxError> {
    let groups = builtin_groups();
    let group = group_by_id(&groups, preset_id)?;
    let bank = SampleBank::new();
    let mut opt = compile_group_with_options(
        &group,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::optimized(),
    )?;
    let mut unopt = compile_group_with_options(
        &group,
        &groups,
        &bank,
        DEFAULT_POLYPHONY,
        CompileOptions::unoptimized(),
    )?;
    opt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    unopt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    opt.set_initial_params(param_overrides.iter().copied())?;
    unopt.set_initial_params(param_overrides.iter().copied())?;
    assert!(opt.is_instrument());

    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_opt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut out_unopt = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(0.85),
    });

    let mut peak = 0.0_f32;
    let mut max_lr_diff = 0.0_f32;
    let mut max_opt_diff = 0.0_f32;
    for b in 0..hold_blocks {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
        opt.process(&ctx, input.as_slice(), out_opt.as_slice_mut(), &events)?;
        unopt.process(&ctx, input.as_slice(), out_unopt.as_slice_mut(), &events)?;
        events.clear();
        for i in 0..DEFAULT_BLOCK_SIZE {
            let (l, r) = (out_opt.left()[i], out_opt.right()[i]);
            assert!(l.is_finite() && r.is_finite(), "{preset_id} 输出非有限值");
            peak = peak.max(l.abs()).max(r.abs());
            max_lr_diff = max_lr_diff.max((l - r).abs());
            max_opt_diff = max_opt_diff
                .max((l - out_unopt.left()[i]).abs())
                .max((r - out_unopt.right()[i]).abs());
        }
    }
    assert_eq!(opt.active_voices(), 1);
    assert!(peak > 0.05, "{preset_id} 音符触发后应产生清晰信号：{peak}");
    assert!(
        max_opt_diff < 1.0e-4,
        "{preset_id} 优化前后偏差过大：{max_opt_diff}"
    );

    events.push_note(NoteEvent::NoteOff {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
    });
    for b in hold_blocks..(hold_blocks + release_blocks) {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (b * DEFAULT_BLOCK_SIZE) as i64);
        opt.process(&ctx, input.as_slice(), out_opt.as_slice_mut(), &events)?;
        events.clear();
    }
    assert_eq!(opt.active_voices(), 0, "{preset_id} 释音后声部应完全回收");
    let (tail_l, tail_r) = out_opt.peak();
    assert!(tail_l < 1.0e-6 && tail_r < 1.0e-6);
    Ok((peak, max_lr_diff))
}

#[test]
fn m4_builtin_instrument_presets_render_respond_and_reclaim_voices() -> TestResult {
    // 1. preset.synth.lead（PWM 方波 + 三角副低音 + 滤波 + tanh）
    verify_instrument_preset(PRESET_SYNTH_LEAD, &[], 45, 320)?;

    // 2. preset.synth.pad（4 阶 RepeatZone 齐奏 + StereoWidth：宽声场 L!=R，width=0 塌缩为单声道）
    let (_, wide_diff) = verify_instrument_preset(
        PRESET_SYNTH_PAD,
        &[("attack", 0.05), ("release", 0.15)],
        80,
        260,
    )?;
    assert!(
        wide_diff > 0.05,
        "pad 宽声场左右声道应存在明显差异：{wide_diff}"
    );

    let (_, mono_diff) = verify_instrument_preset(
        PRESET_SYNTH_PAD,
        &[("attack", 0.05), ("release", 0.15), ("width", 0.0)],
        80,
        260,
    )?;
    assert!(
        mono_diff < 1.0e-5,
        "pad width=0 时应塌缩为单声道：{mono_diff}"
    );

    // 3. preset.drum.kick（扫频正弦 + 带通噪声瞬态 + tanh 饱和 + 零持续衰减）
    verify_instrument_preset(PRESET_DRUM_KICK, &[], 20, 420)?;

    // 验证参数事件实时调制（如 synth.lead 的 cutoff）不会产生非有限值。
    let groups = builtin_groups();
    let lead_g = group_by_id(&groups, PRESET_SYNTH_LEAD)?;
    let mut lead = compile_group(&lead_g, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    lead.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    let mut events = EventBuffer::with_capacity(4, 4);
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::C4,
        velocity: Velocity::new(0.9),
    });
    if let Some(cutoff_id) = lead.param_id("cutoff") {
        events.push_param(ParamEvent::new(8, cutoff_id, 600.0));
    }
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    lead.process(
        &make_ctx(DEFAULT_BLOCK_SIZE, 0),
        input.as_slice(),
        output.as_slice_mut(),
        &events,
    )?;
    assert!(output.left().iter().all(|x| x.is_finite()));
    Ok(())
}
