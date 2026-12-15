mod automation_tests;
mod metronome_tests;
mod mixer_pdc_tests;
mod transport_analysis_tests;

use aurtrack_core::{
    AssetId, BlockProcessor, CoreError, DEFAULT_BLOCK_SIZE, EventBuffer, Latency,
    ParameterDescriptor, ProcessContext, SampleRate, StereoSlice, StereoSliceMut, Tick, TrackId,
};
use aurtrack_doc::{Clip, ClipContent, MediaAsset, Project, Track, TrackKind};
use aurtrack_media::hash_bytes;

use crate::{EngineRenderer, LoadedMediaBank, PluginFactory};

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;

/// 将渲染器连续推进指定帧数（按 `DEFAULT_BLOCK_SIZE` 切块），返回完整立体声结果。
pub(super) fn render_frames(
    renderer: &mut EngineRenderer,
    total_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    let mut pos = 0_usize;
    while pos < total_frames {
        let end = (pos + DEFAULT_BLOCK_SIZE).min(total_frames);
        if let Ok(slice) = StereoSliceMut::new(&mut left[pos..end], &mut right[pos..end]) {
            renderer.process_block(slice);
        }
        pos = end;
    }
    (left, right)
}

/// 生成常量立体声波形并同时登记到工程与媒体仓库，便于精确验证混音、声像与延迟对齐。
pub(super) fn register_stereo_asset(
    project: &mut Project,
    media: &mut LoadedMediaBank,
    asset_id: &str,
    left: Vec<f32>,
    right: Vec<f32>,
) -> Result<AssetId, Box<dyn std::error::Error>> {
    let id = AssetId::new(asset_id)?;
    let frames = left.len() as u64;
    let hash = hash_bytes(asset_id.as_bytes()).as_str().to_owned();
    let meta = MediaAsset::new(
        id.clone(),
        asset_id,
        format!("media/{asset_id}.wav"),
        hash,
        project.sample_rate,
        frames,
        2,
    );
    project.assets.insert(id.clone(), meta);
    media.insert_stereo(id.clone(), project.sample_rate, left, right)?;
    Ok(id)
}

/// 构造单音频片段轨道辅助函数。
pub(super) fn make_audio_track(
    track_id: &str,
    clip_id: &str,
    asset_id: AssetId,
    start: Tick,
    duration: Tick,
) -> Result<Track, Box<dyn std::error::Error>> {
    let clip = Clip::new(
        aurtrack_core::ClipId::new(clip_id)?,
        clip_id,
        start,
        duration,
        ClipContent::audio(asset_id),
    );
    Ok(Track::new(TrackId::new(track_id)?, track_id, TrackKind::Audio).with_clip(clip))
}

/// 带固定采样延迟的确定性测试处理器（用于验证全图 PDC 精确对齐）。
pub(super) struct FixedLatencyProcessor {
    latency_frames: usize,
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    write_pos: usize,
    gain: f32,
    params: Vec<ParameterDescriptor>,
}

impl FixedLatencyProcessor {
    pub(super) fn new(latency_frames: usize, gain: f32) -> Self {
        Self {
            latency_frames,
            ring_l: vec![0.0; latency_frames],
            ring_r: vec![0.0; latency_frames],
            write_pos: 0,
            gain,
            params: vec![ParameterDescriptor::new(
                0,
                "gain",
                "测试增益",
                0.0,
                4.0,
                f64::from(gain),
                aurtrack_core::ParameterUnit::Generic,
            )],
        }
    }
}

impl BlockProcessor for FixedLatencyProcessor {
    fn prepare(
        &mut self,
        _sample_rate: SampleRate,
        _max_block_frames: usize,
    ) -> Result<(), CoreError> {
        self.reset();
        Ok(())
    }

    fn reset(&mut self) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        self.write_pos = 0;
    }

    fn latency(&self) -> Latency {
        Latency(self.latency_frames as u32)
    }

    fn parameters(&self) -> &[ParameterDescriptor] {
        &self.params
    }

    fn process(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        mut output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError> {
        for ev in events.params() {
            if ev.param_id == 0 && ev.value.is_finite() {
                self.gain = ev.value as f32;
            }
        }
        let frames = context.frames;
        let in_l = input.left();
        let in_r = input.right();
        let (out_l, out_r) = output.channels_mut();

        if self.latency_frames == 0 {
            for idx in 0..frames {
                out_l[idx] = in_l[idx] * self.gain;
                out_r[idx] = in_r[idx] * self.gain;
            }
            return Ok(());
        }

        for idx in 0..frames {
            out_l[idx] = self.ring_l[self.write_pos] * self.gain;
            out_r[idx] = self.ring_r[self.write_pos] * self.gain;
            self.ring_l[self.write_pos] = in_l[idx];
            self.ring_r[self.write_pos] = in_r[idx];
            self.write_pos += 1;
            if self.write_pos >= self.latency_frames {
                self.write_pos = 0;
            }
        }
        Ok(())
    }
}

/// 按插件 ID 解析固定延迟的测试用 `PluginFactory`（如 `"test.delay.4"` 表示 4 帧延迟）。
pub(super) struct TestLatencyPluginFactory;

impl PluginFactory for TestLatencyPluginFactory {
    fn load_clap(
        &self,
        _path: &str,
        plugin_id: &str,
        _state_base64: Option<&str>,
        _sample_rate: SampleRate,
        _max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError> {
        let frames = plugin_id
            .strip_prefix("test.delay.")
            .and_then(|num| num.parse::<usize>().ok())
            .ok_or_else(|| CoreError::Processor(format!("未知测试插件：{plugin_id}")))?;
        Ok(Box::new(FixedLatencyProcessor::new(frames, 1.0)))
    }
}

/// 验证浮点数值接近辅助函数，便于输出清晰中文诊断信息。
pub(super) fn assert_close(actual: f32, expected: f32, eps: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= eps,
        "{label}: 期望 {expected}，实际 {actual}（误差 {} > {eps}）",
        (actual - expected).abs()
    );
}
