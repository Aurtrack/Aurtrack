use std::f32::consts::SQRT_2;
use std::f64::consts::TAU;

use aurtrack_core::{
    ClipId, Frame, GroupId, MidiExpressionId, MidiPitch, NodeId, NoteId, SampleRate,
    TICKS_PER_QUARTER, Tempo, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, FadeCurve, MidiExpressionPoint, Note, Project, Track, TrackKind,
};
use aurtrack_graph::{PRESET_SYNTH_BASIC, PRESET_SYNTH_PLUCK};

use super::{TestResult, assert_close, register_stereo_asset, render_frames};
use crate::session::ScheduledExprKind;
use crate::{
    LoadedMediaBank, NoopPluginFactory as Noop, PreparedSession, create_engine_pair,
    render_offline, render_track_pre_fader,
};

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()))
}

fn assert_bit_exact_silence(left: &[f32], right: &[f32], label: &str) {
    let zero_bits = 0.0_f32.to_bits();
    for (idx, (&l, &r)) in left.iter().zip(right.iter()).enumerate() {
        assert_eq!(l.to_bits(), zero_bits, "{label} L[{idx}] 应为严格 0.0");
        assert_eq!(r.to_bits(), zero_bits, "{label} R[{idx}] 应为严格 0.0");
    }
}

fn assert_rt_offline_parity(
    project: &Project,
    media: &LoadedMediaBank,
    total: usize,
) -> Result<crate::RenderedAudio, Box<dyn std::error::Error>> {
    let off = render_offline(project, media, &Noop, Frame::ZERO, total as u64)?;
    let sess = PreparedSession::compile(project, media, &Noop)?;
    let (mut ctrl, mut rt) = create_engine_pair(sess, project.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut rt, total);
    for i in 0..total {
        assert!(off.left[i].is_finite() && off.right[i].is_finite());
        assert_eq!(rt_l[i].to_bits(), off.left[i].to_bits());
        assert_eq!(rt_r[i].to_bits(), off.right[i].to_bits());
    }
    Ok(off)
}

fn make_project(name: &str) -> Result<Project, Box<dyn std::error::Error>> {
    Ok(Project::new(name)
        .with_sample_rate(SampleRate::DEFAULT)
        .with_tempo(Tempo::new(120.0)?))
}

fn make_sine_wave(frames: usize, freq_hz: f64, sr: f64, amp: f64) -> Vec<f32> {
    (0..frames)
        .map(|i| (amp * (TAU * freq_hz * i as f64 / sr).sin()) as f32)
        .collect()
}

#[test]
fn m9_muted_midi_clip_emits_bit_exact_silence() -> TestResult {
    let note = Note::new(
        NoteId::new("nte-m9-mute")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(480),
    )
    .with_velocity(Velocity::new(0.9));
    let exprs = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-m9-cc")?, Tick(60), 64, 1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-m9-pb")?, Tick(120), 0.5),
    ];
    let muted_clip = Clip::new(
        ClipId::new("clp-m9-midi-muted")?,
        "MutedMidi",
        Tick::ZERO,
        Tick(960),
        ClipContent::midi(vec![note]).with_cc_events(exprs),
    )
    .with_muted(true);
    let track = Track::new(
        TrackId::new("trk-m9-midi-mute")?,
        "MidiMute",
        TrackKind::Midi,
    )
    .with_device(DeviceSlot::node_group(
        NodeId::new("nde-m9-mute-syn")?,
        GroupId::new(PRESET_SYNTH_BASIC)?,
    ))
    .with_clip(muted_clip);
    let proj = make_project("m9-muted-midi")?.with_track(track);
    let media = LoadedMediaBank::new(proj.sample_rate);
    let sess = PreparedSession::compile(&proj, &media, &Noop)?;
    assert_eq!(sess.tracks[0].note_events.len(), 0);
    assert_eq!(sess.tracks[0].midi_expr_events.len(), 0);

    let off = assert_rt_offline_parity(&proj, &media, 4_096)?;
    assert_bit_exact_silence(&off.left, &off.right, "静音 MIDI");
    Ok(())
}

