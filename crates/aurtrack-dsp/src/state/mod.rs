mod dynamics_m9;
mod voices;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, ParameterDescriptor, SampleRate, safe_clamp_f64};

use crate::ir::{StateLayout, ValId};

pub(crate) use self::dynamics_m9::{BitcrushState, GateState, LimiterState};
pub(crate) use self::voices::VoiceAllocator;
pub use self::voices::{DEFAULT_POLYPHONY, MAX_POLYPHONY, MIN_POLYPHONY};

/// 最大立体声延迟缓冲时长（秒），对应 `delay.stereo` 端口上限 2000 ms。
const MAX_DELAY_SECONDS: usize = 2;
/// 延迟环形缓冲额外保护帧数，供分数插值安全读取。
const DELAY_GUARD_FRAMES: usize = 4;
/// 参数一阶平滑时间常数（秒）：5 ms 既足够跟手又可消除拉动拉链噪。
const PARAM_SMOOTH_SECONDS: f64 = 0.005;

/// 预分配的 64 帧 SSA 块求值缓冲（单声道/控制占 1 槽，立体声占 2 槽），音频线程零分配读写。
#[derive(Debug, Clone)]
pub struct EvalBuffers {
    slots: Vec<[f32; DEFAULT_BLOCK_SIZE]>,
    is_scalar: Vec<bool>,
}

impl EvalBuffers {
    pub(crate) fn allocate(total_slots: usize, num_values: usize) -> Self {
        Self {
            slots: vec![[0.0; DEFAULT_BLOCK_SIZE]; total_slots],
            is_scalar: vec![false; num_values],
        }
    }

    /// 返回当前预分配的 64 帧单通道缓冲槽总数。
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.fill(0.0);
        }
        self.is_scalar.fill(false);
    }

    #[inline]
    pub(crate) fn split_eval_view(
        &mut self,
        dst_offset: usize,
    ) -> (
        &[[f32; DEFAULT_BLOCK_SIZE]],
        &mut [[f32; DEFAULT_BLOCK_SIZE]],
        &[bool],
    ) {
        let (before, after) = self.slots.split_at_mut(dst_offset);
        (before, after, &self.is_scalar)
    }

    #[inline]
    pub(crate) fn mark_scalar(&mut self, val: ValId, scalar: bool) {
        self.is_scalar[val.index()] = scalar;
    }

    #[inline]
    pub(crate) fn is_scalar(&self, val: ValId) -> bool {
        self.is_scalar[val.index()]
    }

    #[inline]
    pub(crate) fn stereo_slot(
        &self,
        offset: usize,
    ) -> (&[f32; DEFAULT_BLOCK_SIZE], &[f32; DEFAULT_BLOCK_SIZE]) {
        (&self.slots[offset], &self.slots[offset + 1])
    }

    #[inline]
    pub(crate) fn value_count(&self) -> usize {
        self.is_scalar.len()
    }

    #[inline]
    pub(crate) fn raw_mut_ptrs(&mut self) -> (*mut f32, *mut u8) {
        (
            self.slots.as_mut_ptr().cast::<f32>(),
            self.is_scalar.as_mut_ptr().cast::<u8>(),
        )
    }
}

/// 单个可平滑参数的运行态。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SmoothedParam {
    pub(crate) current: f64,
    pub(crate) target: f64,
    pub(crate) min: f64,
    pub(crate) max: f64,
}

/// 预分配的每子块参数平滑曲线缓冲（多声部共享同一条参数轨迹，避免重复推进平滑器）。
#[derive(Debug, Clone)]
pub(crate) struct ParamBlockBuffers {
    params: Vec<SmoothedParam>,
    curves: Vec<[f32; DEFAULT_BLOCK_SIZE]>,
    is_scalar: Vec<bool>,
    smooth_alpha: f64,
    any_smoothing: bool,
}

