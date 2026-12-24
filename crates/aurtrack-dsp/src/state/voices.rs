use aurtrack_core::{DEFAULT_BLOCK_SIZE, Frame, MidiPitch, SampleRate, Velocity};

use super::InstanceState;
use crate::ir::StateLayout;
use crate::math::sanitize_f32;

/// 默认复音上限。
pub const DEFAULT_POLYPHONY: u16 = 64;
/// 允许配置的最小复音数。
pub const MIN_POLYPHONY: u16 = 1;
/// 允许配置的最大复音数。
pub const MAX_POLYPHONY: u16 = 256;

/// 声部抢占时的短淡出时长（秒）：2 ms 避免旧声部被截断产生爆音。
const STEAL_FADE_SECONDS: f64 = 0.002;
/// 无 ADSR 乐器在 NoteOff 后的安全淡出时长（秒）。
const NO_ADSR_RELEASE_SECONDS: f64 = 0.005;
/// 声部抢占电平比较容差：电平差小于此值时按最早触发顺序确定性裁决。
const STEAL_PEAK_EPSILON: f32 = 1.0e-4;

/// 单个复音声部的完整实时状态（无锁、处理器独占）。
#[derive(Debug, Clone)]
pub(crate) struct VoiceState {
    pub(crate) active: bool,
    pub(crate) gate: bool,
    pub(crate) sustained_release: bool,
    pub(crate) note_id: u32,
    pub(crate) pitch: MidiPitch,
    pub(crate) pitch_hz: f32,
    pub(crate) velocity: f32,
    pub(crate) elapsed_frames: Frame,
    pub(crate) trigger_seq: u64,
    pub(crate) release_seq: Option<u64>,
    pub(crate) last_peak: f32,
    pub(crate) last_left: f32,
    pub(crate) last_right: f32,
    pub(crate) steal_fade_left: f32,
    pub(crate) steal_fade_right: f32,
    pub(crate) steal_fade_remaining: u32,
    pub(crate) steal_fade_total: u32,
    pub(crate) tail_fade_remaining: u32,
    pub(crate) tail_fade_total: u32,
    pub(crate) silent_blocks: u16,
    pub(crate) state: InstanceState,
}

