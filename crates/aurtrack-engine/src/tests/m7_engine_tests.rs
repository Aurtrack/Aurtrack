use std::f64::consts::TAU;

use aurtrack_core::{
    AutomationLaneId, AutomationPointId, BusId, ClipId, Frame, Gain, GroupId, MidiPitch, NodeId,
    NoteId, SampleRate, TICKS_PER_QUARTER, Tempo, TempoCurve, TempoEventId, Tick, TimeSigEventId,
    TimeSignature, TrackId, Velocity,
};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, Bus, Clip, ClipContent,
    DeviceSlot, FadeCurve, MixerChannel, Note, Project, SidechainSource, TempoEvent,
    TimeSignatureEvent, Track, TrackKind,
};
use aurtrack_graph::{PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_SYNTH_BASIC};

use super::{TestResult, assert_close, register_stereo_asset, render_frames};
use crate::{
    DEFAULT_METRONOME_GAIN, LoadedMediaBank, NoopDspBackendFactory, NoopPluginFactory,
    PreparedSession, StemKind, create_engine_pair, render_offline, render_stem_with_dsp_backend,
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
        Some(s) if count >= 2 && last > s => (count - 1) as f64 * sample_rate / (last - s),
        _ => 0.0,
    }
}

fn tone_magnitude(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in samples.iter().enumerate() {
        let angle = TAU * freq_hz * idx as f64 / sample_rate;
        let value = f64::from(sample);
        re += value * angle.cos();
        im += value * angle.sin();
    }
    re.hypot(im)
}

fn build_ramp_tempo_project(rate: SampleRate) -> Result<Project, Box<dyn std::error::Error>> {
    Ok(Project::new("m7-tempo-map")
        .with_sample_rate(rate)
        .with_tempo(Tempo::new(100.0)?)
        .with_time_signature(TimeSignature::new(4, 4)?)
        .with_tempo_event(
            TempoEvent::new(TempoEventId::new("tev-0")?, Tick::ZERO, Tempo::new(100.0)?)
                .with_curve(TempoCurve::Linear),
        )
        .with_tempo_event(
            TempoEvent::new(TempoEventId::new("tev-1")?, Tick(3_840), Tempo::new(200.0)?)
                .with_curve(TempoCurve::Step),
        )
        .with_time_sig_event(TimeSignatureEvent::new(
            TimeSigEventId::new("tsv-1")?,
            Tick(3_840),
            TimeSignature::new(3, 4)?,
        )))
}