#[test]
fn m9_muted_audio_clip_emits_bit_exact_silence_and_preserves_siblings() -> TestResult {
    let mut proj = make_project("m9-muted-audio")?;
    let mut media = LoadedMediaBank::new(proj.sample_rate);
    let ast = register_stereo_asset(
        &mut proj,
        &mut media,
        "ast-m9-mute-dc",
        vec![0.75_f32; 2_000],
        vec![-0.5_f32; 2_000],
    )?;
    let muted = Clip::new_audio(
        ClipId::new("clp-m9-aud-muted")?,
        "MutedAud",
        Tick::ZERO,
        Tick(40),
        ast.clone(),
    )
    .with_muted(true);
    let tid = TrackId::new("trk-m9-aud-mute")?;
    let only_muted = proj
        .clone()
        .with_track(Track::new(tid.clone(), "AudMute", TrackKind::Audio).with_clip(muted.clone()));
    let sess = PreparedSession::compile(&only_muted, &media, &Noop)?;
    assert_eq!(sess.tracks[0].audio_clips.len(), 0);
    let off = assert_rt_offline_parity(&only_muted, &media, 1_000)?;
    let pre = render_track_pre_fader(&only_muted, &media, &Noop, &tid, Frame::ZERO, 1_000)?;
    assert_bit_exact_silence(&off.left, &off.right, "静音音频离线/实时");
    assert_bit_exact_silence(&pre.left, &pre.right, "静音音频推子前");

    // 同轨放静音片段 [0, 40) 与激活片段 [40, 80)：前半段静默，后半段发声。
    let active = Clip::new_audio(
        ClipId::new("clp-m9-aud-active")?,
        "ActiveAud",
        Tick(40),
        Tick(40),
        ast,
    );
    let mixed = proj.with_track(
        Track::new(tid, "AudMixed", TrackKind::Audio)
            .with_clip(muted)
            .with_clip(active),
    );
    let out = render_offline(&mixed, &media, &Noop, Frame::ZERO, 2_000)?;
    assert_bit_exact_silence(&out.left[..1_000], &out.right[..1_000], "静音段");
    assert_close(out.left[1_000], 0.75, 1e-6, "未静音段 L");
    assert_close(out.right[1_999], -0.5, 1e-6, "未静音段 R");
    Ok(())
}

#[test]
fn m9_looped_midi_clip_tiles_notes_and_expressions_with_boundary_truncation() -> TestResult {
    // 120 BPM / 48 kHz 下 1 拍 = 960 ticks = 24,000 帧；片段 4 拍，循环周期 1 拍。
    let beat = TICKS_PER_QUARTER;
    let long_note = Note::new(
        NoteId::new("nte-m9-long")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(1_200),
    )
    .with_velocity(Velocity::new(0.85));
    let oob_note = Note::new(
        NoteId::new("nte-m9-oob")?,
        MidiPitch::A4,
        Tick(1_000),
        Tick(200),
    );
    let exprs = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-m9-sus")?, Tick(120), 64, 0.5),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-m9-bend")?, Tick(480), 0.75),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-m9-oob")?, Tick(960), 1, 1.0),
    ];
    let clip = Clip::new(
        ClipId::new("clp-m9-midi-loop")?,
        "LoopedMidi",
        Tick::ZERO,
        Tick(beat * 4),
        ClipContent::midi(vec![long_note, oob_note]).with_cc_events(exprs),
    )
    .with_loop(true, Some(Tick(beat)));
    let proj = make_project("m9-midi-loop")?.with_track(
        Track::new(TrackId::new("trk-m9-mloop")?, "MidiLoop", TrackKind::Midi).with_clip(clip),
    );
    let media = LoadedMediaBank::new(proj.sample_rate);
    let sess = PreparedSession::compile(&proj, &media, &Noop)?;
    let notes = &sess.tracks[0].note_events;
    let expr_events = &sess.tracks[0].midi_expr_events;

    assert_eq!(notes.len(), 8);
    let expected_notes = [
        (Frame(0), true),
        (Frame(24_000), false),
        (Frame(24_000), true),
        (Frame(48_000), false),
        (Frame(48_000), true),
        (Frame(72_000), false),
        (Frame(72_000), true),
        (Frame(96_000), false),
    ];
    for (idx, &(frame, is_on)) in expected_notes.iter().enumerate() {
        assert_eq!((notes[idx].frame, notes[idx].is_note_on), (frame, is_on));
        assert_eq!(notes[idx].pitch, MidiPitch::C4);
    }

    assert_eq!(expr_events.len(), 8);
    for cycle in 0..4_i64 {
        let base = cycle * 24_000;
        assert_eq!(expr_events[(cycle * 2) as usize].frame, Frame(base + 3_000));
        assert_eq!(
            expr_events[(cycle * 2) as usize].kind,
            ScheduledExprKind::Cc(64)
        );
        assert_eq!(
            expr_events[(cycle * 2 + 1) as usize].frame,
            Frame(base + 12_000)
        );
        assert_eq!(
            expr_events[(cycle * 2 + 1) as usize].kind,
            ScheduledExprKind::PitchBend
        );
    }

    // 尾轮非整周期（2.5 拍 = 2400 ticks）：末轮跨界音符截断至 60,000 帧，超界音符跳过。
    let partial = Clip::new_midi(
        ClipId::new("clp-m9-partial")?,
        "Partial",
        Tick::ZERO,
        Tick(2_400),
        vec![
            Note::new(NoteId::new("nte-p1")?, MidiPitch::C4, Tick::ZERO, Tick(600)),
            Note::new(
                NoteId::new("nte-p2")?,
                MidiPitch::new(64)?,
                Tick(600),
                Tick(200),
            ),
        ],
    )
    .with_loop(true, Some(Tick(beat)));
    let p_proj = make_project("m9-midi-partial")?.with_track(
        Track::new(TrackId::new("trk-m9-part")?, "Part", TrackKind::Midi).with_clip(partial),
    );
    let p_notes = &PreparedSession::compile(&p_proj, &media, &Noop)?.tracks[0].note_events;
    assert_eq!(p_notes.len(), 10);
    assert_eq!(
        (p_notes[9].frame, p_notes[9].is_note_on),
        (Frame(60_000), false)
    );
    Ok(())
}

