mod ports;

use crate::types::{NodeCategory as Cat, NodeTypeInfo, NodeTypeSpec, PortSpecRef};
use node_types as nt;
use ports as p;

/// 重复区入口节点的保留输出端口名：当前迭代索引（0..iterations-1）。
pub const REPEAT_ITERATION_PORT: &str = "iteration";

/// 统一节点类型目录的稳定类型标识常量。
pub mod node_types {
    pub const NOTE_INPUT: &str = "note.input";
    pub const NOTE_SEPARATE: &str = "note.separate";
    pub const AUDIO_INPUT: &str = "audio.input";
    pub const IO_SIDECHAIN_IN: &str = "io.sidechain_in";
    pub const IO_PITCH_BEND: &str = "io.pitch_bend";
    pub const IO_MIDI_CC: &str = "io.midi_cc";
    pub const AUDIO_OUTPUT: &str = "audio.output";
    pub const GROUP_INPUT: &str = "group.input";
    pub const GROUP_OUTPUT: &str = "group.output";

    pub const VALUE_FLOAT: &str = "value.float";
    pub const VALUE_INT: &str = "value.int";

    pub const MATH_ADD: &str = "math.add";
    pub const MATH_SUB: &str = "math.sub";
    pub const MATH_MUL: &str = "math.mul";
    pub const MATH_DIV: &str = "math.div";
    pub const MATH_POW: &str = "math.pow";
    pub const MATH_SIN: &str = "math.sin";
    pub const MATH_COS: &str = "math.cos";
    pub const MATH_EXP: &str = "math.exp";
    pub const MATH_ABS: &str = "math.abs";
    pub const MATH_SQRT: &str = "math.sqrt";
    pub const MATH_TANH: &str = "math.tanh";
    pub const MATH_CLAMP: &str = "math.clamp";
    pub const MATH_MAP_RANGE: &str = "math.map_range";
    pub const MATH_SELECT: &str = "math.select";

    pub const OSC_SINE: &str = "osc.sine";
    pub const OSC_SAW: &str = "osc.saw";
    pub const OSC_SQUARE: &str = "osc.square";
    pub const OSC_TRIANGLE: &str = "osc.triangle";
    pub const OSC_NOISE: &str = "osc.noise";
    pub const ENV_ADSR: &str = "env.adsr";
    pub const ENV_FOLLOWER: &str = "env.follower";
    pub const FILTER_BIQUAD_LOWPASS: &str = "filter.biquad.lowpass";
    pub const FILTER_BIQUAD_HIGHPASS: &str = "filter.biquad.highpass";
    pub const FILTER_BIQUAD_BANDPASS: &str = "filter.biquad.bandpass";
    pub const FILTER_BIQUAD_NOTCH: &str = "filter.biquad.notch";
    pub const FILTER_BIQUAD_PEAKING: &str = "filter.biquad.peaking";
    pub const FILTER_BIQUAD_LOWSHELF: &str = "filter.biquad.lowshelf";
    pub const FILTER_BIQUAD_HIGHSHELF: &str = "filter.biquad.highshelf";
    pub const FILTER_BIQUAD_ALLPASS: &str = "filter.biquad.allpass";
    pub const DYNAMICS_COMPRESSOR: &str = "dynamics.compressor";
    pub const DYNAMICS_LIMITER: &str = "dynamics.limiter";
    pub const DYNAMICS_GATE: &str = "dynamics.gate";
    pub const DYNAMICS_BITCRUSH: &str = "dynamics.bitcrush";
    pub const DELAY_STEREO: &str = "delay.stereo";
    pub const BUFFER_SAMPLE: &str = "buffer.sample";
    pub const STEREO_PAN: &str = "stereo.pan";
    pub const STEREO_MIX: &str = "stereo.mix";
    pub const STEREO_GAIN: &str = "stereo.gain";
    pub const STEREO_WIDTH: &str = "stereo.width";
    pub const STEREO_FROM_MONO: &str = "stereo.from_mono";
    pub const MONO_TO_STEREO_SPLIT: &str = "mono.to_stereo_split";

    pub const ZONE_REPEAT_INPUT: &str = "zone.repeat.input";
    pub const ZONE_REPEAT_OUTPUT: &str = "zone.repeat.output";
    pub const NODE_GROUP: &str = "node.group";
}