impl VoiceState {
    fn new(layout: StateLayout, sample_rate: SampleRate) -> Self {
        Self {
            active: false,
            gate: false,
            sustained_release: false,
            note_id: 0,
            pitch: MidiPitch::C4,
            pitch_hz: MidiPitch::C4.to_hz() as f32,
            velocity: 0.0,
            elapsed_frames: Frame::ZERO,
            trigger_seq: 0,
            release_seq: None,
            last_peak: 0.0,
            last_left: 0.0,
            last_right: 0.0,
            steal_fade_left: 0.0,
            steal_fade_right: 0.0,
            steal_fade_remaining: 0,
            steal_fade_total: 0,
            tail_fade_remaining: 0,
            tail_fade_total: 0,
            silent_blocks: 0,
            state: InstanceState::allocate(layout, sample_rate),
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.gate = false;
        self.sustained_release = false;
        self.note_id = 0;
        self.elapsed_frames = Frame::ZERO;
        self.trigger_seq = 0;
        self.release_seq = None;
        self.last_peak = 0.0;
        self.last_left = 0.0;
        self.last_right = 0.0;
        self.steal_fade_left = 0.0;
        self.steal_fade_right = 0.0;
        self.steal_fade_remaining = 0;
        self.steal_fade_total = 0;
        self.tail_fade_remaining = 0;
        self.tail_fade_total = 0;
        self.silent_blocks = 0;
        self.state.reset();
    }

    /// 将当前声部子块渲染结果叠加至目标立体声输出缓冲，并推进淡出、抢占淡入与自然回收判定。
    pub(crate) fn mix_subblock(
        &mut self,
        src: (&[f32; DEFAULT_BLOCK_SIZE], &[f32; DEFAULT_BLOCK_SIZE]),
        dst: (&mut [f32], &mut [f32]),
        src_scalar: bool,
        has_adsr: bool,
        has_delay: bool,
    ) {
        let (src_l, src_r) = src;
        let (out_left, out_right) = dst;
        let frames = out_left.len();
        let mask = if src_scalar { 0 } else { usize::MAX };
        let mut peak = 0.0_f32;
        let mut last_l = 0.0_f32;
        let mut last_r = 0.0_f32;

        for i in 0..frames {
            let idx = i & mask;
            let mut l = sanitize_f32(src_l[idx]);
            let mut r = sanitize_f32(src_r[idx]);

            if !has_adsr && !self.gate {
                if self.tail_fade_remaining > 0 && self.tail_fade_total > 0 {
                    let scale = self.tail_fade_remaining as f32 / self.tail_fade_total as f32;
                    l *= scale;
                    r *= scale;
                    self.tail_fade_remaining -= 1;
                } else {
                    l = 0.0;
                    r = 0.0;
                }
            }

            if self.steal_fade_remaining > 0 && self.steal_fade_total > 0 {
                let fade = self.steal_fade_remaining as f32 / self.steal_fade_total as f32;
                l += self.steal_fade_left * fade;
                r += self.steal_fade_right * fade;
                self.steal_fade_remaining -= 1;
            }

            out_left[i] += l;
            out_right[i] += r;
            peak = peak.max(l.abs()).max(r.abs());
            last_l = l;
            last_r = r;
        }

        self.elapsed_frames = self.elapsed_frames.saturating_add(Frame(frames as i64));
        self.last_peak = peak;
        self.last_left = last_l;
        self.last_right = last_r;

        if !self.gate && self.steal_fade_remaining == 0 {
            if has_adsr {
                if self.state.all_adsrs_finished() {
                    if has_delay {
                        if peak < 1.0e-5 {
                            self.silent_blocks = self.silent_blocks.saturating_add(1);
                            if self.silent_blocks >= 16 {
                                self.active = false;
                            }
                        } else {
                            self.silent_blocks = 0;
                        }
                    } else {
                        self.active = false;
                    }
                }
            } else if self.tail_fade_remaining == 0 {
                self.active = false;
            }
        }
    }
}

/// 确定性复音声部分配器。
///
/// 抢占优先级：空闲槽 → 最早进入 Release 槽 → 电平最低槽 → 最早触发槽；
/// 抢占活跃槽位时对旧声部最后输出采样执行 2 ms 线性短淡出，防止爆音。
#[derive(Debug, Clone)]
pub(crate) struct VoiceAllocator {
    voices: Vec<VoiceState>,
    next_seq: u64,
    steal_fade_frames: u32,
    no_adsr_fade_frames: u32,
    sustain_down: bool,
}

impl VoiceAllocator {
    pub(crate) fn allocate(polyphony: usize, layout: StateLayout, sample_rate: SampleRate) -> Self {
        let voices = (0..polyphony)
            .map(|_| VoiceState::new(layout, sample_rate))
            .collect();
        Self {
            voices,
            next_seq: 1,
            steal_fade_frames: ((STEAL_FADE_SECONDS * sample_rate.as_f64()).round() as u32).max(1),
            no_adsr_fade_frames: ((NO_ADSR_RELEASE_SECONDS * sample_rate.as_f64()).round() as u32)
                .max(1),
            sustain_down: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        for voice in &mut self.voices {
            voice.reset();
        }
        self.next_seq = 1;
        self.sustain_down = false;
    }

    pub(crate) fn polyphony(&self) -> usize {
        self.voices.len()
    }

    pub(crate) fn active_count(&self) -> usize {
        self.voices.iter().filter(|voice| voice.active).count()
    }

    pub(crate) fn voices_mut(&mut self) -> &mut [VoiceState] {
        &mut self.voices
    }

    pub(crate) fn note_on(&mut self, note_id: u32, pitch: MidiPitch, velocity: Velocity) {
        if self.voices.is_empty() {
            return;
        }
        let slot_idx = self.select_slot();
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);

        let steal_frames = self.steal_fade_frames;
        let voice = &mut self.voices[slot_idx];
        let was_active = voice.active;
        let prev_l = voice.last_left;
        let prev_r = voice.last_right;

        voice.state.reset();
        voice.active = true;
        voice.gate = true;
        voice.sustained_release = false;
        voice.note_id = note_id;
        voice.pitch = pitch;
        voice.pitch_hz = pitch.to_hz() as f32;
        voice.velocity = velocity.as_f32();
        voice.elapsed_frames = Frame::ZERO;
        voice.trigger_seq = seq;
        voice.release_seq = None;
        voice.last_peak = velocity.as_f32().max(0.01);
        voice.last_left = 0.0;
        voice.last_right = 0.0;
        voice.tail_fade_remaining = 0;
        voice.tail_fade_total = 0;
        voice.silent_blocks = 0;

        if was_active && (prev_l.abs() > 1.0e-5 || prev_r.abs() > 1.0e-5) {
            voice.steal_fade_left = prev_l;
            voice.steal_fade_right = prev_r;
            voice.steal_fade_total = steal_frames;
            voice.steal_fade_remaining = steal_frames;
        } else {
            voice.steal_fade_left = 0.0;
            voice.steal_fade_right = 0.0;
            voice.steal_fade_total = 0;
            voice.steal_fade_remaining = 0;
        }
    }

