use aurtrack_core::{
    ClipId, Frame, GroupId, MidiExpressionId, MidiPitch, NodeId, NoteEvent, NoteId, SampleRate,
    Tempo, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    Clip, ClipContent, DeviceSlot, MidiExpressionPoint, Note, Project, Track, TrackKind,
};
use aurtrack_graph::{PRESET_DRUM_KIT, PRESET_SYNTH_BASIC};

use super::{TestResult, render_frames};
use crate::renderer::collect_track_notes;
use crate::{
    ControlMessage, LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair,
    render_offline,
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

fn estimate_zero_crossing_freq(samples: &[f32], sample_rate: f64) -> f64 {
    let trim = samples.len() / 8;
    let slice = &samples[trim..samples.len().saturating_sub(trim)];
    let (mut first, mut last, mut count) = (None, 0.0_f64, 0_usize);
    for (idx, pair) in slice.windows(2).enumerate() {
        let (y0, y1) = (f64::from(pair[0]), f64::from(pair[1]));
        if y0 <= 0.0 && y1 > 0.0 {
            let cross = idx as f64 + (-y0 / (y1 - y0));
            if first.is_none() {
                first = Some(cross);
            }
            last = cross;
            count += 1;
        }
    }
    match first {
        Some(start) if count >= 2 && last > start => {
            (count - 1) as f64 * sample_rate / (last - start)
        },
        _ => 0.0,
    }
}

fn count_zero_crossings(samples: &[f32]) -> usize {
    let mut crossings = 0_usize;
    for pair in samples.windows(2) {
        if (pair[0] <= 0.0 && pair[1] > 0.0) || (pair[0] >= 0.0 && pair[1] < 0.0) {
            crossings += 1;
        }
    }
    crossings
}

fn make_synth_project(
    name: &str,
    notes: Vec<Note>,
    cc_events: Vec<MidiExpressionPoint>,
    clip_duration: Tick,
) -> Result<(Project, TrackId), Box<dyn std::error::Error>> {
    let trk_id = TrackId::new("trk-m8-synth")?;
    let clip = Clip::new(
        ClipId::new("clp-m8-midi")?,
        "MidiExprClip",
        Tick::ZERO,
        clip_duration,
        ClipContent::midi(notes).with_cc_events(cc_events),
    );
    let track = Track::new(trk_id.clone(), "SynthExpr", TrackKind::Midi)
        .with_device(
            DeviceSlot::node_group(
                NodeId::new("nde-m8-synth")?,
                GroupId::new(PRESET_SYNTH_BASIC)?,
            )
            .with_node_param("sub_mix", 0.0)
            .with_node_param("cutoff", 700.0)
            .with_node_param("q", 0.707)
            .with_node_param("attack", 0.002)
            .with_node_param("decay", 0.04)
            .with_node_param("sustain", 0.8)
            .with_node_param("release", 0.04),
        )
        .with_clip(clip);
    let project = Project::new(name)
        .with_sample_rate(SampleRate::DEFAULT)
        .with_tempo(Tempo::new(120.0)?)
        .with_track(track);
    Ok((project, trk_id))
}

#[test]
fn m8_1_sustain_pedal_timeline_holds_and_releases_with_rt_offline_parity() -> TestResult {
    // 120 BPM @ 48 kHz 下 1 Tick = 25 帧：
    // 音符 [0, 480) = [0, 12000) 帧；CC 64 = 1.0 @ Tick 240 (6000 帧)；CC 64 = 0.0 @ Tick 1440 (36000 帧)。
    let note = Note::new(
        NoteId::new("nte-sus")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(480),
    )
    .with_velocity(Velocity::new(0.9));
    let cc_events = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-down")?, Tick(240), 64, 1.0),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-up")?, Tick(1_440), 64, 0.0),
    ];
    let (project, _) =
        make_synth_project("m8-sustain", vec![note.clone()], cc_events, Tick(2_880))?;
    let (baseline_proj, _) =
        make_synth_project("m8-sustain-dry", vec![note], Vec::new(), Tick(2_880))?;
    let media = LoadedMediaBank::new(project.sample_rate);

    let total = 48_000_usize;
    let offline = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;
    let dry = render_offline(
        &baseline_proj,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;

    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, total);

    // 实时与离线渲染必须逐样本 bit-exact 一致。
    for i in 0..total {
        assert_eq!(rt_l[i].to_bits(), offline.left[i].to_bits());
        assert_eq!(rt_r[i].to_bits(), offline.right[i].to_bits());
    }

    // NoteOff (12000) + release (1920) 之后的延音保持窗口 [20000..34000]：
    // 无延音踏板时已静默，踩下延音踏板时必须保持稳定可闻电平。
    let dry_rms = rms(&dry.left[20_000..34_000]);
    let held_rms = rms(&offline.left[20_000..34_000]);
    assert!(
        dry_rms < 1.0e-5,
        "无延音踏板时 NoteOff 后应已静默，实测 {dry_rms:.6}"
    );
    assert!(
        held_rms > 0.05,
        "CC 64 = 1.0 期间声部必须越过 NoteOff 持续发声，实测 RMS={held_rms:.5}"
    );

    // CC 64 = 0.0 (36000) 抬起踏板后经过 40 ms 释音，[42000..48000] 必须完全归零。
    let tail_peak = peak_abs(&offline.left[42_000..48_000]);
    assert!(
        tail_peak < 1.0e-5,
        "CC 64 = 0.0 抬起后声部应释放归零，实测峰值 {tail_peak:.6}"
    );
    Ok(())
}