const fn spec(
    id: &'static str,
    name: &'static str,
    category: Cat,
    inputs: &'static [PortSpecRef],
    outputs: &'static [PortSpecRef],
) -> NodeTypeSpec {
    NodeTypeSpec {
        id,
        name,
        category,
        inputs,
        outputs,
    }
}

/// Aurtrack v1 统一节点类型静态目录（覆盖音频流与声部合成的单套原语集）。
const NODE_REGISTRY: &[NodeTypeSpec] = &[
    // 输入与上下文
    spec(nt::NOTE_INPUT, "音符输入", Cat::Input, p::EMPTY, p::NOTE),
    spec(
        nt::NOTE_SEPARATE,
        "音符拆解",
        Cat::Input,
        p::NOTE,
        p::NOTE_SEP_OUT,
    ),
    spec(nt::AUDIO_INPUT, "音频输入", Cat::Input, p::EMPTY, p::STEREO),
    spec(
        nt::IO_SIDECHAIN_IN,
        "侧链输入",
        Cat::Input,
        p::EMPTY,
        p::STEREO_OUT,
    ),
    spec(
        nt::IO_PITCH_BEND,
        "弯音轮输入",
        Cat::Input,
        p::EMPTY,
        p::PITCH_BEND_OUT,
    ),
    spec(
        nt::IO_MIDI_CC,
        "MIDI CC 输入",
        Cat::Input,
        p::MIDI_CC_IN,
        p::MIDI_CC_OUT,
    ),
    spec(
        nt::AUDIO_OUTPUT,
        "音频输出",
        Cat::Output,
        p::STEREO,
        p::EMPTY,
    ),
    spec(nt::GROUP_INPUT, "组输入", Cat::Group, p::EMPTY, p::EMPTY),
    spec(nt::GROUP_OUTPUT, "组输出", Cat::Group, p::EMPTY, p::EMPTY),
    // 常量与控制
    spec(
        nt::VALUE_FLOAT,
        "浮点常量",
        Cat::Input,
        p::VAL_F64_IN,
        p::VAL_F64_OUT,
    ),
    spec(
        nt::VALUE_INT,
        "整数常量",
        Cat::Input,
        p::VAL_INT_IN,
        p::VAL_INT_OUT,
    ),
    // 数学原语
    spec(
        nt::MATH_ADD,
        "加法",
        Cat::Math,
        p::MATH_AB_ZERO,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_SUB,
        "减法",
        Cat::Math,
        p::MATH_AB_ZERO,
        p::CTRL_OUT,
    ),
    spec(nt::MATH_MUL, "乘法", Cat::Math, p::MATH_AB_ONE, p::CTRL_OUT),
    spec(nt::MATH_DIV, "除法", Cat::Math, p::MATH_DIV_IN, p::CTRL_OUT),
    spec(
        nt::MATH_POW,
        "幂运算",
        Cat::Math,
        p::MATH_POW_IN,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_SIN,
        "正弦",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_COS,
        "余弦",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_EXP,
        "自然指数",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_ABS,
        "绝对值",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_SQRT,
        "平方根",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_TANH,
        "双曲正切 / 软削波",
        Cat::Math,
        p::MATH_UNARY_X,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_CLAMP,
        "范围钳制",
        Cat::Math,
        p::MATH_CLAMP_IN,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_MAP_RANGE,
        "区间映射",
        Cat::Math,
        p::MATH_MAP_IN,
        p::CTRL_OUT,
    ),
    spec(
        nt::MATH_SELECT,
        "条件选择",
        Cat::Math,
        p::MATH_SEL_IN,
        p::CTRL_OUT,
    ),
    // 信号原语
    spec(
        nt::OSC_SINE,
        "正弦振荡器",
        Cat::Oscillator,
        p::OSC_TONE_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::OSC_SAW,
        "锯齿波振荡器",
        Cat::Oscillator,
        p::OSC_TONE_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::OSC_SQUARE,
        "方波/脉冲振荡器",
        Cat::Oscillator,
        p::OSC_SQUARE_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::OSC_TRIANGLE,
        "三角波振荡器",
        Cat::Oscillator,
        p::OSC_TONE_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::OSC_NOISE,
        "白噪声源",
        Cat::Oscillator,
        p::OSC_NOISE_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::ENV_ADSR,
        "ADSR 包络",
        Cat::Envelope,
        p::ADSR_IN,
        p::CTRL_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_LOWPASS,
        "二阶低通滤波器",
        Cat::Filter,
        p::FILTER_LP_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_HIGHPASS,
        "二阶高通滤波器",
        Cat::Filter,
        p::FILTER_HP_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_BANDPASS,
        "二阶带通滤波器",
        Cat::Filter,
        p::FILTER_BP_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_NOTCH,
        "二阶陷波滤波器",
        Cat::Filter,
        p::FILTER_NOTCH_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_PEAKING,
        "二阶峰值均衡",
        Cat::Filter,
        p::FILTER_PEAKING_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_LOWSHELF,
        "二阶低架均衡",
        Cat::Filter,
        p::FILTER_LOWSHELF_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_HIGHSHELF,
        "二阶高架均衡",
        Cat::Filter,
        p::FILTER_HIGHSHELF_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::FILTER_BIQUAD_ALLPASS,
        "全通滤波器",
        Cat::Filter,
        p::FILTER_ALLPASS_IN,
        p::MONO_OUT,
    ),
    spec(
        nt::ENV_FOLLOWER,
        "包络跟随器",
        Cat::Dynamics,
        p::ENV_FOLLOWER_IN,
        p::CTRL_OUT,
    ),
    spec(
        nt::DYNAMICS_COMPRESSOR,
        "立体声压缩器",
        Cat::Dynamics,
        p::COMPRESSOR_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::DYNAMICS_LIMITER,
        "立体声限制器",
        Cat::Dynamics,
        p::LIMITER_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::DYNAMICS_GATE,
        "立体声噪声门",
        Cat::Dynamics,
        p::GATE_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::DYNAMICS_BITCRUSH,
        "立体声降采样破碎",
        Cat::Dynamics,
        p::BITCRUSH_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::DELAY_STEREO,
        "立体声反馈延迟",
        Cat::Delay,
        p::DELAY_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::BUFFER_SAMPLE,
        "采样回放器",
        Cat::Sampler,
        p::SAMPLE_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::STEREO_PAN,
        "立体声声像",
        Cat::Routing,
        p::PAN_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::STEREO_MIX,
        "立体声混合器",
        Cat::Routing,
        p::MIX_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::STEREO_GAIN,
        "立体声增益",
        Cat::Routing,
        p::GAIN_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::STEREO_WIDTH,
        "立体声宽度",
        Cat::Routing,
        p::STEREO_WIDTH_IN,
        p::STEREO_OUT,
    ),
    spec(
        nt::STEREO_FROM_MONO,
        "单声道转立体声",
        Cat::Routing,
        p::MONO,
        p::STEREO_OUT,
    ),
    spec(
        nt::MONO_TO_STEREO_SPLIT,
        "立体声拆分",
        Cat::Routing,
        p::STEREO,
        p::SPLIT_OUT,
    ),
    // 显式循环与节点组
    spec(
        nt::ZONE_REPEAT_INPUT,
        "重复区入口",
        Cat::Zone,
        p::EMPTY,
        p::REPEAT_IN_OUT,
    ),
    spec(
        nt::ZONE_REPEAT_OUTPUT,
        "重复区出口",
        Cat::Zone,
        p::EMPTY,
        p::EMPTY,
    ),
    spec(nt::NODE_GROUP, "节点组实例", Cat::Group, p::EMPTY, p::EMPTY),
];

/// 返回统一节点目录中的全部静态节点规范。
pub fn all_node_types() -> &'static [NodeTypeSpec] {
    NODE_REGISTRY
}

/// 按稳定 `type_id` 查询静态节点规范。
pub fn find_node_type(type_id: &str) -> Option<&'static NodeTypeSpec> {
    NODE_REGISTRY.iter().find(|entry| entry.id == type_id)
}

/// 导出可序列化的完整节点类型信息列表（支持 JSON Schema 内省）。
pub fn all_node_type_infos() -> Vec<NodeTypeInfo> {
    NODE_REGISTRY
        .iter()
        .copied()
        .map(NodeTypeSpec::to_info)
        .collect()
}
