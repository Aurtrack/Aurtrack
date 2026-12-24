use super::ValId;

/// 一元纯数学算子。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Sin,
    Cos,
    Exp,
    Abs,
    Sqrt,
    Tanh,
    /// 用于 `value.int` 整数节点规整。
    IntRound,
}

/// 二元纯数学算子。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl BinaryOp {
    /// 是否满足交换律（用于 CSE 规范化键序）。
    #[inline]
    pub const fn is_commutative(self) -> bool {
        matches!(self, Self::Add | Self::Mul)
    }
}

/// `note.separate` 拆解出的单声部上下文标量字段。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteField {
    PitchHz,
    Velocity,
    Gate,
    Time,
    NoteIndex,
}

/// 音调振荡器波形种类。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OscKind {
    Sine,
    Saw,
    Square,
    Triangle,
}

/// 二阶 RBJ 滤波器模式。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BiquadMode {
    Lowpass,
    Highpass,
    Bandpass,
    Notch,
    Peaking,
    LowShelf,
    HighShelf,
    Allpass,
}

/// 统一块级 SSA 指令操作码（覆盖 `aurtrack-graph` 全部公开原语）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum IrOp {
    Const(f32),
    ZeroStereo,
    AudioInput,
    SidechainInput,
    PitchBendInput,
    MidiCcInput {
        cc: ValId,
    },
    LoadParam(u32),
    NoteField(NoteField),
    /// 仅在优化展开前存在的临时复制指令，会在拷贝传播与 DCE 阶段消去。
    Copy(ValId),
    Unary {
        op: UnaryOp,
        x: ValId,
    },
    Binary {
        op: BinaryOp,
        a: ValId,
        b: ValId,
    },
    Clamp {
        value: ValId,
        min: ValId,
        max: ValId,
    },
    MapRange {
        value: ValId,
        from_min: ValId,
        from_max: ValId,
        to_min: ValId,
        to_max: ValId,
    },
    Select {
        condition: ValId,
        when_true: ValId,
        when_false: ValId,
    },
    OscTone {
        kind: OscKind,
        freq: ValId,
        phase: ValId,
        pulse_width: ValId,
        state_slot: u32,
    },
    OscNoise {
        seed: ValId,
        state_slot: u32,
    },
    EnvAdsr {
        gate: ValId,
        attack: ValId,
        decay: ValId,
        sustain: ValId,
        release: ValId,
        state_slot: u32,
    },
    EnvFollower {
        audio: ValId,
        attack_ms: ValId,
        release_ms: ValId,
        state_slot: u32,
    },
    Biquad {
        mode: BiquadMode,
        audio: ValId,
        cutoff: ValId,
        q: ValId,
        gain_db: ValId,
        state_slot: u32,
    },
    CompressorStereo {
        audio: ValId,
        sidechain: Option<ValId>,
        threshold_db: ValId,
        ratio: ValId,
        attack_ms: ValId,
        release_ms: ValId,
        knee_db: ValId,
        makeup_db: ValId,
        state_slot: u32,
    },
    Limiter {
        audio: ValId,
        drive_db: ValId,
        ceiling_db: ValId,
        release_ms: ValId,
        state_slot: u32,
    },
    Gate {
        audio: ValId,
        sidechain: Option<ValId>,
        threshold_db: ValId,
        ratio: ValId,
        attack_ms: ValId,
        hold_ms: ValId,
        release_ms: ValId,
        range_db: ValId,
        state_slot: u32,
    },
    Bitcrush {
        audio: ValId,
        bits: ValId,
        downsample: ValId,
        mix: ValId,
        state_slot: u32,
    },
    DelayStereo {
        audio: ValId,
        time_ms: ValId,
        feedback: ValId,
        mix: ValId,
        state_slot: u32,
    },
    BufferSample {
        gate: ValId,
        pitch_hz: ValId,
        root_hz: ValId,
        gain: ValId,
        sample_slot: u32,
        state_slot: u32,
    },
    StereoPan {
        audio: ValId,
        pan: ValId,
    },
    StereoGain {
        audio: ValId,
        gain: ValId,
    },
    StereoWidth {
        audio: ValId,
        width: ValId,
    },
    StereoFromMono {
        audio: ValId,
    },
    StereoSplitLeft {
        audio: ValId,
    },
    StereoSplitRight {
        audio: ValId,
    },
    StereoMix {
        inputs: Vec<ValId>,
    },
}

