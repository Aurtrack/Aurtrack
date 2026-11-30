use std::f32::consts::TAU;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NoteEvent, SampleRate, StereoBlock,
    Velocity,
};
use aurtrack_graph::{PRESET_FX_CHORUS, PRESET_FX_REVERB, PRESET_SYNTH_FM, builtin_groups};

use super::{BoxError, TestResult, group_by_id, make_ctx};
use crate::{
    CompileOptions, CompiledGroupProcessor, DEFAULT_POLYPHONY, SampleBank, compile_group,
    compile_group_with_options,
};

fn render_reverb_burst(
    proc: &mut CompiledGroupProcessor,
    burst_freq_hz: f32,
    total_blocks: usize,
) -> Result<(Vec<f32>, Vec<f32>), BoxError> {
    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::with_capacity(4, 4);
    let mut left = Vec::with_capacity(total_blocks * DEFAULT_BLOCK_SIZE);
    let mut right = Vec::with_capacity(total_blocks * DEFAULT_BLOCK_SIZE);

    for block_idx in 0..total_blocks {
        input.clear();
        if block_idx < 4 {
            let base = block_idx * DEFAULT_BLOCK_SIZE;
            for i in 0..DEFAULT_BLOCK_SIZE {
                let sample = (TAU * burst_freq_hz * ((base + i) as f32 / sr)).sin();
                input.left_mut()[i] = sample;
                input.right_mut()[i] = sample * 0.5;
            }
        }
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        for (&l, &r) in output.left().iter().zip(output.right()) {
            assert!(l.is_finite() && r.is_finite(), "混响输出包含非有限浮点值");
        }
        left.extend_from_slice(output.left());
        right.extend_from_slice(output.right());
    }
    Ok((left, right))
}

#[test]
fn preset_fx_reverb_unrolls_six_taps_produces_tail_and_matches_unoptimized() -> TestResult {
    let groups = builtin_groups();
    let reverb = group_by_id(&groups, PRESET_FX_REVERB)?;
    let bank = SampleBank::new();

    let mut opt =
        compile_group_with_options(&reverb, &groups, &bank, 1, CompileOptions::optimized())?;
    let mut unopt =
        compile_group_with_options(&reverb, &groups, &bank, 1, CompileOptions::unoptimized())?;
    opt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    unopt.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    assert!(!opt.is_instrument());
    for key in ["room_ms", "decay", "damping", "mix"] {
        assert!(opt.param_id(key).is_some(), "混响预设应导出参数 {key}");
    }

    // 确认 6 阶 RepeatZone 已静态展开为 6 个立体声延迟与 12 个左右声道低通滤波器状态槽。
    let layout = opt.compiled().state_layout();
    assert_eq!(layout.delays, 6);
    assert_eq!(layout.biquads, 12);

    let (opt_l, opt_r) = render_reverb_burst(&mut opt, 1000.0, 160)?;
    let (unopt_l, unopt_r) = render_reverb_burst(&mut unopt, 1000.0, 160)?;

    let mut max_diff = 0.0_f32;
    for i in 0..opt_l.len() {
        max_diff = max_diff
            .max((opt_l[i] - unopt_l[i]).abs())
            .max((opt_r[i] - unopt_r[i]).abs());
    }
    assert!(
        max_diff < 1.0e-4,
        "混响优化编译与未优化编译偏差过大：{max_diff}"
    );

    // 输入在第 4 块（256 帧）后完全静音，检查 800..10000 帧区间产生清晰立体声尾音且保持左右不对称。
    let tail_l = opt_l[800..10_000]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    let tail_r = opt_r[800..10_000]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(tail_l > 0.03, "混响左声道尾音能量过弱：{tail_l}");
    assert!(tail_r > 0.015, "混响右声道尾音能量过弱：{tail_r}");
    assert!(
        tail_l > tail_r * 1.5,
        "混响应保留左右立体声独立通道比例：L={tail_l}, R={tail_r}"
    );

    // 验证高频阻尼与纯干声 mix = 0.0 行为。
    opt.reset();
    opt.set_initial_params([("damping", 12_000.0), ("mix", 1.0)])?;
    let (bright_l, _) = render_reverb_burst(&mut opt, 5000.0, 120)?;

    opt.reset();
    opt.set_initial_params([("damping", 700.0), ("mix", 1.0)])?;
    let (dark_l, _) = render_reverb_burst(&mut opt, 5000.0, 120)?;

    let bright_energy: f64 = bright_l[800..].iter().map(|&s| f64::from(s).powi(2)).sum();
    let dark_energy: f64 = dark_l[800..].iter().map(|&s| f64::from(s).powi(2)).sum();
    assert!(
        dark_energy < bright_energy * 0.2,
        "低阻尼截止频率应显著衰减 5 kHz 高频尾音：bright={bright_energy}, dark={dark_energy}"
    );

    opt.reset();
    opt.set_initial_params([("mix", 0.0)])?;
    let (dry_l, _) = render_reverb_burst(&mut opt, 1000.0, 24)?;
    let dry_tail = dry_l[256..]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(dry_tail < 1.0e-6, "mix=0 时输入静音后不应残留湿声尾音");
    Ok(())
}