#[test]
fn m9_looped_midi_clip_audio_renders_four_distinct_cycles_bit_exact() -> TestResult {
    let beat = TICKS_PER_QUARTER;
    let note = Note::new(
        NoteId::new("nte-m9-pluck")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(240),
    )
    .with_velocity(Velocity::new(0.9));
    let clip = Clip::new(
        ClipId::new("clp-m9-pluck-loop")?,
        "PluckLoop",
        Tick::ZERO,
        Tick(beat * 4),
        ClipContent::midi(vec![note]).with_cc_events(vec![MidiExpressionPoint::pitch_bend(
            MidiExpressionId::new("mex-m9-plk-pb")?,
            Tick(120),
            0.25,
        )]),
    )
    .with_loop(true, Some(Tick(beat)));
    let proj = make_project("m9-midi-audio-loop")?.with_track(
        Track::new(TrackId::new("trk-m9-pluck")?, "Pluck", TrackKind::Midi)
            .with_device(
                DeviceSlot::node_group(
                    NodeId::new("nde-m9-pluck")?,
                    GroupId::new(PRESET_SYNTH_PLUCK)?,
                )
                .with_node_param("decay", 0.25)
                .with_node_param("release", 0.05),
            )
            .with_clip(clip),
    );
    let media = LoadedMediaBank::new(proj.sample_rate);
    let off = assert_rt_offline_parity(&proj, &media, 96_000)?;
    for cycle in 0..4_usize {
        let start = cycle * 24_000;
        let peak = peak_abs(&off.left[start..start + 4_000]);
        assert!(peak > 0.05, "第 {} 拍起音峰值过低：{peak}", cycle + 1);
    }
    Ok(())
}

#[test]
fn m9_looped_audio_clip_tiles_energy_with_declick_and_parity() -> TestResult {
    let beat = TICKS_PER_QUARTER;
    let mut proj = make_project("m9-audio-loop")?;
    let mut media = LoadedMediaBank::new(proj.sample_rate);
    let period = 24_000_usize;
    let ast = register_stereo_asset(
        &mut proj,
        &mut media,
        "ast-m9-loop-dc",
        vec![0.8_f32; period],
        vec![-0.6_f32; period],
    )?;
    let clip = Clip::new_audio(
        ClipId::new("clp-m9-aud-loop")?,
        "AudioLoop",
        Tick::ZERO,
        Tick(beat * 4),
        ast,
    )
    .with_loop(true, Some(Tick(beat)));
    proj = proj.with_track(
        Track::new(TrackId::new("trk-m9-aloop")?, "AudioLoop", TrackKind::Audio).with_clip(clip),
    );

    let sess = PreparedSession::compile(&proj, &media, &Noop)?;
    assert_eq!(
        sess.tracks[0].audio_clips[0].loop_period_frames,
        Some(24_000)
    );
    let off = assert_rt_offline_parity(&proj, &media, 96_000)?;

    for cycle in 0..4_usize {
        let start = cycle * period;
        assert_close(
            rms(&off.left[start + 200..start + period - 200]),
            0.8,
            1e-4,
            "循环周期平台 RMS",
        );
    }
    // 片段外首尾保留原始包络，内部回绕接缝应用约 2 ms 等功率微淡变去爆音。
    assert_close(off.left[0], 0.8, 1e-6, "外起点");
    assert_close(off.left[95_999], 0.8, 1e-6, "外终点");
    assert_close(off.left[23_999], 0.0, 1e-6, "内部接缝尾部");
    assert_close(off.left[24_000], 0.0, 1e-6, "内部接缝头部");
    assert_close(
        off.left[24_048],
        0.8 * FadeCurve::EqualPower.evaluate(0.5),
        1e-5,
        "内部接缝微淡入中点",
    );

    // 验证采样率切换（48k -> 44.1k）同步重标定 loop_period_frames。
    let (mut ctrl_44k, mut rt_44k) = create_engine_pair(sess, SampleRate::new(44_100)?);
    ctrl_44k.play()?;
    let (l_44k, _) = render_frames(&mut rt_44k, 88_200);
    assert_close(rms(&l_44k[66_400..88_000]), 0.8, 1e-3, "44.1 kHz 第 4 周期");
    Ok(())
}