impl IrOp {
    /// 判断指令是否纯无状态（可安全参与 LICM 提升、CSE 合并与 DCE 消除）。
    pub const fn is_pure(&self) -> bool {
        !matches!(
            self,
            Self::OscTone { .. }
                | Self::OscNoise { .. }
                | Self::EnvAdsr { .. }
                | Self::EnvFollower { .. }
                | Self::Biquad { .. }
                | Self::CompressorStereo { .. }
                | Self::Limiter { .. }
                | Self::Gate { .. }
                | Self::Bitcrush { .. }
                | Self::DelayStereo { .. }
                | Self::BufferSample { .. }
        )
    }

    /// 遍历当前指令引用的全部输入 SSA 值。
    pub fn visit_operands(&self, mut visit: impl FnMut(ValId)) {
        match self {
            Self::Const(_)
            | Self::ZeroStereo
            | Self::AudioInput
            | Self::SidechainInput
            | Self::PitchBendInput
            | Self::LoadParam(_)
            | Self::NoteField(_) => {},
            Self::Copy(v)
            | Self::MidiCcInput { cc: v }
            | Self::Unary { x: v, .. }
            | Self::StereoFromMono { audio: v }
            | Self::StereoSplitLeft { audio: v }
            | Self::StereoSplitRight { audio: v } => visit(*v),
            Self::Binary { a, b, .. }
            | Self::StereoPan { audio: a, pan: b }
            | Self::StereoGain { audio: a, gain: b }
            | Self::StereoWidth { audio: a, width: b } => {
                visit(*a);
                visit(*b);
            },
            Self::Clamp {
                value: a,
                min: b,
                max: c,
            }
            | Self::Select {
                condition: a,
                when_true: b,
                when_false: c,
            } => {
                for id in [*a, *b, *c] {
                    visit(id);
                }
            },
            Self::MapRange {
                value: v0,
                from_min: v1,
                from_max: v2,
                to_min: v3,
                to_max: v4,
            } => {
                for id in [*v0, *v1, *v2, *v3, *v4] {
                    visit(id);
                }
            },
            Self::StereoMix { inputs } => {
                for &id in inputs {
                    visit(id);
                }
            },
            _ => self.visit_stateful_operands(&mut visit),
        }
    }

    fn visit_stateful_operands(&self, visit: &mut impl FnMut(ValId)) {
        match self {
            Self::OscNoise { seed, .. } => visit(*seed),
            Self::OscTone {
                freq: a,
                phase: b,
                pulse_width: c,
                ..
            }
            | Self::EnvFollower {
                audio: a,
                attack_ms: b,
                release_ms: c,
                ..
            } => {
                for id in [*a, *b, *c] {
                    visit(id);
                }
            },
            Self::Biquad {
                audio: a,
                cutoff: b,
                q: c,
                gain_db: d,
                ..
            }
            | Self::DelayStereo {
                audio: a,
                time_ms: b,
                feedback: c,
                mix: d,
                ..
            }
            | Self::Limiter {
                audio: a,
                drive_db: b,
                ceiling_db: c,
                release_ms: d,
                ..
            }
            | Self::Bitcrush {
                audio: a,
                bits: b,
                downsample: c,
                mix: d,
                ..
            }
            | Self::BufferSample {
                gate: a,
                pitch_hz: b,
                root_hz: c,
                gain: d,
                ..
            } => {
                for id in [*a, *b, *c, *d] {
                    visit(id);
                }
            },
            Self::EnvAdsr {
                gate: v0,
                attack: v1,
                decay: v2,
                sustain: v3,
                release: v4,
                ..
            } => {
                for id in [*v0, *v1, *v2, *v3, *v4] {
                    visit(id);
                }
            },
            Self::CompressorStereo {
                audio: v0,
                sidechain,
                threshold_db: v1,
                ratio: v2,
                attack_ms: v3,
                release_ms: v4,
                knee_db: v5,
                makeup_db: v6,
                ..
            }
            | Self::Gate {
                audio: v0,
                sidechain,
                threshold_db: v1,
                ratio: v2,
                attack_ms: v3,
                hold_ms: v4,
                release_ms: v5,
                range_db: v6,
                ..
            } => {
                for id in [*v0, *v1, *v2, *v3, *v4, *v5, *v6] {
                    visit(id);
                }
                if let Some(sc) = sidechain {
                    visit(*sc);
                }
            },
            _ => {},
        }
    }

