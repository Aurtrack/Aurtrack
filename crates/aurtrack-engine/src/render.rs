use aurtrack_core::{
    AudioAnalysis, DEFAULT_BLOCK_SIZE, Frame, ProcessContext, SampleRate, StereoSliceMut, TrackId,
};
use aurtrack_doc::{Project, TrackKind};

use crate::mixer::sanitize_sample;
use crate::renderer::{ScratchBuffers, collect_track_notes, mix_audio_clips, run_device_chain};
use crate::session::compile_isolated_track;
use crate::{
    DspBackendFactory, EngineError, LoadedMediaBank, NoopDspBackendFactory, PluginFactory,
    PreparedSession, analyze_audio, create_engine_pair,
};

pub use crate::stem_render::{
    NormalizeMode, StemKind, WavBitDepth, apply_normalization, render_stem_with_dsp_backend,
};

/// 离线渲染产物：包含完整立体声 `f32` 波形缓冲及同步生成的客观音频分析摘要。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedAudio {
    pub sample_rate: SampleRate,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub analysis: AudioAnalysis,
}

impl RenderedAudio {
    /// 返回渲染产出的音频总帧数。
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }
}

/// 以与实时播放完全一致的 64 帧 `EngineRenderer::process_block` 管线执行离线渲染并生成音频体检。
///
/// 离线渲染与实时引擎共用同一套会话编译、循环切分、PDC 延迟对齐与块执行路径，
/// 保障两者逐样本完全一致（bit-exact）。
pub fn render_offline(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    start: Frame,
    total_frames: u64,
) -> Result<RenderedAudio, EngineError> {
    render_offline_with_dsp_backend(
        project,
        media,
        plugins,
        &NoopDspBackendFactory,
        start,
        total_frames,
    )
}

/// 使用指定 DSP 子块后端工厂执行离线渲染，确保与采用同一后端的实时播放逐位一致。
pub fn render_offline_with_dsp_backend(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    dsp_backend: &dyn DspBackendFactory,
    start: Frame,
    total_frames: u64,
) -> Result<RenderedAudio, EngineError> {
    if start < Frame::ZERO {
        return Err(EngineError::InvalidConfig(format!(
            "离线渲染起始帧不能为负数：{}",
            start.as_i64()
        )));
    }
    let frame_count = usize::try_from(total_frames)
        .map_err(|_| EngineError::Render("离线渲染总帧数超出平台内存索引上限".to_owned()))?;

    let session = PreparedSession::compile_with_dsp_backend(project, media, plugins, dsp_backend)?;
    let sample_rate = session.sample_rate();
    let (mut control, mut renderer) = create_engine_pair(session, sample_rate);

    if start != Frame::ZERO {
        control.seek(start)?;
    }
    control.play()?;

    let mut left = vec![0.0_f32; frame_count];
    let mut right = vec![0.0_f32; frame_count];

    let mut offset = 0_usize;
    while offset < frame_count {
        let chunk_end = (offset + DEFAULT_BLOCK_SIZE).min(frame_count);
        let slice =
            StereoSliceMut::new(&mut left[offset..chunk_end], &mut right[offset..chunk_end])?;
        renderer.process_block(slice);
        offset = chunk_end;
    }

    let analysis = analyze_audio(sample_rate, &left, &right);
    Ok(RenderedAudio {
        sample_rate,
        left,
        right,
        analysis,
    })
}

/// 隔离预渲染单条轨道的推子前立体声输出（忽略 `track.freeze`、混音台、发送、总线、循环与其他轨道）。
///
/// 仅编译该轨自身片段、设备链及作用于该轨设备的 `DeviceParam` 自动化，并在头部额外渲染并裁去
/// 活跃设备链总延迟 `chain_latency`，使返回的 `total_frames` 帧与 `start` 零样本相位对齐。
pub fn render_track_pre_fader(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    track_id: &TrackId,
    start: Frame,
    total_frames: u64,
) -> Result<RenderedAudio, EngineError> {
    render_track_pre_fader_with_dsp_backend(
        project,
        media,
        plugins,
        &NoopDspBackendFactory,
        track_id,
        start,
        total_frames,
    )
}