#[test]
fn m9_looped_audio_clip_handles_short_asset_reverse_repitch_and_wsola() -> TestResult {
    let beat = TICKS_PER_QUARTER;
    let mut proj = make_project("m9-audio-loop-modes")?;
    let mut media = LoadedMediaBank::new(proj.sample_rate);
    let wave = make_sine_wave(6_000, 440.0, proj.sample_rate.as_f64(), 0.7);
    let ast = register_stereo_asset(&mut proj, &mut media, "ast-m9-short", wave.clone(), wave)?;

    // 1. 短素材（6,000 帧 < 24,000 帧周期）：后半周期静默不越界，4 周期重复。
    let short_clip = Clip::new_audio(
        ClipId::new("clp-m9-short-loop")?,
        "Short",
        Tick::ZERO,
        Tick(beat * 4),
        ast.clone(),
    )
    .with_loop(true, Some(Tick(beat)));
    let short_p = proj.clone().with_track(
        Track::new(TrackId::new("trk-m9-short")?, "Short", TrackKind::Audio).with_clip(short_clip),
    );
    let short_out = render_offline(&short_p, &media, &Noop, Frame::ZERO, 96_000)?;
    for cycle in 0..4_usize {
        let base = cycle * 24_000;
        assert!(rms(&short_out.left[base + 200..base + 5_500]) > 0.35);
        assert_eq!(peak_abs(&short_out.left[base + 6_000..base + 24_000]), 0.0);
    }

    // 2. 倒放 + 1.5x 变速循环与 WSOLA 保调移调循环：全样本有限且 4 周期均有能量。
    for (name, content, end_off, min_rms) in [
        (
            "rev",
            ClipContent::audio(ast.clone())
                .with_reversed(true)
                .with_playback_rate(1.5),
            3_500_usize,
            0.3_f32,
        ),
        (
            "wsola",
            ClipContent::audio(ast)
                .with_pitch_semitones(7.0)
                .with_preserve_pitch(true),
            5_000_usize,
            0.25_f32,
        ),
    ] {
        let c = Clip::new(
            ClipId::new(format!("clp-m9-{name}"))?,
            name,
            Tick::ZERO,
            Tick(beat * 4),
            content,
        )
        .with_loop(true, Some(Tick(beat)));
        let p = proj.clone().with_track(
            Track::new(
                TrackId::new(format!("trk-m9-{name}"))?,
                name,
                TrackKind::Audio,
            )
            .with_clip(c),
        );
        let out = render_offline(&p, &media, &Noop, Frame::ZERO, 96_000)?;
        assert!(out.left.iter().all(|s| s.is_finite()));
        for cycle in 0..4_usize {
            let base = cycle * 24_000;
            assert!(rms(&out.left[base + 200..base + end_off]) > min_rms);
        }
    }
    Ok(())
}