#[test]
fn m7_1_reverse_and_repitch_clip_semantics() -> TestResult {
    // 1. 倒放斜坡信号（含非零 source_offset 切片原地倒放）。
    let mut proj_rev = Project::new("m7-reverse");
    let mut media_rev = LoadedMediaBank::new(proj_rev.sample_rate);
    let n = 1_000_usize;
    let ramp_l: Vec<f32> = (0..n).map(|i| i as f32 / (n - 1) as f32).collect();
    let ramp_r: Vec<f32> = (0..n).map(|i| -(i as f32) / (n - 1) as f32).collect();
    let ast_ramp = register_stereo_asset(
        &mut proj_rev,
        &mut media_rev,
        "ast-ramp",
        ramp_l.clone(),
        ramp_r.clone(),
    )?;

    // 120 BPM / 48 kHz 下 1 Tick = 25 帧；Tick(40) = 1000 帧，Tick(20) = 500 帧。
    let rev_full = Clip::new(
        ClipId::new("clp-rev-full")?,
        "RevFull",
        Tick::ZERO,
        Tick(40),
        ClipContent::audio(ast_ramp.clone()).with_reversed(true),
    );
    let rev_slice = Clip::new(
        ClipId::new("clp-rev-slice")?,
        "RevSlice",
        Tick(48),
        Tick(20),
        ClipContent::audio(ast_ramp)
            .with_source_offset_frames(200)
            .with_reversed(true)
            .with_gain(Gain::new(0.5)),
    )
    .with_fades(0, 0, FadeCurve::Linear, FadeCurve::Linear);
    proj_rev = proj_rev.with_track(
        Track::new(TrackId::new("trk-rev")?, "Rev", TrackKind::Audio)
            .with_clip(rev_full)
            .with_clip(rev_slice),
    );

    let out_rev = render_offline(
        &proj_rev,
        &media_rev,
        &NoopPluginFactory,
        Frame::ZERO,
        2_000,
    )?;
    assert_close(out_rev.left[0], ramp_l[999], 1e-5, "全段倒放首样本 L");
    assert_close(out_rev.right[0], ramp_r[999], 1e-5, "全段倒放首样本 R");
    assert_close(out_rev.left[999], ramp_l[0], 1e-5, "全段倒放末样本 L");
    assert_close(out_rev.right[999], ramp_r[0], 1e-5, "全段倒放末样本 R");
    assert_close(
        out_rev.left[1_200],
        ramp_l[699] * 0.5,
        1e-5,
        "裁剪切片倒放首样本",
    );
    assert_close(
        out_rev.left[1_699],
        ramp_l[200] * 0.5,
        1e-5,
        "裁剪切片倒放末样本",
    );
    assert_close(out_rev.left[1_700], 0.0, 1e-6, "裁剪切片倒放越界后必须静音");

    // 2. playback_rate = 2.0 (preserve_pitch = false) 令播放时长减半且后半段静音。
    let mut proj_fast = Project::new("m7-repitch-2x");
    let mut media_fast = LoadedMediaBank::new(proj_fast.sample_rate);
    let ast_dc = register_stereo_asset(
        &mut proj_fast,
        &mut media_fast,
        "ast-dc-1000",
        vec![0.6_f32; 1_000],
        vec![-0.4_f32; 1_000],
    )?;
    let fast_clip = Clip::new(
        ClipId::new("clp-fast")?,
        "Fast2x",
        Tick::ZERO,
        Tick(40),
        ClipContent::audio(ast_dc)
            .with_playback_rate(2.0)
            .with_preserve_pitch(false),
    );
    proj_fast = proj_fast.with_track(
        Track::new(TrackId::new("trk-fast")?, "Fast", TrackKind::Audio).with_clip(fast_clip),
    );
    let out_fast = render_offline(
        &proj_fast,
        &media_fast,
        &NoopPluginFactory,
        Frame::ZERO,
        1_024,
    )?;
    assert_close(out_fast.left[0], 0.6, 1e-5, "2x 变速首帧");
    assert_close(out_fast.left[499], 0.6, 1e-5, "2x 变速半长末帧");
    assert_close(out_fast.right[499], -0.4, 1e-5, "2x 变速半长末帧 R");
    assert_close(
        peak_abs(&out_fast.left[500..1_000]),
        0.0,
        1e-6,
        "2x 变速后半段必须静音",
    );
    Ok(())
}

