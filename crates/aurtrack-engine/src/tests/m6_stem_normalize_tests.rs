use std::f64::consts::TAU;

use aurtrack_core::{BusId, Frame, Gain, GroupId, NodeId, SampleRate, Tick, TrackId};
use aurtrack_doc::{Bus, BusSend, DeviceSlot, MixerChannel, Project};
use aurtrack_graph::PRESET_FX_GAIN;

use super::{TestResult, assert_close, make_audio_track, register_stereo_asset};
use crate::{
    EngineError, LoadedMediaBank, NoopDspBackendFactory, NoopPluginFactory, NormalizeMode,
    StemKind, WavBitDepth, analyze_audio, apply_normalization, render_offline_with_dsp_backend,
    render_stem_with_dsp_backend,
};

#[test]
fn apply_normalization_handles_none_peak_silence_and_lufs_ceiling() -> TestResult {
    assert_eq!(WavBitDepth::default(), WavBitDepth::Int16);
    assert_eq!(NormalizeMode::default(), NormalizeMode::None);

    let rate = SampleRate::new(48_000)?;
    let frames = 48_000;

    // 1. None 模式原样保持。
    let mut none_l = vec![0.25_f32; 64];
    let mut none_r = vec![-0.1_f32; 64];
    let g_none = apply_normalization(rate, &mut none_l, &mut none_r, NormalizeMode::None);
    assert_close(g_none, 1.0, 1e-6, "None 模式增益");
    assert_close(none_l[0], 0.25, 1e-6, "None 模式样本不变");

    // 2. Peak 模式精确缩放至 -6.0 dBFS。
    let mut peak_l = vec![0.25_f32; 64];
    let mut peak_r = vec![0.125_f32; 64];
    let target_peak = 10.0_f32.powf(-6.0 / 20.0);
    let g_peak = apply_normalization(
        rate,
        &mut peak_l,
        &mut peak_r,
        NormalizeMode::Peak { target_dbfs: -6.0 },
    );
    assert_close(g_peak, target_peak / 0.25, 1e-5, "Peak 归一化增益");
    assert_close(peak_l[0], target_peak, 1e-5, "Peak 归一化后左声道峰值");
    assert_close(
        peak_r[0],
        target_peak * 0.5,
        1e-5,
        "Peak 归一化后右声道等比缩放",
    );

    // 3. 静音（极低噪底 <= 1e-5）不被放大。
    let mut sil_l = vec![1.0e-6_f32; frames];
    let mut sil_r = vec![-1.0e-6_f32; frames];
    let g_sil_peak = apply_normalization(
        rate,
        &mut sil_l,
        &mut sil_r,
        NormalizeMode::Peak { target_dbfs: -1.0 },
    );
    let g_sil_lufs = apply_normalization(
        rate,
        &mut sil_l,
        &mut sil_r,
        NormalizeMode::Lufs {
            target_lufs: -14.0,
            ceiling_dbfs: -1.0,
        },
    );
    assert_close(g_sil_peak, 1.0, 1e-6, "静音 Peak 归一化不放大");
    assert_close(g_sil_lufs, 1.0, 1e-6, "静音 LUFS 归一化不放大");
    assert_close(sil_l[0], 1.0e-6, 1e-8, "静音样本保持原样");

    // 4. LUFS 正常达标（低电平 1 kHz 正弦波提升至 -14.0 LUFS 且峰值未触天花板）。
    let sr = rate.as_f64();
    let mut sine_l: Vec<f32> = (0..frames)
        .map(|i| (0.05 * (TAU * 1_000.0 * i as f64 / sr).sin()) as f32)
        .collect();
    let mut sine_r = sine_l.clone();
    let g_lufs = apply_normalization(
        rate,
        &mut sine_l,
        &mut sine_r,
        NormalizeMode::Lufs {
            target_lufs: -14.0,
            ceiling_dbfs: -1.0,
        },
    );
    assert!(
        g_lufs > 1.0,
        "低电平信号应获得正向 LUFS 增益，实测 {g_lufs}"
    );
    let after_lufs = analyze_audio(rate, &sine_l, &sine_r);
    assert_close(after_lufs.integrated_lufs, -14.0, 0.2, "LUFS 归一化达标");
    assert!(
        after_lufs.peak_left <= 10.0_f32.powf(-1.0 / 20.0) + 1e-5,
        "LUFS 归一化后峰值不应超过 -1 dBFS 天花板"
    );

    // 5. 高峰值因数信号触发 ceiling_dbfs 硬保护，绝不削波。
    let mut crest_l: Vec<f32> = (0..frames)
        .map(|i| (0.04 * (TAU * 1_000.0 * i as f64 / sr).sin()) as f32)
        .collect();
    crest_l[1000] = 0.6;
    let mut crest_r = crest_l.clone();
    let ceiling_dbfs = -1.0;
    let ceiling_linear = 10.0_f32.powf(ceiling_dbfs as f32 / 20.0);
    let g_capped = apply_normalization(
        rate,
        &mut crest_l,
        &mut crest_r,
        NormalizeMode::Lufs {
            target_lufs: -3.0,
            ceiling_dbfs,
        },
    );
    assert!(g_capped > 1.0);
    let capped_peak = crest_l
        .iter()
        .chain(&crest_r)
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        capped_peak <= ceiling_linear + 1e-6,
        "峰值天花板保护失效：实测峰值 {capped_peak} > 上限 {ceiling_linear}"
    );
    Ok(())
}