    /// 按映射函数原地重写全部输入 SSA 操作数。
    pub fn remap_operands(&mut self, mut map: impl FnMut(ValId) -> ValId) {
        match self {
            Self::Const(_)
            | Self::ZeroStereo
            | Self::AudioInput
            | Self::SidechainInput
            | Self::PitchBendInput
            | Self::LoadParam(_)
            | Self::NoteField(_) => {},
            Self::Copy(v)
            | Self::MidiCcInput { cc: v }
            | Self::Unary { x: v, .. }
            | Self::StereoFromMono { audio: v }
            | Self::StereoSplitLeft { audio: v }
            | Self::StereoSplitRight { audio: v } => *v = map(*v),
            Self::Binary { a, b, .. }
            | Self::StereoPan { audio: a, pan: b }
            | Self::StereoGain { audio: a, gain: b }
            | Self::StereoWidth { audio: a, width: b } => {
                *a = map(*a);
                *b = map(*b);
            },
            Self::Clamp {
                value: a,
                min: b,
                max: c,
            }
            | Self::Select {
                condition: a,
                when_true: b,
                when_false: c,
            } => {
                for id in [a, b, c] {
                    *id = map(*id);
                }
            },
            Self::MapRange {
                value: v0,
                from_min: v1,
                from_max: v2,
                to_min: v3,
                to_max: v4,
            } => {
                for id in [v0, v1, v2, v3, v4] {
                    *id = map(*id);
                }
            },
            Self::StereoMix { inputs } => {
                for id in inputs {
                    *id = map(*id);
                }
            },
            _ => self.remap_stateful_operands(&mut map),
        }
    }

    fn remap_stateful_operands(&mut self, map: &mut impl FnMut(ValId) -> ValId) {
        match self {
            Self::OscNoise { seed, .. } => *seed = map(*seed),
            Self::OscTone {
                freq: a,
                phase: b,
                pulse_width: c,
                ..
            }
            | Self::EnvFollower {
                audio: a,
                attack_ms: b,
                release_ms: c,
                ..
            } => {
                for id in [a, b, c] {
                    *id = map(*id);
                }
            },
            Self::Biquad {
                audio: a,
                cutoff: b,
                q: c,
                gain_db: d,
                ..
            }
            | Self::DelayStereo {
                audio: a,
                time_ms: b,
                feedback: c,
                mix: d,
                ..
            }
            | Self::Limiter {
                audio: a,
                drive_db: b,
                ceiling_db: c,
                release_ms: d,
                ..
            }
            | Self::Bitcrush {
                audio: a,
                bits: b,
                downsample: c,
                mix: d,
                ..
            }
            | Self::BufferSample {
                gate: a,
                pitch_hz: b,
                root_hz: c,
                gain: d,
                ..
            } => {
                for id in [a, b, c, d] {
                    *id = map(*id);
                }
            },
            Self::EnvAdsr {
                gate: v0,
                attack: v1,
                decay: v2,
                sustain: v3,
                release: v4,
                ..
            } => {
                for id in [v0, v1, v2, v3, v4] {
                    *id = map(*id);
                }
            },
            Self::CompressorStereo {
                audio: v0,
                sidechain,
                threshold_db: v1,
                ratio: v2,
                attack_ms: v3,
                release_ms: v4,
                knee_db: v5,
                makeup_db: v6,
                ..
            }
            | Self::Gate {
                audio: v0,
                sidechain,
                threshold_db: v1,
                ratio: v2,
                attack_ms: v3,
                hold_ms: v4,
                release_ms: v5,
                range_db: v6,
                ..
            } => {
                for id in [v0, v1, v2, v3, v4, v5, v6] {
                    *id = map(*id);
                }
                if let Some(sc) = sidechain {
                    *sc = map(*sc);
                }
            },
            _ => {},
        }
    }
}