/// 使用指定 DSP 子块后端工厂隔离预渲染单条轨道的推子前立体声输出（供冻结与实时保持一致）。
pub fn render_track_pre_fader_with_dsp_backend(
    project: &Project,
    media: &LoadedMediaBank,
    plugins: &dyn PluginFactory,
    dsp_backend: &dyn DspBackendFactory,
    track_id: &TrackId,
    start: Frame,
    total_frames: u64,
) -> Result<RenderedAudio, EngineError> {
    if start < Frame::ZERO {
        return Err(EngineError::InvalidConfig(format!(
            "单轨预渲染起始帧不能为负数：{}",
            start.as_i64()
        )));
    }
    let out_frames = usize::try_from(total_frames)
        .map_err(|_| EngineError::Render("单轨预渲染总帧数超出平台内存索引上限".to_owned()))?;

    let (mut track, chain_latency, tempo_map) =
        compile_isolated_track(project, media, plugins, dsp_backend, track_id)?;
    let sample_rate = project.sample_rate;
    let latency = u64::from(chain_latency);
    let render_len = total_frames
        .checked_add(latency)
        .ok_or_else(|| EngineError::Render("单轨预渲染含延迟补偿的总帧数溢出".to_owned()))?;

    let mut left = vec![0.0_f32; out_frames];
    let mut right = vec![0.0_f32; out_frames];
    if out_frames == 0 {
        let analysis = analyze_audio(sample_rate, &left, &right);
        return Ok(RenderedAudio {
            sample_rate,
            left,
            right,
            analysis,
        });
    }

    let mut scratch = ScratchBuffers::allocate();
    let mut rendered = 0_u64;
    let mut cursor = start;

    while rendered < render_len {
        let seg_len = (render_len - rendered).min(DEFAULT_BLOCK_SIZE as u64) as usize;
        let _ = scratch.work_a.set_frames(seg_len);
        let _ = scratch.work_b.set_frames(seg_len);
        scratch.work_a.clear();

        if track.kind == TrackKind::Audio {
            let mut work_a_slice = scratch.work_a.as_slice_mut();
            let (dst_l, dst_r) = work_a_slice.channels_mut();
            mix_audio_clips(&track.audio_clips, cursor, seg_len, dst_l, dst_r);
        }

        collect_track_notes(&mut track, cursor, seg_len, true, &mut scratch.track_notes);

        let live_tempo = tempo_map.bpm_at_frame(cursor);
        let ctx = ProcessContext::new(sample_rate, seg_len, cursor, live_tempo, true);
        let a_is_current = run_device_chain(
            &mut track.devices,
            &ctx,
            &scratch.track_notes,
            &[],
            &mut scratch.work_a,
            &mut scratch.work_b,
            &mut scratch.scratch_sidechain,
            &mut scratch.device_events,
        );
        let post_fx = if a_is_current {
            &scratch.work_a
        } else {
            &scratch.work_b
        };

        let seg_end = rendered + seg_len as u64;
        if seg_end > latency {
            let skip = latency.saturating_sub(rendered) as usize;
            let dst_start = (rendered + skip as u64 - latency) as usize;
            let src_l = post_fx.left();
            let src_r = post_fx.right();
            for i in skip..seg_len {
                let dst_idx = dst_start + (i - skip);
                left[dst_idx] = sanitize_sample(src_l[i]);
                right[dst_idx] = sanitize_sample(src_r[i]);
            }
        }

        rendered = seg_end;
        cursor = cursor.saturating_add(Frame(seg_len as i64));
    }

    let analysis = analyze_audio(sample_rate, &left, &right);
    Ok(RenderedAudio {
        sample_rate,
        left,
        right,
        analysis,
    })
}