impl ParamBlockBuffers {
    pub(crate) fn new(descriptors: &[ParameterDescriptor], sample_rate: SampleRate) -> Self {
        let params = descriptors
            .iter()
            .map(|desc| SmoothedParam {
                current: desc.default,
                target: desc.default,
                min: desc.min,
                max: desc.max,
            })
            .collect::<Vec<_>>();
        let count = params.len();
        Self {
            params,
            curves: vec![[0.0; DEFAULT_BLOCK_SIZE]; count],
            is_scalar: vec![true; count],
            smooth_alpha: compute_smooth_alpha(sample_rate),
            any_smoothing: false,
        }
    }

    pub(crate) fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.smooth_alpha = compute_smooth_alpha(sample_rate);
    }

    pub(crate) fn set_initial(&mut self, index: usize, value: f64) {
        if let Some(param) = self.params.get_mut(index) {
            let clamped = safe_clamp_f64(value, param.min, param.max);
            param.current = clamped;
            param.target = clamped;
        }
    }

    pub(crate) fn set_target_rt(&mut self, param_id: u32, value: f64) {
        if let Some(param) = self.params.get_mut(param_id as usize) {
            param.target = safe_clamp_f64(value, param.min, param.max);
        }
    }

    pub(crate) fn current_value(&self, param_id: u32) -> Option<f64> {
        self.params.get(param_id as usize).map(|p| p.target)
    }

    pub(crate) fn snap_all_to_target(&mut self) {
        for param in &mut self.params {
            param.current = param.target;
        }
        self.any_smoothing = false;
    }

    /// 推进当前子块内全部参数的一阶平滑器，并判定是否存在仍在变化的参数。
    pub(crate) fn prepare_subblock(&mut self, frames: usize) {
        let alpha = self.smooth_alpha;
        let mut moving = false;

        for (idx, param) in self.params.iter_mut().enumerate() {
            let eps = 1.0e-6 * param.target.abs().max(1.0);
            if (param.current - param.target).abs() <= eps {
                param.current = param.target;
                self.curves[idx][0] = param.current as f32;
                self.is_scalar[idx] = true;
            } else {
                let curve = &mut self.curves[idx];
                let mut cur = param.current;
                let target = param.target;
                for slot in curve.iter_mut().take(frames) {
                    cur += (target - cur) * alpha;
                    *slot = cur as f32;
                }
                if (cur - target).abs() <= eps {
                    cur = target;
                }
                param.current = cur;
                self.is_scalar[idx] = false;
                moving = true;
            }
        }
        self.any_smoothing = moving;
    }

    #[inline]
    pub(crate) const fn any_smoothing(&self) -> bool {
        self.any_smoothing
    }

    #[inline]
    pub(crate) fn curve(&self, param_id: u32) -> (&[f32; DEFAULT_BLOCK_SIZE], bool) {
        let idx = param_id as usize;
        (&self.curves[idx], self.is_scalar[idx])
    }

    #[inline]
    pub(crate) fn curves_ptr(&self) -> *const f32 {
        self.curves.as_ptr().cast::<f32>()
    }

    #[inline]
    pub(crate) fn is_scalar_ptr(&self) -> *const u8 {
        self.is_scalar.as_ptr().cast::<u8>()
    }
}

fn compute_smooth_alpha(sample_rate: SampleRate) -> f64 {
    let tau_frames = (PARAM_SMOOTH_SECONDS * sample_rate.as_f64()).max(1.0);
    1.0 - (-1.0 / tau_frames).exp()
}

/// 音调振荡器（`osc.sine` / `osc.saw` / `osc.square` / `osc.triangle`）相位状态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OscToneState {
    pub(crate) phase: f64,
}

/// 确定性白噪声 PRNG 状态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OscNoiseState {
    pub(crate) rng_state: u64,
    pub(crate) last_seed: i64,
    pub(crate) initialized: bool,
}

/// ADSR 包络阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AdsrStage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
    Finished,
}

/// ADSR 包络运行态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AdsrState {
    pub(crate) stage: AdsrStage,
    pub(crate) level: f32,
    pub(crate) prev_gate: bool,
}

/// 包络跟随器运行态（线性整流电平）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct EnvFollowerState {
    pub(crate) level: f64,
}