#[test]
fn preset_fx_chorus_modulates_stereo_signal_and_respects_mix() -> TestResult {
    let groups = builtin_groups();
    let chorus = group_by_id(&groups, PRESET_FX_CHORUS)?;
    let mut proc = compile_group(&chorus, &groups, &SampleBank::new(), 1)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    assert!(!proc.is_instrument());
    for key in ["rate", "depth_ms", "mix"] {
        assert!(proc.param_id(key).is_some(), "合唱预设应导出参数 {key}");
    }
    assert_eq!(proc.compiled().state_layout().osc_tones, 2);
    assert_eq!(proc.compiled().state_layout().delays, 2);

    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let events = EventBuffer::with_capacity(4, 4);

    let mut peak_l = 0.0_f32;
    let mut peak_r = 0.0_f32;
    let mut max_wet_diff = 0.0_f32;
    for block_idx in 0..80 {
        let base = block_idx * DEFAULT_BLOCK_SIZE;
        for i in 0..DEFAULT_BLOCK_SIZE {
            let s = (TAU * 440.0 * ((base + i) as f32 / sr)).sin();
            input.left_mut()[i] = s;
            input.right_mut()[i] = -s * 0.8;
        }
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, base as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;

        for i in 0..DEFAULT_BLOCK_SIZE {
            let l = output.left()[i];
            let r = output.right()[i];
            assert!(l.is_finite() && r.is_finite(), "合唱输出包含非有限浮点值");
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
            if block_idx >= 12 {
                max_wet_diff = max_wet_diff.max((l - input.left()[i]).abs());
            }
        }
    }

    assert!(peak_l > 0.25 && peak_r > 0.2, "合唱应输出清晰立体声信号");
    assert!(
        max_wet_diff > 0.15,
        "合唱调制延迟湿声应与干声产生明显相位/音高调制差异：{max_wet_diff}"
    );

    // 验证 mix = 0.0 精确直通干声。
    proc.reset();
    proc.set_initial_params([("mix", 0.0)])?;
    let ctx = make_ctx(DEFAULT_BLOCK_SIZE, 0);
    proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
    for i in 0..DEFAULT_BLOCK_SIZE {
        assert!((output.left()[i] - input.left()[i]).abs() < 1.0e-5);
        assert!((output.right()[i] - input.right()[i]).abs() < 1.0e-5);
    }
    Ok(())
}

fn render_fm_note(
    proc: &mut CompiledGroupProcessor,
    mod_index: f64,
    hold_blocks: usize,
) -> Result<Vec<f32>, BoxError> {
    proc.reset();
    proc.set_initial_params([("mod_index", mod_index)])?;
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);
    events.push_note(NoteEvent::NoteOn {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
        velocity: Velocity::new(0.85),
    });

    let mut trace = Vec::with_capacity(hold_blocks * DEFAULT_BLOCK_SIZE);
    for block_idx in 0..hold_blocks {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
        for (&l, &r) in output.left().iter().zip(output.right()) {
            assert!(l.is_finite() && r.is_finite(), "FM 合成器输出非有限值");
        }
        trace.extend_from_slice(output.left());
    }
    Ok(trace)
}

#[test]
fn preset_synth_fm_modulates_timbre_and_releases_cleanly() -> TestResult {
    let groups = builtin_groups();
    let fm_group = group_by_id(&groups, PRESET_SYNTH_FM)?;
    let mut proc = compile_group(&fm_group, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    proc.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    assert!(proc.is_instrument());
    for key in [
        "mod_ratio",
        "mod_index",
        "attack",
        "decay",
        "sustain",
        "release",
    ] {
        assert!(proc.param_id(key).is_some(), "FM 合成器应导出参数 {key}");
    }
    assert_eq!(proc.compiled().state_layout().osc_tones, 2);

    // 对比 mod_index = 0（纯正弦载波）与 mod_index = 360（强 FM 调制）波形，确认频率调制真实生效。
    let pure_sine = render_fm_note(&mut proc, 0.0, 24)?;
    let modulated = render_fm_note(&mut proc, 360.0, 24)?;
    let fm_peak = modulated.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    let max_mod_diff = pure_sine
        .iter()
        .zip(&modulated)
        .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
    assert!(fm_peak > 0.25, "FM 合成器应输出清晰非静音波形：{fm_peak}");
    assert!(
        max_mod_diff > 0.2,
        "开启 FM 调制深度后波形应与零调制纯正弦产生明显差异：{max_mod_diff}"
    );
    assert_eq!(proc.active_voices(), 1);

    // 触发 NoteOff 并运行超过 0.3 s 释音时长，验证声部与尾音彻底归零。
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(8, 4);
    events.push_note(NoteEvent::NoteOff {
        sample_offset: 0,
        note_id: 1,
        pitch: MidiPitch::A4,
    });
    for block_idx in 24..420 {
        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        proc.process(&ctx, input.as_slice(), output.as_slice_mut(), &events)?;
        events.clear();
    }

    assert_eq!(proc.active_voices(), 0);
    let (tail_l, tail_r) = output.peak();
    assert!(tail_l < 1.0e-6 && tail_r < 1.0e-6);
    Ok(())
}
