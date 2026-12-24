use aurtrack_core::ParameterUnit;

use super::REPEAT_ITERATION_PORT;
use crate::types::{PortSpecRef, SocketType};

const fn ctrl_ranged(
    id: &'static str,
    name: &'static str,
    default_value: f64,
    min: f64,
    max: f64,
    unit: ParameterUnit,
) -> PortSpecRef {
    PortSpecRef::ranged(id, name, SocketType::Control, default_value, min, max, unit)
}

const fn biquad_in(cutoff_name: &'static str, cutoff: f64, q: f64) -> [PortSpecRef; 3] {
    [
        PortSpecRef::basic("audio", "音频输入", SocketType::AudioMono),
        ctrl_ranged(
            "cutoff",
            cutoff_name,
            cutoff,
            20.0,
            20_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl_ranged("q", "共振 Q 值", q, 0.1, 20.0, ParameterUnit::Generic),
    ]
}

const fn biquad_eq_in(
    cutoff_name: &'static str,
    cutoff: f64,
    q: f64,
    q_max: f64,
) -> [PortSpecRef; 4] {
    [
        PortSpecRef::basic("audio", "音频输入", SocketType::AudioMono),
        ctrl_ranged(
            "cutoff",
            cutoff_name,
            cutoff,
            20.0,
            20_000.0,
            ParameterUnit::Hertz,
        ),
        ctrl_ranged("q", "共振 Q 值", q, 0.1, q_max, ParameterUnit::Generic),
        ctrl_ranged("gain_db", "增益", 0.0, -24.0, 24.0, ParameterUnit::Decibels),
    ]
}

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
pub(super) const PITCH_BEND_OUT: &[PortSpecRef] = &[PortSpecRef::ranged(
    "out",
    "输出",
    SocketType::Control,
    0.0,
    -1.0,
    1.0,
    ParameterUnit::Generic,
)];
pub(super) const MIDI_CC_IN: &[PortSpecRef] = &[PortSpecRef::ranged(
    "cc",
    "CC 编号",
    SocketType::Int,
    1.0,
    0.0,
    127.0,
    ParameterUnit::Integer,
)];
pub(super) const MIDI_CC_OUT: &[PortSpecRef] = &[PortSpecRef::ranged(
    "out",
    "输出",
    SocketType::Control,
    0.0,
    0.0,
    1.0,
    ParameterUnit::Generic,
)];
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
pub(super) const OSC_SQUARE_IN: &[PortSpecRef] = &[
    ctrl_ranged("freq", "频率", 440.0, 0.0, 24_000.0, ParameterUnit::Hertz),
    ctrl_ranged("phase", "相位偏移", 0.0, -1.0, 1.0, ParameterUnit::Generic),
    ctrl_ranged(
        "pulse_width",
        "脉冲宽度",
        0.5,
        0.05,
        0.95,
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
pub(super) const FILTER_LP_IN: &[PortSpecRef] = &biquad_in("截止频率", 2000.0, 0.707);
pub(super) const FILTER_HP_IN: &[PortSpecRef] = &biquad_in("截止频率", 120.0, 0.707);
pub(super) const FILTER_BP_IN: &[PortSpecRef] = &biquad_in("中心频率", 1000.0, 1.0);
pub(super) const FILTER_NOTCH_IN: &[PortSpecRef] = &biquad_in("陷波频率", 1000.0, 2.0);
pub(super) const FILTER_PEAKING_IN: &[PortSpecRef] = &biquad_eq_in("中心频率", 1000.0, 1.0, 20.0);
pub(super) const FILTER_LOWSHELF_IN: &[PortSpecRef] = &biquad_eq_in("转折频率", 200.0, 0.707, 4.0);
pub(super) const FILTER_HIGHSHELF_IN: &[PortSpecRef] =
    &biquad_eq_in("转折频率", 4000.0, 0.707, 4.0);
pub(super) const FILTER_ALLPASS_IN: &[PortSpecRef] = &biquad_in("中心频率", 1000.0, 0.707);
pub(super) const ENV_FOLLOWER_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioMono),
    ctrl_ranged(
        "attack_ms",
        "启动时间",
        10.0,
        0.1,
        500.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "release_ms",
        "释放时间",
        100.0,
        1.0,
        2000.0,
        ParameterUnit::Milliseconds,
    ),
];
pub(super) const COMPRESSOR_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    PortSpecRef::basic("sidechain", "侧链输入", SocketType::AudioStereo),
    ctrl_ranged(
        "threshold_db",
        "阈值",
        -18.0,
        -60.0,
        0.0,
        ParameterUnit::Decibels,
    ),
    ctrl_ranged("ratio", "压缩比", 4.0, 1.0, 20.0, ParameterUnit::Generic),
    ctrl_ranged(
        "attack_ms",
        "启动时间",
        10.0,
        0.1,
        200.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "release_ms",
        "释放时间",
        120.0,
        5.0,
        2000.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "knee_db",
        "拐点宽度",
        6.0,
        0.0,
        24.0,
        ParameterUnit::Decibels,
    ),
    ctrl_ranged(
        "makeup_db",
        "补偿增益",
        0.0,
        -12.0,
        24.0,
        ParameterUnit::Decibels,
    ),
];
pub(super) const LIMITER_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    ctrl_ranged(
        "drive_db",
        "输入驱动",
        0.0,
        0.0,
        24.0,
        ParameterUnit::Decibels,
    ),
    ctrl_ranged(
        "ceiling_db",
        "输出上限",
        -1.0,
        -24.0,
        0.0,
        ParameterUnit::Decibels,
    ),
    ctrl_ranged(
        "release_ms",
        "释放时间",
        80.0,
        5.0,
        1000.0,
        ParameterUnit::Milliseconds,
    ),
];
pub(super) const GATE_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    PortSpecRef::basic("sidechain", "侧链输入", SocketType::AudioStereo),
    ctrl_ranged(
        "threshold_db",
        "阈值",
        -40.0,
        -80.0,
        0.0,
        ParameterUnit::Decibels,
    ),
    ctrl_ranged("ratio", "扩展比", 10.0, 1.0, 20.0, ParameterUnit::Generic),
    ctrl_ranged(
        "attack_ms",
        "启动时间",
        2.0,
        0.1,
        200.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "hold_ms",
        "保持时间",
        40.0,
        0.0,
        500.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "release_ms",
        "释放时间",
        120.0,
        5.0,
        2000.0,
        ParameterUnit::Milliseconds,
    ),
    ctrl_ranged(
        "range_db",
        "衰减深度",
        -60.0,
        -80.0,
        0.0,
        ParameterUnit::Decibels,
    ),
];
pub(super) const BITCRUSH_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    ctrl_ranged("bits", "量化位深", 12.0, 1.0, 24.0, ParameterUnit::Generic),
    ctrl_ranged(
        "downsample",
        "降采样倍数",
        4.0,
        1.0,
        64.0,
        ParameterUnit::Generic,
    ),
    ctrl_ranged("mix", "干湿比", 1.0, 0.0, 1.0, ParameterUnit::Generic),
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
pub(super) const STEREO_WIDTH_IN: &[PortSpecRef] = &[
    PortSpecRef::basic("audio", "音频输入", SocketType::AudioStereo),
    ctrl_ranged("width", "宽度", 1.0, 0.0, 2.0, ParameterUnit::Generic),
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