#[test]
fn m7_1_wsola_preserve_pitch_octave_and_rt_offline_parity() -> TestResult {
    let mut proj = Project::new("m7-wsola-oct");
    let mut media = LoadedMediaBank::new(proj.sample_rate);
    let sr = proj.sample_rate.as_f64();
    let sine_len = 24_000_usize; // 0.5 秒 = Tick(960)
    let sine_l: Vec<f32> = (0..sine_len)
        .map(|i| (0.7 * (TAU * 440.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let sine_r: Vec<f32> = (0..sine_len)
        .map(|i| (0.5 * (TAU * 440.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let ast_sine = register_stereo_asset(&mut proj, &mut media, "ast-sine440", sine_l, sine_r)?;

    // 放两个同参数片段验证编译期 WSOLA 缓存复用（第二个倒放验证保调+倒放共享缓存）。
    let c1 = Clip::new(
        ClipId::new("clp-oct1")?,
        "OctUp",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER),
        ClipContent::audio(ast_sine.clone())
            .with_pitch_semitones(12.0)
            .with_preserve_pitch(true),
    );
    let c2 = Clip::new(
        ClipId::new("clp-oct2")?,
        "OctUpRev",
        Tick(TICKS_PER_QUARTER),
        Tick(TICKS_PER_QUARTER),
        ClipContent::audio(ast_sine)
            .with_pitch_semitones(12.0)
            .with_preserve_pitch(true)
            .with_reversed(true),
    );
    proj = proj.with_track(
        Track::new(TrackId::new("trk-wsola")?, "Wsola", TrackKind::Audio)
            .with_clip(c1)
            .with_clip(c2),
    );

    let total = 26_000_usize;
    let offline = render_offline(&proj, &media, &NoopPluginFactory, Frame::ZERO, total as u64)?;
    let session = PreparedSession::compile(&proj, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, proj.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, total);

    for i in 0..total {
        assert_eq!(rt_l[i].to_bits(), offline.left[i].to_bits());
        assert_eq!(rt_r[i].to_bits(), offline.right[i].to_bits());
    }
    let freq = estimate_zero_crossing_freq(&offline.left[..sine_len], sr);
    assert!(
        (freq - 880.0).abs() / 880.0 < 0.04,
        "preserve_pitch +12 半音频率应接近 880 Hz，实测 {freq:.1} Hz"
    );
    assert!(
        rms(&offline.left[20_000..23_500]) > 0.2,
        "preserve_pitch 移调后片段时长必须保持 24000 帧不变"
    );
    Ok(())
}

#[test]
fn m7_2_sidechain_track_dag_reverse_order_stem_and_parity() -> TestResult {
    let mut project = Project::new("m7-sidechain-dag");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let sr = project.sample_rate.as_f64();
    let pad_amp = 10.0_f64.powf(-6.0 / 20.0);

    let pad_l: Vec<f32> = (0..48_000)
        .map(|i| (pad_amp * (TAU * 220.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let pad_r: Vec<f32> = (0..48_000)
        .map(|i| (pad_amp * (TAU * 330.0 * i as f64 / sr).cos()) as f32)
        .collect();
    let ast_pad = register_stereo_asset(&mut project, &mut media, "ast-pad", pad_l, pad_r)?;
    let kick = vec![1.0_f32; 9_600];
    let ast_kick = register_stereo_asset(&mut project, &mut media, "ast-kick", kick.clone(), kick)?;

    let trk_a_id = TrackId::new("trk-kick-src")?;
    let trk_b_id = TrackId::new("trk-pad-dst")?;

    // 刻意先声明消费者 Track B，再声明侧链源 Track A，验证统一 DAG 拓扑序先执行 A 后执行 B。
    let trk_b = Track::new(trk_b_id.clone(), "PadConsumer", TrackKind::Audio)
        .with_device(
            DeviceSlot::node_group(
                NodeId::new("nde-sc-trk")?,
                GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?,
            )
            .with_node_param("threshold_db", -24.0)
            .with_node_param("ratio", 8.0)
            .with_node_param("attack_ms", 2.0)
            .with_node_param("release_ms", 40.0)
            .with_sidechain_source(Some(SidechainSource::track(trk_a_id.clone(), true))),
        )
        .with_clip(Clip::new_audio(
            ClipId::new("clp-pad")?,
            "Pad",
            Tick::ZERO,
            Tick(1_920),
            ast_pad,
        ));

    // Track A 静音且推子归零（幽灵底鼓）：主输出无底鼓串音，但推子前侧链抽头仍强烈闪避 Track B。
    let trk_a = Track::new(trk_a_id.clone(), "GhostKick", TrackKind::Audio)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.0))
                .with_muted(true),
        )
        .with_clip(Clip::new_audio(
            ClipId::new("clp-kick")?,
            "Kick",
            Tick::ZERO,
            Tick(384),
            ast_kick,
        ));
    project = project.with_track(trk_b).with_track(trk_a);

    let total = 32_000_usize;
    let offline = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, total);
    for i in 0..total {
        assert_eq!(rt_l[i].to_bits(), offline.left[i].to_bits());
        assert_eq!(rt_r[i].to_bits(), offline.right[i].to_bits());
    }

    let ducked_rms = rms(&offline.left[4_000..9_000]);
    let released_rms = rms(&offline.left[24_000..30_000]);
    let duck_db = 20.0 * (released_rms / ducked_rms.max(1e-9)).log10();
    assert!(
        duck_db > 6.0,
        "Track B 排在 Track A 之前仍应被侧链闪避 > 6 dB，实测 {duck_db:.2} dB"
    );

    // 当 Track A 未静音直出主总线时，导出 Track B 分轨仍精确保留闪避且零底鼓串音。
    let mut stem_proj = project.clone();
    if let Some(kick_trk) = stem_proj.find_track_mut(&trk_a_id) {
        kick_trk.mixer = MixerChannel::new().with_gain(Gain::UNITY);
    }
    let stem_b = render_stem_with_dsp_backend(
        &stem_proj,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Track(trk_b_id),
        false,
        Frame::ZERO,
        total as u64,
    )?;
    for i in 0..total {
        assert_eq!(stem_b.left[i].to_bits(), offline.left[i].to_bits());
    }
    Ok(())
}

#[test]
fn m7_2_sidechain_bus_and_master_devices_with_parity() -> TestResult {
    let mut project = Project::new("m7-bus-master-sc");
    let mut media = LoadedMediaBank::new(project.sample_rate);
    let sr = project.sample_rate.as_f64();
    let pad_amp = 10.0_f64.powf(-6.0 / 20.0);

    let pad_wave: Vec<f32> = (0..32_000)
        .map(|i| (pad_amp * (TAU * 220.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let ast_pad = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-pad2",
        pad_wave.clone(),
        pad_wave,
    )?;
    let ast_key = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-key2",
        vec![1.0_f32; 9_600],
        vec![1.0_f32; 9_600],
    )?;

    let bus_sink_id = BusId::new("bus-sink")?;
    let bus_pad_id = BusId::new("bus-pad")?;
    let bus_key_id = BusId::new("bus-key")?;
    let key_trk_id = TrackId::new("trk-key2")?;

    // 逆序声明总线：sink(0) -> pad(1) -> key(2)，key 总线输出至静音 sink（不串音到主总线，但推子后抽头满电平）。
    let bus_sink =
        Bus::new(bus_sink_id.clone(), "KeySink").with_mixer(MixerChannel::new().with_muted(true));
    let bus_pad = Bus::new(bus_pad_id.clone(), "PadBus").with_device(
        DeviceSlot::node_group(
            NodeId::new("nde-bus-sc")?,
            GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?,
        )
        .with_node_param("threshold_db", -24.0)
        .with_node_param("ratio", 6.0)
        .with_node_param("attack_ms", 2.0)
        .with_node_param("release_ms", 35.0)
        .with_sidechain_source(Some(SidechainSource::track(key_trk_id.clone(), true))),
    );
    let bus_key = Bus::new(bus_key_id.clone(), "KeyBus").with_output_bus(bus_sink_id);
    let trk_pad = Track::new(TrackId::new("trk-pad2")?, "Pad2", TrackKind::Audio)
        .with_output_bus(bus_pad_id)
        .with_clip(Clip::new_audio(
            ClipId::new("clp-p2")?,
            "P2",
            Tick::ZERO,
            Tick(1_920),
            ast_pad,
        ));
    let trk_key = Track::new(key_trk_id, "Key2", TrackKind::Audio)
        .with_output_bus(bus_key_id.clone())
        .with_clip(Clip::new_audio(
            ClipId::new("clp-k2")?,
            "K2",
            Tick::ZERO,
            Tick(384),
            ast_key,
        ));

    project = project
        .with_bus(bus_sink)
        .with_bus(bus_pad)
        .with_bus(bus_key)
        .with_track(trk_pad)
        .with_track(trk_key)
        .with_master_device(
            DeviceSlot::node_group(
                NodeId::new("nde-master-sc")?,
                GroupId::new(PRESET_FX_SIDECHAIN_COMPRESSOR)?,
            )
            .with_node_param("threshold_db", -24.0)
            .with_node_param("ratio", 6.0)
            .with_node_param("attack_ms", 2.0)
            .with_node_param("release_ms", 35.0)
            .with_sidechain_source(Some(SidechainSource::bus(bus_key_id))),
        );

    let total = 28_000_usize;
    let offline = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        total as u64,
    )?;
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let (mut ctrl, mut renderer) = create_engine_pair(session, project.sample_rate);
    ctrl.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, total);
    for i in 0..total {
        assert_eq!(rt_l[i].to_bits(), offline.left[i].to_bits());
        assert_eq!(rt_r[i].to_bits(), offline.right[i].to_bits());
    }

    let ducked = rms(&offline.left[4_000..9_000]);
    let after = rms(&offline.left[22_000..27_000]);
    let duck_db = 20.0 * (after / ducked.max(1e-9)).log10();
    assert!(
        duck_db > 6.0,
        "Bus + Master 串联侧链应产生 > 6 dB 闪避，实测 {duck_db:.2} dB"
    );
    Ok(())
}

#[test]
fn m7_3_tempo_ramp_and_time_sig_metronome_downbeats() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let project = build_ramp_tempo_project(rate)?;
    let media = LoadedMediaBank::new(rate);
    let session = PreparedSession::compile(&project, &media, &NoopPluginFactory)?;
    let map = session.tempo_map().clone();

    let bar2_frame = map.tick_to_frame(Tick(3_840)).as_i64() as usize;
    let beat2_2_frame = map.tick_to_frame(Tick(4_800)).as_i64() as usize;
    let beat2_3_frame = map.tick_to_frame(Tick(5_760)).as_i64() as usize;
    let bar3_frame = map.tick_to_frame(Tick(6_720)).as_i64() as usize;
    let expected_bar2 = (115_200.0_f64 * 2.0_f64.ln()).round() as usize;
    assert_eq!(bar2_frame, expected_bar2);
    assert_eq!(beat2_2_frame - bar2_frame, 14_400);
    assert_eq!(bar3_frame - bar2_frame, 43_200);

    // 离线渲染空工程绝不泄露节拍器滴答音。
    let render_total = bar3_frame + 2_000;
    let offline_empty = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        render_total as u64,
    )?;
    assert_eq!(peak_abs(&offline_empty.left).to_bits(), 0.0_f32.to_bits());

    let (mut ctrl, mut renderer) = create_engine_pair(session, rate);
    ctrl.set_metronome(true, DEFAULT_METRONOME_GAIN)?;
    ctrl.play()?;
    let (metro_l, _) = render_frames(&mut renderer, render_total);

    let sr = rate.as_f64();
    for (label, f) in [
        ("Bar 2 首拍 (3/4)", bar2_frame),
        ("Bar 3 首拍 (3/4)", bar3_frame),
    ] {
        let s = &metro_l[f..f + 1_152];
        assert!(
            tone_magnitude(s, 1_200.0, sr) > tone_magnitude(s, 800.0, sr) * 5.0,
            "{label} ({f}) 应为 1200 Hz 强拍"
        );
    }
    for (label, f) in [
        ("Bar 2 第 2 拍", beat2_2_frame),
        ("Bar 2 第 3 拍", beat2_3_frame),
    ] {
        let s = &metro_l[f..f + 1_152];
        assert!(
            tone_magnitude(s, 800.0, sr) > tone_magnitude(s, 1_200.0, sr) * 5.0,
            "{label} ({f}) 应为 800 Hz 弱拍"
        );
    }
    Ok(())
}

#[test]
fn m7_3_tempo_map_schedules_notes_automation_and_reprepares_sample_rate() -> TestResult {
    let rate = SampleRate::new(48_000)?;
    let mut project = build_ramp_tempo_project(rate)?;
    let map = project.compile_tempo_map();
    let note_tick = Tick(1_920);
    let note_frame = map.tick_to_frame(note_tick).as_i64() as usize;
    let bar2_frame = map.tick_to_frame(Tick(3_840)).as_i64() as usize;

    let synth_trk_id = TrackId::new("trk-synth-tm")?;
    let note = Note::new(NoteId::new("nte-tm")?, MidiPitch::C4, note_tick, Tick(960))
        .with_velocity(Velocity::new(0.9));
    let synth_trk = Track::new(synth_trk_id.clone(), "SynthTM", TrackKind::Midi)
        .with_device(
            DeviceSlot::node_group(
                NodeId::new("nde-syn-tm")?,
                GroupId::new(PRESET_SYNTH_BASIC)?,
            )
            .with_node_param("attack", 0.001)
            .with_node_param("release", 0.01),
        )
        .with_clip(Clip::new_midi(
            ClipId::new("clp-tm")?,
            "Notes",
            Tick::ZERO,
            Tick(6_720),
            vec![note],
        ));
    let mute_lane = AutomationLane::new(
        AutomationLaneId::new("aml-tm-mute")?,
        AutomationTarget::TrackMute {
            track_id: synth_trk_id,
        },
    )
    .with_points(vec![
        AutomationPoint::new(AutomationPointId::new("apt-tm0")?, Tick::ZERO, 0.0)
            .with_curve(AutomationCurve::Step),
        AutomationPoint::new(AutomationPointId::new("apt-tm1")?, Tick(3_840), 1.0)
            .with_curve(AutomationCurve::Step),
    ]);
    project = project
        .with_track(synth_trk)
        .with_automation_lane(mute_lane);

    let media = LoadedMediaBank::new(rate);
    let note_off = render_offline(
        &project,
        &media,
        &NoopPluginFactory,
        Frame::ZERO,
        (bar2_frame + 512) as u64,
    )?;
    assert_eq!(
        peak_abs(&note_off.left[..note_frame]).to_bits(),
        0.0_f32.to_bits()
    );
    assert!(peak_abs(&note_off.left[note_frame..note_frame + 256]) > 0.05);
    assert_eq!(
        peak_abs(&note_off.left[bar2_frame + 64..bar2_frame + 512]).to_bits(),
        0.0_f32.to_bits()
    );

    // 验证 reprepare_for_sample_rate 在采样率变化时同步重编译 TempoMap 与循环帧边界。
    let loop_proj = Project::new("m7-reprepare-sr")
        .with_sample_rate(rate)
        .with_tempo(Tempo::new(120.0)?)
        .with_loop_range(true, Tick::ZERO, Tick(960));
    let sess_48k = PreparedSession::compile(&loop_proj, &media, &NoopPluginFactory)?;
    assert_eq!(sess_48k.loop_end(), Frame(24_000));
    let (_c44, rend_44k) = create_engine_pair(sess_48k, SampleRate::new(44_100)?);
    assert_eq!(rend_44k.loop_end(), Frame(22_050));
    Ok(())
}
