use aurtrack_core::{AudioAnalysis, DEFAULT_BLOCK_SIZE, Frame, SampleRate, StereoSliceMut};
use aurtrack_doc::Project;

use crate::{
    EngineError, LoadedMediaBank, PluginFactory, PreparedSession, analyze_audio, create_engine_pair,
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
    if start < Frame::ZERO {
        return Err(EngineError::InvalidConfig(format!(
            "离线渲染起始帧不能为负数：{}",
            start.as_i64()
        )));
    }
    let frame_count = usize::try_from(total_frames)
        .map_err(|_| EngineError::Render("离线渲染总帧数超出平台内存索引上限".to_owned()))?;

    let session = PreparedSession::compile(project, media, plugins)?;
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