/// 二阶 RBJ 滤波器（Direct Form II Transposed）记忆与系数缓存。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BiquadState {
    pub(crate) z1: f64,
    pub(crate) z2: f64,
    pub(crate) last_cutoff: f32,
    pub(crate) last_q: f32,
    pub(crate) last_gain_db: f32,
    pub(crate) b0: f64,
    pub(crate) b1: f64,
    pub(crate) b2: f64,
    pub(crate) a1: f64,
    pub(crate) a2: f64,
    pub(crate) initialized: bool,
}

/// 立体声压缩器运行态（平滑后增益衰减量，单位 dB，非负，初始 `0.0` 表示无衰减）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CompressorState {
    pub(crate) env_db: f64,
}

/// 立体声环形延迟线状态（在 `prepare()` 按需预分配最多 2 秒容量）。
#[derive(Debug, Clone)]
pub(crate) struct DelayState {
    pub(crate) left: Vec<f32>,
    pub(crate) right: Vec<f32>,
    pub(crate) write_pos: usize,
}

impl DelayState {
    fn new(sample_rate: SampleRate) -> Self {
        let capacity = (sample_rate.as_u32() as usize)
            .saturating_mul(MAX_DELAY_SECONDS)
            .saturating_add(DELAY_GUARD_FRAMES);
        Self {
            left: vec![0.0; capacity],
            right: vec![0.0; capacity],
            write_pos: 0,
        }
    }

    fn reset(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.write_pos = 0;
    }
}

/// 采样回放器运行态。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SamplerState {
    pub(crate) playhead: f64,
    pub(crate) playing: bool,
    pub(crate) prev_gate: bool,
}

/// 单个效果器或单个复音声部的全套紧凑预分配 DSP 状态。
#[derive(Debug, Clone)]
pub(crate) struct InstanceState {
    pub(crate) osc_tones: Vec<OscToneState>,
    pub(crate) osc_noises: Vec<OscNoiseState>,
    pub(crate) adsrs: Vec<AdsrState>,
    pub(crate) env_followers: Vec<EnvFollowerState>,
    pub(crate) biquads: Vec<BiquadState>,
    pub(crate) compressors: Vec<CompressorState>,
    pub(crate) limiters: Vec<LimiterState>,
    pub(crate) gates: Vec<GateState>,
    pub(crate) bitcrushers: Vec<BitcrushState>,
    pub(crate) delays: Vec<DelayState>,
    pub(crate) samplers: Vec<SamplerState>,
}

impl InstanceState {
    pub(crate) fn allocate(layout: StateLayout, sample_rate: SampleRate) -> Self {
        Self {
            osc_tones: vec![OscToneState::default(); layout.osc_tones],
            osc_noises: vec![OscNoiseState::default(); layout.osc_noises],
            adsrs: vec![AdsrState::default(); layout.adsrs],
            env_followers: vec![EnvFollowerState::default(); layout.env_followers],
            biquads: vec![BiquadState::default(); layout.biquads],
            compressors: vec![CompressorState::default(); layout.compressors],
            limiters: vec![LimiterState::default(); layout.limiters],
            gates: vec![GateState::default(); layout.gates],
            bitcrushers: vec![BitcrushState::default(); layout.bitcrushers],
            delays: (0..layout.delays)
                .map(|_| DelayState::new(sample_rate))
                .collect(),
            samplers: vec![SamplerState::default(); layout.samplers],
        }
    }

    pub(crate) fn reset(&mut self) {
        self.osc_tones.fill(OscToneState::default());
        self.osc_noises.fill(OscNoiseState::default());
        self.adsrs.fill(AdsrState::default());
        self.env_followers.fill(EnvFollowerState::default());
        self.biquads.fill(BiquadState::default());
        self.compressors.fill(CompressorState::default());
        self.limiters.fill(LimiterState::default());
        self.gates.fill(GateState::default());
        self.bitcrushers.fill(BitcrushState::default());
        for delay in &mut self.delays {
            delay.reset();
        }
        self.samplers.fill(SamplerState::default());
    }

    pub(crate) fn all_adsrs_finished(&self) -> bool {
        !self.adsrs.is_empty()
            && self
                .adsrs
                .iter()
                .all(|adsr| matches!(adsr.stage, AdsrStage::Finished | AdsrStage::Idle))
    }
}
