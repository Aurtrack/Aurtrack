use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    CoreError, EventBuffer, Frame, Latency, SampleRate, StereoSlice, StereoSliceMut, Tempo,
};

/// 参数物理单位，供自动生成 UI 控件与 AI 内省使用。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParameterUnit {
    #[default]
    Generic,
    Decibels,
    Hertz,
    Seconds,
    Milliseconds,
    Percent,
    Semitones,
    Pan,
    Boolean,
    Integer,
}

/// 统一的参数元数据描述，供内置节点组与 CLAP 插件共用。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParameterDescriptor {
    pub id: u32,
    pub key: String,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub unit: ParameterUnit,
}

impl ParameterDescriptor {
    pub fn new(
        id: u32,
        key: impl Into<String>,
        name: impl Into<String>,
        min: f64,
        max: f64,
        default: f64,
        unit: ParameterUnit,
    ) -> Self {
        Self {
            id,
            key: key.into(),
            name: name.into(),
            min,
            max,
            default,
            unit,
        }
    }
}

/// 每次 `BlockProcessor::process` 调用的只读走带上下文。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessContext {
    pub sample_rate: SampleRate,
    pub frames: usize,
    pub transport_frame: Frame,
    pub tempo: Tempo,
    pub is_playing: bool,
}

impl ProcessContext {
    pub const fn new(
        sample_rate: SampleRate,
        frames: usize,
        transport_frame: Frame,
        tempo: Tempo,
        is_playing: bool,
    ) -> Self {
        Self {
            sample_rate,
            frames,
            transport_frame,
            tempo,
            is_playing,
        }
    }
}

/// 引擎内所有音频处理器（透明节点图编译产物、CLAP 效果器与乐器）的统一立体声块契约。
///
/// 实现者由音频线程独占调用 `process` 与 `reset`，禁止在其中分配、加锁或阻塞。
pub trait BlockProcessor: Send {
    fn prepare(
        &mut self,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<(), CoreError>;

    fn reset(&mut self);

    fn latency(&self) -> Latency {
        Latency::ZERO
    }

    fn parameters(&self) -> &[ParameterDescriptor] {
        &[]
    }

    fn process(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError>;

    /// 带可选外部侧链输入的立体声块处理入口；未重写时忽略侧链并委托给 `process`。
    fn process_with_sidechain(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        sidechain: Option<StereoSlice<'_>>,
        output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError> {
        let _ = sidechain;
        self.process(context, input, output, events)
    }

    /// 保存当前实时处理器状态（供 CLAP 插件工程持久化）。
    fn save_state(&mut self) -> Result<Option<Vec<u8>>, CoreError> {
        Ok(None)
    }

    /// 恢复处理器状态（在控制线程或停播准备阶段调用）。
    fn load_state(&mut self, _data: &[u8]) -> Result<(), CoreError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct GainCopyProcessor;

    impl BlockProcessor for GainCopyProcessor {
        fn prepare(&mut self, _sr: SampleRate, _max_frames: usize) -> Result<(), CoreError> {
            Ok(())
        }

        fn reset(&mut self) {}

        fn process(
            &mut self,
            _context: &ProcessContext,
            input: StereoSlice<'_>,
            mut output: StereoSliceMut<'_>,
            _events: &EventBuffer,
        ) -> Result<(), CoreError> {
            output.copy_from(input);
            Ok(())
        }
    }

    #[test]
    fn default_process_with_sidechain_delegates_to_process() -> Result<(), CoreError> {
        let mut proc = GainCopyProcessor;
        let ctx = ProcessContext::new(SampleRate::DEFAULT, 2, Frame::ZERO, Tempo::DEFAULT, true);
        let (in_l, in_r) = ([0.25_f32, -0.5], [0.75_f32, 0.125]);
        let (sc_l, sc_r) = ([1.0_f32, 1.0], [1.0_f32, 1.0]);
        let (mut out_l, mut out_r) = ([0.0_f32; 2], [0.0_f32; 2]);
        let events = EventBuffer::with_capacity(0, 0);
        proc.process_with_sidechain(
            &ctx,
            StereoSlice::new(&in_l, &in_r)?,
            Some(StereoSlice::new(&sc_l, &sc_r)?),
            StereoSliceMut::new(&mut out_l, &mut out_r)?,
            &events,
        )?;
        assert_eq!(out_l, in_l);
        assert_eq!(out_r, in_r);
        Ok(())
    }
}