#[test]
fn m9_auto_crossfade_applies_equal_power_and_differs_from_disabled() -> TestResult {
    // 120 BPM / 48 kHz 下 1 tick = 25 帧：[0, 1000) 与 [600, 1600) 重叠 400 帧，中点帧 800。
    let mut base = make_project("m9-auto-xfade")?;
    let mut media = LoadedMediaBank::new(base.sample_rate);
    let ast = register_stereo_asset(
        &mut base,
        &mut media,
        "ast-m9-xfade-dc",
        vec![1.0_f32; 2_000],
        vec![-0.5_f32; 2_000],
    )?;
    let c1 = Clip::new_audio(
        ClipId::new("clp-xf-1")?,
        "C1",
        Tick::ZERO,
        Tick(40),
        ast.clone(),
    );
    let c2 = Clip::new_audio(ClipId::new("clp-xf-2")?, "C2", Tick(24), Tick(40), ast);
    let track = Track::new(TrackId::new("trk-xf")?, "XF", TrackKind::Audio)
        .with_clip(c1)
        .with_clip(c2);

    let proj_on = base
        .clone()
        .with_auto_crossfade(true)
        .with_track(track.clone());
    let proj_off = base.with_auto_crossfade(false).with_track(track);
    let out_on = assert_rt_offline_parity(&proj_on, &media, 1_600)?;
    let out_off = render_offline(&proj_off, &media, &Noop, Frame::ZERO, 1_600)?;

    // 开启时：重叠中点为等功率叠加 ~sqrt(2) ≈ 1.414，过渡平滑无 2.0 阶跃。
    assert_close(out_on.left[300], 1.0, 1e-6, "重叠前 L");
    assert_close(out_on.left[600], 1.0, 1e-3, "重叠起点");
    assert_close(out_on.left[800], SQRT_2, 1e-2, "等功率中点 L ≈ sqrt(2)");
    assert_close(out_on.right[800], -0.5 * SQRT_2, 1e-2, "等功率中点 R");
    assert_close(out_on.left[999], 1.0, 1e-3, "重叠终点");
    assert_close(out_on.left[1_200], 1.0, 1e-6, "重叠后 L");

    // 关闭时：硬叠加为 2.0，与开启态显著不同。
    assert_close(out_off.left[800], 2.0, 1e-6, "关闭自动交叉淡变硬叠加 L");
    assert_close(out_off.right[800], -1.0, 1e-6, "关闭自动交叉淡变硬叠加 R");
    assert!((out_on.left[800] - out_off.left[800]).abs() > 0.5);
    Ok(())
}

#[test]
fn m9_auto_crossfade_skips_enclosure_and_clamps_chain_bounds() -> TestResult {
    let mut base = make_project("m9-auto-xfade-bounds")?;
    let mut media = LoadedMediaBank::new(base.sample_rate);
    let ast = register_stereo_asset(
        &mut base,
        &mut media,
        "ast-m9-xf-b",
        vec![1.0_f32; 2_000],
        vec![1.0_f32; 2_000],
    )?;
    let c1 = Clip::new_audio(
        ClipId::new("clp-xb-1")?,
        "C1",
        Tick::ZERO,
        Tick(40),
        ast.clone(),
    );
    let inner = Clip::new_audio(
        ClipId::new("clp-xb-in")?,
        "In",
        Tick(8),
        Tick(16),
        ast.clone(),
    );
    let encl_proj = base.clone().with_auto_crossfade(true).with_track(
        Track::new(TrackId::new("trk-xb-encl")?, "Encl", TrackKind::Audio)
            .with_clip(c1.clone())
            .with_clip(inner),
    );
    let encl_out = render_offline(&encl_proj, &media, &Noop, Frame::ZERO, 1_000)?;
    assert_close(encl_out.left[400], 2.0, 1e-6, "完全包含关系不覆盖包络");

    // 显式更长淡出（500 > 400）保留原长度与线性曲线；三片段连续重叠保证 fade_in + fade_out <= len。
    let c1_long = c1.with_fades(0, 500, FadeCurve::Linear, FadeCurve::Linear);
    let c2 = Clip::new_audio(
        ClipId::new("clp-xb-2")?,
        "C2",
        Tick(24),
        Tick(40),
        ast.clone(),
    );
    let c3 = Clip::new_audio(ClipId::new("clp-xb-3")?, "C3", Tick(36), Tick(40), ast);
    let chain_proj = base.with_auto_crossfade(true).with_track(
        Track::new(TrackId::new("trk-xb-chain")?, "Chain", TrackKind::Audio)
            .with_clip(c1_long)
            .with_clip(c2)
            .with_clip(c3),
    );
    let clips = &PreparedSession::compile(&chain_proj, &media, &Noop)?.tracks[0].audio_clips;
    assert_eq!(
        (clips[0].fade_out_frames, clips[0].fade_out_curve),
        (500, FadeCurve::Linear)
    );
    assert_eq!(clips[1].fade_out_curve, FadeCurve::EqualPower);
    assert!(clips[1].fade_in_frames + clips[1].fade_out_frames <= 1_000);
    let chain_out = render_offline(&chain_proj, &media, &Noop, Frame::ZERO, 1_900)?;
    assert!(chain_out.left.iter().all(|s| s.is_finite()));
    Ok(())
}
