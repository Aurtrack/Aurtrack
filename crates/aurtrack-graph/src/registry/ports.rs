use aurtrack_core::ParameterUnit;

use super::REPEAT_ITERATION_PORT;
use crate::types::{PortSpecRef, SocketType};

pub(super) const EMPTY: &[PortSpecRef] = &[];
pub(super) const NOTE: &[PortSpecRef] = &[PortSpecRef::basic("note", "音符", SocketType::Note)];
pub(super) const STEREO: &[PortSpecRef] = &[PortSpecRef::basic(
    "audio",
    "立体声音频",
    SocketType::AudioStereo,
)];
pub(super) const MONO: &[PortSpecRef] = &[PortSpecRef::basic(
    "audio",
    "单声道音频",
    SocketType::AudioMono,
)];
pub(super) const CTRL_OUT: &[PortSpecRef] =
    &[PortSpecRef::basic("out", "输出", SocketType::Control)];
pub(super) const MONO_OUT: &[PortSpecRef] =
    &[PortSpecRef::basic("out", "输出", SocketType::AudioMono)];
pub(super) const STEREO_OUT: &[PortSpecRef] =
    &[PortSpecRef::basic("out", "输出", SocketType::AudioStereo)];

pub(super) const NOTE_SEP_OUT: &[PortSpecRef] = &[
    PortSpecRef::with_unit(
        "pitch_hz",
        "基频",
        SocketType::Control,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::with_unit(
        "velocity",
        "力度",
        SocketType::Control,
        ParameterUnit::Generic,
    ),
    PortSpecRef::with_unit("gate", "门控", SocketType::Control, ParameterUnit::Boolean),
    PortSpecRef::with_unit(
        "time",
        "已演奏时长",
        SocketType::Control,
        ParameterUnit::Seconds,
    ),
    PortSpecRef::with_unit(
        "note_index",
        "音符编号",
        SocketType::Int,
        ParameterUnit::Integer,
    ),
];

pub(super) const VAL_F64_IN: &[PortSpecRef] = &[PortSpecRef::ranged(
    "value",
    "浮点值",
    SocketType::Control,
    0.0,
    -1_000_000.0,
    1_000_000.0,
    ParameterUnit::Generic,
)];
pub(super) const VAL_F64_OUT: &[PortSpecRef] =
    &[PortSpecRef::basic("value", "浮点值", SocketType::Control)];

pub(super) const VAL_INT_IN: &[PortSpecRef] = &[PortSpecRef::ranged(
    "value",
    "整数值",
    SocketType::Int,
    0.0,
    -1_000_000.0,
    1_000_000.0,
    ParameterUnit::Integer,
)];
pub(super) const VAL_INT_OUT: &[PortSpecRef] = &[PortSpecRef::with_unit(
    "value",
    "整数值",
    SocketType::Int,
    ParameterUnit::Integer,
)];

pub(super) const MATH_AB_ZERO: &[PortSpecRef] = &[
    PortSpecRef::control("a", "操作数 A", 0.0),
    PortSpecRef::control("b", "操作数 B", 0.0),
];
pub(super) const MATH_AB_ONE: &[PortSpecRef] = &[
    PortSpecRef::control("a", "操作数 A", 1.0),
    PortSpecRef::control("b", "操作数 B", 1.0),
];
pub(super) const MATH_DIV_IN: &[PortSpecRef] = &[
    PortSpecRef::control("a", "被除数", 0.0),
    PortSpecRef::control("b", "除数", 1.0),
];
pub(super) const MATH_POW_IN: &[PortSpecRef] = &[
    PortSpecRef::control("base", "底数", 1.0),
    PortSpecRef::control("exponent", "指数", 1.0),
];
pub(super) const MATH_UNARY_X: &[PortSpecRef] = &[PortSpecRef::control("x", "输入", 0.0)];
pub(super) const MATH_CLAMP_IN: &[PortSpecRef] = &[
    PortSpecRef::control("value", "输入值", 0.0),
    PortSpecRef::control("min", "下限", 0.0),
    PortSpecRef::control("max", "上限", 1.0),
];
pub(super) const MATH_MAP_IN: &[PortSpecRef] = &[
    PortSpecRef::control("value", "输入值", 0.0),
    PortSpecRef::control("from_min", "源下限", 0.0),
    PortSpecRef::control("from_max", "源上限", 1.0),
    PortSpecRef::control("to_min", "目标下限", 0.0),
    PortSpecRef::control("to_max", "目标上限", 1.0),
];
pub(super) const MATH_SEL_IN: &[PortSpecRef] = &[
    PortSpecRef::control("condition", "条件", 0.0),
    PortSpecRef::control("when_true", "条件为真", 1.0),
    PortSpecRef::control("when_false", "条件为假", 0.0),
];

pub(super) const OSC_TONE_IN: &[PortSpecRef] = &[
    PortSpecRef::ranged(
        "freq",
        "频率",
        SocketType::Control,
        440.0,
        0.0,
        24_000.0,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::ranged(
        "phase",
        "相位偏移",
        SocketType::Control,
        0.0,
        -1.0,
        1.0,
        ParameterUnit::Generic,
    ),
];
pub(super) const OSC_NOISE_IN: &[PortSpecRef] = &[PortSpecRef::ranged(
    "seed",
    "随机种子",
    SocketType::Int,
    1.0,
    0.0,
    1_000_000.0,
    ParameterUnit::Integer,
)];
pub(super) const ADSR_IN: &[PortSpecRef] = &[
    PortSpecRef::ranged(
        "gate",
        "门控",
        SocketType::Control,
        0.0,
        0.0,
        1.0,
        ParameterUnit::Boolean,
    ),
    PortSpecRef::ranged(
        "attack",
        "起音时间",
        SocketType::Control,
        0.01,
        0.001,
        10.0,
        ParameterUnit::Seconds,
    ),
    PortSpecRef::ranged(
        "decay",
        "衰减时间",
        SocketType::Control,
        0.15,
        0.001,
        10.0,
        ParameterUnit::Seconds,
    ),
    PortSpecRef::ranged(
        "sustain",
        "持续电平",
        SocketType::Control,
        0.7,
        0.0,
        1.0,
        ParameterUnit::Generic,
    ),
    PortSpecRef::ranged(
        "release",
        "释音时间",
        SocketType::Control,
        0.25,
        0.001,
        10.0,
        ParameterUnit::Seconds,
    ),
];
pub(super) const FILTER_LP_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioMono),
    PortSpecRef::ranged(
        "cutoff",
        "截止频率",
        SocketType::Control,
        2000.0,
        20.0,
        20_000.0,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::ranged(
        "q",
        "共振 Q 值",
        SocketType::Control,
        0.707,
        0.1,
        20.0,
        ParameterUnit::Generic,
    ),
];
pub(super) const FILTER_HP_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioMono),
    PortSpecRef::ranged(
        "cutoff",
        "截止频率",
        SocketType::Control,
        120.0,
        20.0,
        20_000.0,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::ranged(
        "q",
        "共振 Q 值",
        SocketType::Control,
        0.707,
        0.1,
        20.0,
        ParameterUnit::Generic,
    ),
];
pub(super) const DELAY_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    PortSpecRef::ranged(
        "time_ms",
        "延迟时间",
        SocketType::Control,
        250.0,
        1.0,
        2000.0,
        ParameterUnit::Milliseconds,
    ),
    PortSpecRef::ranged(
        "feedback",
        "反馈量",
        SocketType::Control,
        0.35,
        0.0,
        0.95,
        ParameterUnit::Percent,
    ),
    PortSpecRef::ranged(
        "mix",
        "干湿比",
        SocketType::Control,
        0.3,
        0.0,
        1.0,
        ParameterUnit::Percent,
    ),
];
pub(super) const SAMPLE_IN: &[PortSpecRef] = &[
    PortSpecRef::ranged(
        "gate",
        "门控触发",
        SocketType::Control,
        0.0,
        0.0,
        1.0,
        ParameterUnit::Boolean,
    ),
    PortSpecRef::ranged(
        "pitch_hz",
        "目标基频",
        SocketType::Control,
        261.625_565,
        8.0,
        24_000.0,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::ranged(
        "root_hz",
        "采样根频",
        SocketType::Control,
        261.625_565,
        8.0,
        24_000.0,
        ParameterUnit::Hertz,
    ),
    PortSpecRef::ranged(
        "gain",
        "回放增益",
        SocketType::Control,
        1.0,
        0.0,
        4.0,
        ParameterUnit::Generic,
    ),
];
pub(super) const PAN_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "单声道输入", SocketType::AudioMono),
    PortSpecRef::ranged(
        "pan",
        "声像",
        SocketType::Control,
        0.0,
        -1.0,
        1.0,
        ParameterUnit::Pan,
    ),
];
pub(super) const MIX_IN: &[PortSpecRef] = &[PortSpecRef::multi(
    "audio",
    "多路音频输入",
    SocketType::AudioStereo,
)];
pub(super) const GAIN_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    PortSpecRef::ranged(
        "gain",
        "线性增益",
        SocketType::Control,
        1.0,
        0.0,
        4.0,
        ParameterUnit::Generic,
    ),
];
pub(super) const SPLIT_OUT: &[PortSpecRef] = &[
    PortSpecRef::basic("left", "左声道", SocketType::AudioMono),
    PortSpecRef::basic("right", "右声道", SocketType::AudioMono),
];
pub(super) const REPEAT_IN_OUT: &[PortSpecRef] = &[PortSpecRef::with_unit(
    REPEAT_ITERATION_PORT,
    "迭代索引",
    SocketType::Int,
    ParameterUnit::Integer,
)];