fn build_stem_test_project()
-> Result<(Project, LoadedMediaBank, TrackId, BusId), Box<dyn std::error::Error>> {
    let mut project = Project::new("stem-isolation-test");
    let mut media = LoadedMediaBank::new(project.sample_rate);

    let ast1 = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-s1",
        vec![0.4; 256],
        vec![0.4; 256],
    )?;
    let ast2 = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-s2",
        vec![0.3; 256],
        vec![0.3; 256],
    )?;
    let ast3 = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-s3",
        vec![0.7; 256],
        vec![0.7; 256],
    )?;

    let sub_id = BusId::new("bus-sub")?;
    let parent_id = BusId::new("bus-parent")?;
    let reverb_id = BusId::new("bus-reverb")?;

    let sub_bus = Bus::new(sub_id.clone(), "Sub")
        .with_output_bus(parent_id.clone())
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)));
    let parent_bus = Bus::new(parent_id.clone(), "Parent")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)))
        .with_send(BusSend::new(reverb_id.clone(), Gain::new(0.4)));
    let reverb_bus = Bus::new(reverb_id.clone(), "Reverb");

    // Track 1 (0.4, fader 0.5) -> Sub (0.5) -> Parent (0.5)，同时发送到 Reverb。
    let trk1_id = TrackId::new("trk-1")?;
    let trk1 = make_audio_track("trk-1", "clp-1", ast1, Tick::ZERO, Tick(960))?
        .with_output_bus(sub_id)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.5)))
        .with_send(BusSend::new(reverb_id, Gain::new(0.25)));

    // Track 2 (0.3, fader 0.8) 主输出到 Master，仅通过推子后发送 (0.5) 馈入 Parent。
    let trk2 = make_audio_track("trk-2", "clp-2", ast2, Tick::ZERO, Tick(960))?
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.8)))
        .with_send(BusSend::new(parent_id.clone(), Gain::new(0.5)).with_pre_fader(false));

    // Track 3 (0.7) 直连 Master，与 Parent 完全无关。
    let trk3 = make_audio_track("trk-3", "clp-3", ast3, Tick::ZERO, Tick(960))?;

    project = project
        .with_bus(parent_bus)
        .with_bus(sub_bus)
        .with_bus(reverb_bus)
        .with_track(trk1)
        .with_track(trk2)
        .with_track(trk3)
        .with_master(MixerChannel::new().with_gain(Gain::new(0.5)))
        .with_master_device(
            DeviceSlot::node_group(NodeId::new("nde-m-gain")?, GroupId::new(PRESET_FX_GAIN)?)
                .with_node_param("gain", 0.5),
        );

    Ok((project, media, trk1_id, parent_id))
}

#[test]
fn render_stem_isolates_master_track_pre_post_fader_and_bus_ancestors() -> TestResult {
    let (project, media, trk1_id, parent_id) = build_stem_test_project()?;
    let frames = 128_u64;

    // 1. Master 分轨与完整离线渲染逐位一致。
    let full = render_offline_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        Frame::ZERO,
        frames,
    )?;
    let master_stem = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Master,
        false,
        Frame::ZERO,
        frames,
    )?;
    assert_eq!(master_stem.left, full.left);
    assert_eq!(master_stem.right, full.right);

    // 2. Track 1 推子前分轨：忽略轨推子 (0.5)、总线与主总线 -> 0.4。
    let trk1_pre = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Track(trk1_id.clone()),
        true,
        Frame::ZERO,
        frames,
    )?;
    assert_close(trk1_pre.left[0], 0.4, 1e-5, "Track 1 推子前分轨");

    // 3. Track 1 推子后分轨：应用轨推子 (0.5)，忽略总线与主总线 -> 0.2。
    let trk1_post = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Track(trk1_id),
        false,
        Frame::ZERO,
        frames,
    )?;
    assert_close(trk1_post.left[0], 0.2, 1e-5, "Track 1 推子后分轨");

    // 4. Parent 总线分轨（推子后）：
    //    Track 1 -> Sub -> Parent = 0.4 * 0.5 * 0.5 = 0.10
    //    Track 2 post-fader send -> Parent = 0.3 * 0.8 * 0.5 = 0.12（不含 Track 2 直连 Master 干声！）
    //    不含 Track 3 / Reverb / Master 推子与 Master 设备！
    //    Parent 输入合计 0.22，经 Parent 推子 0.5 -> 0.11。
    let parent_post = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Bus(parent_id.clone()),
        false,
        Frame::ZERO,
        frames,
    )?;
    assert_close(parent_post.left[0], 0.11, 1e-5, "Parent 总线推子后分轨 L");
    assert_close(parent_post.right[0], 0.11, 1e-5, "Parent 总线推子后分轨 R");

    // 5. Parent 总线分轨（推子前）：跳过 Parent 自身推子 -> 0.22。
    let parent_pre = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Bus(parent_id),
        true,
        Frame::ZERO,
        frames,
    )?;
    assert_close(parent_pre.left[0], 0.22, 1e-5, "Parent 总线推子前分轨 L");

    // 6. 不存在的轨道/总线返回明确配置错误。
    let missing_trk = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Track(TrackId::new("trk-none")?),
        false,
        Frame::ZERO,
        frames,
    );
    assert!(matches!(missing_trk, Err(EngineError::InvalidConfig(_))));

    let missing_bus = render_stem_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &NoopDspBackendFactory,
        &StemKind::Bus(BusId::new("bus-none")?),
        false,
        Frame::ZERO,
        frames,
    );
    assert!(matches!(missing_bus, Err(EngineError::InvalidConfig(_))));
    Ok(())
}