#[test]
fn m8_1_pitch_bend_timeline_shifts_oscillator_pitch_cleanly() -> TestResult {
    let note = Note::new(
        NoteId::new("nte-pb")?,
        MidiPitch::A4,
        Tick::ZERO,
        Tick(1_920),
    )
    .with_velocity(Velocity::new(0.9));
    // Tick 480 (12000 帧) 处将弯音推至 +1.0（上移 2 半音：440 Hz -> ~493.88 Hz）。
    let bend_events = vec![MidiExpressionPoint::pitch_bend(
        MidiExpressionId::new("mex-pb-up")?,
        Tick(480),
        1.0,
    )];
    let (bent_proj, _) =
        make_synth_project("m8-pb-bent", vec![note.clone()], bend_events, Tick(1_920))?;
    let (dry_proj, _) = make_synth_project("m8-pb-dry", vec![note], Vec::new(), Tick(1_920))?;
    let media = LoadedMediaBank::new(bent_proj.sample_rate);
    let sr = bent_proj.sample_rate.as_f64();

    let total = 36_000_usize;
    let bent = render_offline(
        &bent_proj,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;
    let dry = render_offline(
        &dry_proj,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;

    let freq_dry = estimate_zero_crossing_freq(&dry.left[16_000..32_000], sr);
    let freq_before = estimate_zero_crossing_freq(&bent.left[1_000..11_000], sr);
    let freq_after = estimate_zero_crossing_freq(&bent.left[16_000..32_000], sr);
    let expected_ratio = 2.0_f64.powf(2.0 / 12.0);
    let actual_ratio = freq_after / freq_dry.max(1.0);

    assert!(
        (freq_before - 440.0).abs() < 8.0,
        "弯音事件之前频率应保持 A4≈440 Hz，实测 {freq_before:.2} Hz"
    );
    assert!(
        (actual_ratio - expected_ratio).abs() < 0.02,
        "+1.0 弯音相对基线频率比应接近 2^(2/12)≈{expected_ratio:.4}，实测 {actual_ratio:.4}（dry={freq_dry:.2} Hz, bent={freq_after:.2} Hz）"
    );

    // 验证 reprepare_for_sample_rate 会同步重标定 midi_expr_events 采样帧。
    let sess_48k = PreparedSession::compile(&bent_proj, &media, &NoopPluginFactory)?;
    let target_sr = SampleRate::new(44_100)?;
    let (mut ctrl_44k, mut rend_44k) = create_engine_pair(sess_48k, target_sr);
    ctrl_44k.play()?;
    // 44.1 kHz 下 Tick 480 (0.25 s) 对应 11025 帧。
    let (out_44k, _) = render_frames(&mut rend_44k, 33_075);
    let freq_44k_before = estimate_zero_crossing_freq(&out_44k[1_000..10_000], target_sr.as_f64());
    let freq_44k_after = estimate_zero_crossing_freq(&out_44k[14_000..30_000], target_sr.as_f64());
    assert!(
        (freq_44k_before - 440.0).abs() < 10.0 && freq_44k_after > 480.0,
        "采样率重编译后弯音帧位置应准确：before={freq_44k_before:.1} Hz, after={freq_44k_after:.1} Hz"
    );
    Ok(())
}

#[test]
fn m8_1_preset_drum_kit_timeline_renders_four_distinct_gm_voices() -> TestResult {
    let hits = [
        ("nte-dk-kick", 36_u8, 0_i64),
        ("nte-dk-snare", 38_u8, 960_i64),
        ("nte-dk-chat", 42_u8, 1_920_i64),
        ("nte-dk-ohat", 46_u8, 2_880_i64),
    ];
    let mut notes = Vec::with_capacity(hits.len());
    for (id, midi, tick) in hits {
        notes.push(
            Note::new(
                NoteId::new(id)?,
                MidiPitch::new(midi)?,
                Tick(tick),
                Tick(240),
            )
            .with_velocity(Velocity::new(0.95)),
        );
    }

    let track = Track::new(TrackId::new("trk-m8-drums")?, "DrumKit", TrackKind::Midi)
        .with_device(DeviceSlot::node_group(
            NodeId::new("nde-m8-drums")?,
            GroupId::new(PRESET_DRUM_KIT)?,
        ))
        .with_clip(Clip::new_midi(
            ClipId::new("clp-m8-drums")?,
            "FourHits",
            Tick::ZERO,
            Tick(3_840),
            notes,
        ));
    let project = Project::new("m8-drum-kit")
        .with_sample_rate(SampleRate::DEFAULT)
        .with_tempo(Tempo::new(120.0)?)
        .with_track(track);
    let media = LoadedMediaBank::new(project.sample_rate);

    let out = render_offline(&project, &media, &NoopPluginFactory, Frame::ZERO, 96_000)?;
    let kick = &out.left[0..24_000];
    let snare = &out.left[24_000..48_000];
    let chat = &out.left[48_000..72_000];
    let ohat = &out.left[72_000..96_000];

    assert!(peak_abs(kick) > 0.25, "底鼓峰值过低：{}", peak_abs(kick));
    assert!(peak_abs(snare) > 0.15, "军鼓峰值过低：{}", peak_abs(snare));
    assert!(peak_abs(chat) > 0.10, "闭镲峰值过低：{}", peak_abs(chat));
    assert!(peak_abs(ohat) > 0.10, "开镲峰值过低：{}", peak_abs(ohat));

    let kick_zc = count_zero_crossings(&kick[..1_920]);
    let snare_zc = count_zero_crossings(&snare[..1_920]);
    let chat_zc = count_zero_crossings(&chat[..1_920]);
    let ohat_zc = count_zero_crossings(&ohat[..1_920]);
    assert!(
        kick_zc < snare_zc && snare_zc < chat_zc && ohat_zc > snare_zc,
        "四鼓声部频谱重心应明显区分：kick={kick_zc}, snare={snare_zc}, chat={chat_zc}, ohat={ohat_zc}"
    );

    let chat_tail = rms(&chat[2_880..11_520]);
    let ohat_tail = rms(&ohat[2_880..11_520]);
    assert!(
        ohat_tail > chat_tail * 5.0 && ohat_tail > 0.01,
        "开镲尾音能量应显著高于闭镲：open={ohat_tail:.5}, closed={chat_tail:.5}"
    );
    let diff_ks = kick[..1_024]
        .iter()
        .zip(&snare[..1_024])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(diff_ks > 0.2, "底鼓与军鼓瞬态波形差异过小：{diff_ks}");
    Ok(())
}

#[test]
fn m8_1_live_audition_cc_and_pitch_bend_work_while_paused() -> TestResult {
    let (project, trk_id) =
        make_synth_project("m8-audition-expr", Vec::new(), Vec::new(), Tick(960))?;
    let sr = project.sample_rate;
    let media = LoadedMediaBank::new(sr);
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, sr);
    assert!(!renderer.is_playing());

    // 暂停态踩下延音踏板并触发 A4，随后立即释放琴键。
    ctrl.audition_midi_cc(&trk_id, 64, 1.0)?;
    ctrl.audition_note(&trk_id, MidiPitch::A4, Velocity::new(0.85), true)?;
    let (attack_l, _) = render_frames(&mut renderer, 4_800);
    assert!(
        rms(&attack_l[1_000..4_800]) > 0.05,
        "暂停态试听音符必须发声"
    );

    ctrl.audition_note(&trk_id, MidiPitch::A4, Velocity::new(0.0), false)?;
    let (sustained_l, _) = render_frames(&mut renderer, 14_400);
    let sustained_rms = rms(&sustained_l[6_000..14_400]);
    assert!(
        sustained_rms > 0.05,
        "暂停态 live CC 64 = 1.0 应维持 NoteOff 后的声部，实测 RMS={sustained_rms:.5}"
    );
    let unbent_hz = estimate_zero_crossing_freq(&sustained_l[4_000..14_000], sr.as_f64());

    // 暂停态实时推高弯音轮 +1.0（验证便捷方法与 ControlMessage 路径均生效）。
    ctrl.audition_pitch_bend(&trk_id, 1.0)?;
    let (bent_l, _) = render_frames(&mut renderer, 12_000);
    let bent_hz = estimate_zero_crossing_freq(&bent_l[1_000..11_000], sr.as_f64());
    let expected_ratio = 2.0_f64.powf(2.0 / 12.0);
    let ratio = bent_hz / unbent_hz.max(1.0);
    assert!(
        (ratio - expected_ratio).abs() < 0.025,
        "暂停态 live PitchBend(+1.0) 频率比应接近 {expected_ratio:.4}，实测 {ratio:.4}（{unbent_hz:.1} -> {bent_hz:.1} Hz）"
    );

    // 经 ControlMessage 抬起延音踏板并回中弯音，声部应释放归零且走带始终停在 0 帧。
    ctrl.send(ControlMessage::AuditionMidiCc {
        track_id: trk_id.clone(),
        controller: 64,
        value: 0.0,
    })?;
    ctrl.send(ControlMessage::AuditionPitchBend {
        track_id: trk_id,
        value: 0.0,
    })?;
    let (release_l, _) = render_frames(&mut renderer, 9_600);
    assert!(
        peak_abs(&release_l[5_000..9_600]) < 1.0e-5,
        "暂停态抬起 CC 64 后声部应释放归零"
    );
    assert_eq!(renderer.transport_frame(), Frame::ZERO);
    assert!(!renderer.is_playing());
    Ok(())
}

#[test]
fn m8_1_scheduler_deterministic_ordering_and_clip_end_clipping() -> TestResult {
    // 构造同时落在 offset == 0 (帧 0) 与 offset == 25 (Tick 1) 的 NoteOff/CC/PitchBend/NoteOn，
    // 以及落在 clip.duration 边界上（应被过滤）的越界表情点。
    let n1 = Note::new(
        NoteId::new("nte-ord-1")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(1),
    );
    let n2 = Note::new(NoteId::new("nte-ord-2")?, MidiPitch::A4, Tick(1), Tick(1));
    let cc_events = vec![
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-o0-cc")?, Tick::ZERO, 64, 1.0),
        MidiExpressionPoint::pitch_bend(MidiExpressionId::new("mex-o1-pb")?, Tick(1), 0.5),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-o1-cc")?, Tick(1), 1, 0.75),
        MidiExpressionPoint::cc(MidiExpressionId::new("mex-oob")?, Tick(4), 64, 0.0),
    ];
    let (project, _) = make_synth_project("m8-order", vec![n1, n2], cc_events, Tick(4))?;
    let media = LoadedMediaBank::new(project.sample_rate);
    let mut session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let track = &mut session.tracks[0];
    // 越界表情点（ev.tick == clip.duration）不得被编入。
    assert_eq!(track.midi_expr_events.len(), 3);

    track.pending_all_notes_off = true;
    track.enqueue_audition_event_rt(NoteEvent::ControlChange {
        sample_offset: 0,
        controller: 7,
        value: 0.9,
    });

    let mut out = Vec::with_capacity(32);
    collect_track_notes(track, Frame::ZERO, 64, true, &mut out);

    // 验证完整确定性顺序：
    // offset 0: AllNotesOff -> CC(64) -> NoteOn(C4) -> Audition(CC 7)
    // offset 25: NoteOff(C4) -> PitchBend(0.5) -> CC(1, 0.75) -> NoteOn(A4)
    // offset 50: NoteOff(A4)
    assert_eq!(out.len(), 9);
    assert!(matches!(
        out[0],
        NoteEvent::AllNotesOff { sample_offset: 0 }
    ));
    assert!(matches!(
        out[1],
        NoteEvent::ControlChange {
            sample_offset: 0,
            controller: 64,
            ..
        }
    ));
    assert!(matches!(
        out[2],
        NoteEvent::NoteOn {
            sample_offset: 0,
            pitch: MidiPitch::C4,
            ..
        }
    ));
    assert!(matches!(
        out[3],
        NoteEvent::ControlChange {
            sample_offset: 0,
            controller: 7,
            ..
        }
    ));
    assert!(matches!(
        out[4],
        NoteEvent::NoteOff {
            sample_offset: 25,
            pitch: MidiPitch::C4,
            ..
        }
    ));
    assert!(matches!(
        out[5],
        NoteEvent::PitchBend {
            sample_offset: 25,
            ..
        }
    ));
    assert!(matches!(
        out[6],
        NoteEvent::ControlChange {
            sample_offset: 25,
            controller: 1,
            ..
        }
    ));
    assert!(matches!(
        out[7],
        NoteEvent::NoteOn {
            sample_offset: 25,
            pitch: MidiPitch::A4,
            ..
        }
    ));
    assert!(matches!(
        out[8],
        NoteEvent::NoteOff {
            sample_offset: 50,
            pitch: MidiPitch::A4,
            ..
        }
    ));
    Ok(())
}