    pub(crate) fn note_off(&mut self, note_id: u32, pitch: MidiPitch, has_adsr: bool) {
        let mut matched = false;
        if note_id != 0 {
            for idx in 0..self.voices.len() {
                let voice = &self.voices[idx];
                if voice.active
                    && voice.gate
                    && !voice.sustained_release
                    && voice.note_id == note_id
                    && voice.pitch == pitch
                {
                    self.release_or_sustain_voice(idx, has_adsr);
                    matched = true;
                }
            }
        }
        if matched {
            return;
        }
        // 未指定 note_id 或未命中时，按音高释放最早触发的活跃门控声部。
        let earliest = self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, voice)| {
                voice.active && voice.gate && !voice.sustained_release && voice.pitch == pitch
            })
            .min_by_key(|(_, voice)| voice.trigger_seq)
            .map(|(idx, _)| idx);
        if let Some(idx) = earliest {
            self.release_or_sustain_voice(idx, has_adsr);
        }
    }

    /// 处理延音踏板（CC 64）状态变更：踩下时延后释放，抬起时立即释放全部延音保持中的声部。
    pub(crate) fn set_sustain(&mut self, down: bool, has_adsr: bool) {
        if down {
            self.sustain_down = true;
        } else if self.sustain_down {
            self.sustain_down = false;
            for idx in 0..self.voices.len() {
                if self.voices[idx].active
                    && self.voices[idx].gate
                    && self.voices[idx].sustained_release
                {
                    self.release_voice(idx, has_adsr);
                }
            }
        }
    }

    pub(crate) fn all_notes_off(&mut self, has_adsr: bool) {
        self.sustain_down = false;
        for idx in 0..self.voices.len() {
            if self.voices[idx].active && self.voices[idx].gate {
                self.release_voice(idx, has_adsr);
            } else {
                self.voices[idx].sustained_release = false;
            }
        }
    }

    fn release_or_sustain_voice(&mut self, idx: usize, has_adsr: bool) {
        if self.sustain_down {
            self.voices[idx].sustained_release = true;
        } else {
            self.release_voice(idx, has_adsr);
        }
    }

    fn release_voice(&mut self, idx: usize, has_adsr: bool) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let fade_frames = self.no_adsr_fade_frames;
        let voice = &mut self.voices[idx];
        voice.gate = false;
        voice.sustained_release = false;
        voice.release_seq = Some(seq);
        if !has_adsr {
            voice.tail_fade_total = fade_frames;
            voice.tail_fade_remaining = fade_frames;
        }
    }

    fn select_slot(&self) -> usize {
        // 1. 优先空闲槽（按最小索引确定性选取）。
        if let Some(idx) = self.voices.iter().position(|voice| !voice.active) {
            return idx;
        }
        // 2. 其次最早进入 Release 阶段的槽。
        if let Some((idx, _)) = self
            .voices
            .iter()
            .enumerate()
            .filter_map(|(idx, voice)| voice.release_seq.map(|seq| (idx, seq)))
            .min_by_key(|&(_, seq)| seq)
        {
            return idx;
        }
        // 3. 再次电平最低槽；电平相近（<= STEAL_PEAK_EPSILON）时按 4. 最早触发槽裁决。
        let mut best_idx = 0usize;
        for (idx, voice) in self.voices.iter().enumerate().skip(1) {
            let best = &self.voices[best_idx];
            let peak_diff = voice.last_peak - best.last_peak;
            let is_quieter = peak_diff < -STEAL_PEAK_EPSILON;
            let is_similar_and_older =
                peak_diff.abs() <= STEAL_PEAK_EPSILON && voice.trigger_seq < best.trigger_seq;
            if is_quieter || is_similar_and_older {
                best_idx = idx;
            }
        }
        best_idx
    }
}
