use std::f32::consts::SQRT_2;

use aurtrack_core::{Gain, Pan, SampleRate, safe_clamp_f32};
use aurtrack_doc::MixerChannel;

/// 混音台推子与声像的线性斜坡平滑时长（5 毫秒，兼顾无爆音与瞬态响应）。
const SMOOTH_TIME_SECONDS: f64 = 0.005;

/// 音频样本清洗：屏蔽非有限浮点数，防止 `NaN`/`Inf` 沿总线扩散。
#[inline]
pub(crate) fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// 单个浮点参数的固定步长线性平滑器：零堆分配，在有限步内精确抵达目标值。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SmoothedF32 {
    current: f32,
    target: f32,
    step: f32,
    remaining_steps: u32,
    ramp_steps: u32,
}

impl SmoothedF32 {
    pub(crate) fn new(initial: f32, sample_rate: SampleRate) -> Self {
        let clean = sanitize_sample(initial);
        let ramp_steps = compute_ramp_steps(sample_rate);
        Self {
            current: clean,
            target: clean,
            step: 0.0,
            remaining_steps: 0,
            ramp_steps,
        }
    }

    pub(crate) fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.ramp_steps = compute_ramp_steps(sample_rate);
        if self.remaining_steps > 0 {
            self.set_target(self.target);
        }
    }

    pub(crate) const fn current(&self) -> f32 {
        self.current
    }

    pub(crate) const fn is_smoothing(&self) -> bool {
        self.remaining_steps > 0
    }

    /// 立即对齐到目标值（用于初始状态构造，避免首块淡入破坏确定性）。
    pub(crate) fn snap(&mut self, value: f32) {
        let clean = sanitize_sample(value);
        self.current = clean;
        self.target = clean;
        self.step = 0.0;
        self.remaining_steps = 0;
    }

    /// 设置新目标值并在 `ramp_steps` 帧内线性过渡，消除实时手势拉链爆音。
    pub(crate) fn set_target(&mut self, value: f32) {
        let clean = sanitize_sample(value);
        if (clean - self.current).abs() <= 1.0e-7 {
            self.snap(clean);
            return;
        }
        self.target = clean;
        self.remaining_steps = self.ramp_steps;
        self.step = (clean - self.current) / self.ramp_steps as f32;
    }

    /// 继承旧会话的当前值并平滑过渡到当前目标值，用于无断音热替换会话。
    pub(crate) fn inherit_current(&mut self, previous_current: f32) {
        let desired_target = self.target;
        self.current = sanitize_sample(previous_current);
        self.set_target(desired_target);
    }

    #[inline]
    pub(crate) fn next_sample(&mut self) -> f32 {
        if self.remaining_steps == 0 {
            return self.current;
        }
        self.remaining_steps -= 1;
        if self.remaining_steps == 0 {
            self.current = self.target;
        } else {
            self.current += self.step;
        }
        self.current
    }
}

/// 立体声通道的实时混音运行态（维护推子/声像/Mute/Solo 及平滑后的左右增益系数）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChannelMixerState {
    pub(crate) gain: Gain,
    pub(crate) pan: Pan,
    pub(crate) muted: bool,
    pub(crate) solo: bool,
    left_scale: SmoothedF32,
    right_scale: SmoothedF32,
}

impl ChannelMixerState {
    pub(crate) fn new(channel: MixerChannel, audible: bool, sample_rate: SampleRate) -> Self {
        let (scale_l, scale_r) = compute_stereo_scales(channel.gain, channel.pan, audible);
        Self {
            gain: channel.gain,
            pan: channel.pan,
            muted: channel.muted,
            solo: channel.solo,
            left_scale: SmoothedF32::new(scale_l, sample_rate),
            right_scale: SmoothedF32::new(scale_r, sample_rate),
        }
    }

    pub(crate) fn set_sample_rate(&mut self, sample_rate: SampleRate) {
        self.left_scale.set_sample_rate(sample_rate);
        self.right_scale.set_sample_rate(sample_rate);
    }

    /// 更新通道参数并按可听性重新设定平滑目标。
    pub(crate) fn update(&mut self, gain: Gain, pan: Pan, muted: bool, solo: bool, audible: bool) {
        self.gain = gain;
        self.pan = pan;
        self.muted = muted;
        self.solo = solo;
        self.set_audible(audible);
    }

    /// 仅在全局 Solo 掩码变化时刷新目标增益，保留已有推子/声像。
    pub(crate) fn set_audible(&mut self, audible: bool) {
        let (scale_l, scale_r) = compute_stereo_scales(self.gain, self.pan, audible);
        self.left_scale.set_target(scale_l);
        self.right_scale.set_target(scale_r);
    }

    /// 继承旧通道当前的平滑输出系数，防止 `SwapSession` 修改推子时产生跳变。
    pub(crate) fn inherit_from(&mut self, previous: &Self) {
        self.left_scale
            .inherit_current(previous.left_scale.current());
        self.right_scale
            .inherit_current(previous.right_scale.current());
    }

    /// 将立体声增益就地应用到目标切片并返回本块立体声峰值。
    pub(crate) fn apply_in_place(&mut self, left: &mut [f32], right: &mut [f32]) -> (f32, f32) {
        let frames = left.len().min(right.len());
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;

        if !self.left_scale.is_smoothing() && !self.right_scale.is_smoothing() {
            let sl = self.left_scale.current();
            let sr = self.right_scale.current();
            for idx in 0..frames {
                let l = sanitize_sample(left[idx]) * sl;
                let r = sanitize_sample(right[idx]) * sr;
                left[idx] = l;
                right[idx] = r;
                peak_l = peak_l.max(l.abs());
                peak_r = peak_r.max(r.abs());
            }
            return (peak_l, peak_r);
        }

        for idx in 0..frames {
            let sl = self.left_scale.next_sample();
            let sr = self.right_scale.next_sample();
            let l = sanitize_sample(left[idx]) * sl;
            let r = sanitize_sample(right[idx]) * sr;
            left[idx] = l;
            right[idx] = r;
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
        }
        (peak_l, peak_r)
    }

    /// 返回当前稳态目标增益是否完全静音。
    pub(crate) const fn is_effectively_audible(&self, any_solo: bool) -> bool {
        !self.muted && (!any_solo || self.solo)
    }
}

/// 与 `aurtrack_core::StereoBlock::mix_from` 保持完全一致的等功率声像增益换算。
#[inline]
pub(crate) fn compute_stereo_scales(gain: Gain, pan: Pan, audible: bool) -> (f32, f32) {
    if !audible {
        return (0.0, 0.0);
    }
    let linear = safe_clamp_f32(gain.linear(), 0.0, Gain::MAX_LINEAR);
    let (pan_l, pan_r) = pan.stereo_gains();
    (linear * pan_l * SQRT_2, linear * pan_r * SQRT_2)
}

fn compute_ramp_steps(sample_rate: SampleRate) -> u32 {
    let raw = (sample_rate.as_f64() * SMOOTH_TIME_SECONDS).round();
    (raw as u32).max(1)
}
