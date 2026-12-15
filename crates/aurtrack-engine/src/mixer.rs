use std::f32::consts::SQRT_2;

use aurtrack_core::{Gain, Pan, SampleRate, safe_clamp_f32};
use aurtrack_doc::MixerChannel;

use crate::automation::CompiledAutomationLane;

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

/// 单个混音通道在当前子段生效的可选自动化曲线集合（仅借用，零堆分配）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ChannelAutomation<'a> {
    pub(crate) gain: Option<&'a CompiledAutomationLane>,
    pub(crate) pan: Option<&'a CompiledAutomationLane>,
    pub(crate) mute: Option<&'a CompiledAutomationLane>,
}

impl<'a> ChannelAutomation<'a> {
    /// 仅在走带播放态启用自动化曲线；暂停态返回空集合以保留静态混音台与平滑手势。
    #[inline]
    pub(crate) const fn for_segment(
        is_playing: bool,
        gain: Option<&'a CompiledAutomationLane>,
        pan: Option<&'a CompiledAutomationLane>,
        mute: Option<&'a CompiledAutomationLane>,
    ) -> Self {
        if is_playing {
            Self { gain, pan, mute }
        } else {
            Self {
                gain: None,
                pan: None,
                mute: None,
            }
        }
    }

    #[inline]
    pub(crate) const fn is_empty(self) -> bool {
        self.gain.is_none() && self.pan.is_none() && self.mute.is_none()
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

    /// 在存在活跃自动化曲线时按采样精确求值并应用等功率立体声增益；
    /// 无自动化曲线时直接退回 `apply_in_place` 平滑快路径。
    ///
    /// 自动化路径跳过 5 ms `SmoothedF32` 历史滞后，确保任意位置 `seek` 与从头连续播放逐位一致。
    pub(crate) fn apply_with_automation(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        seg_start: i64,
        any_solo: bool,
        auto: ChannelAutomation<'_>,
    ) -> (f32, f32) {
        if auto.is_empty() {
            return self.apply_in_place(left, right);
        }
        let frames = left.len().min(right.len());
        if frames == 0 {
            return (0.0, 0.0);
        }
        let solo_allows = !any_solo || self.solo;
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut last_scales = (0.0_f32, 0.0_f32);

        for idx in 0..frames {
            let frame = seg_start.saturating_add(idx as i64);
            let gain = auto
                .gain
                .and_then(|lane| lane.evaluate_at_frame(frame))
                .map_or(self.gain, |value| Gain::new(value as f32));
            let pan = auto
                .pan
                .and_then(|lane| lane.evaluate_at_frame(frame))
                .map_or(self.pan, |value| Pan::new(value as f32));
            let muted = auto
                .mute
                .and_then(|lane| lane.evaluate_at_frame(frame))
                .map_or(self.muted, |value| value.is_finite() && value >= 0.5);
            let (sl, sr) = compute_stereo_scales(gain, pan, !muted && solo_allows);
            last_scales = (sl, sr);

            let l = sanitize_sample(left[idx]) * sl;
            let r = sanitize_sample(right[idx]) * sr;
            left[idx] = l;
            right[idx] = r;
            peak_l = peak_l.max(l.abs());
            peak_r = peak_r.max(r.abs());
        }

        // 将平滑器当前值对齐到本段末采样并指向静态目标，避免停播或禁用自动化时从陈旧系数突跳。
        let static_audible = self.is_effectively_audible(any_solo);
        let (static_l, static_r) = compute_stereo_scales(self.gain, self.pan, static_audible);
        self.left_scale.snap(last_scales.0);
        self.left_scale.set_target(static_l);
        self.right_scale.snap(last_scales.1);
        self.right_scale.set_target(static_r);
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
