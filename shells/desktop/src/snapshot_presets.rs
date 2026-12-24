//! 内置透明预设目录摘要、中文说明与节点组侧链输入探测纯函数辅助层。

use std::collections::BTreeSet;

use aurtrack_core::GroupId;
use aurtrack_doc::{Project, SidechainSource};
use aurtrack_graph::{
    NodeGroup, PRESET_DRUM_KICK, PRESET_DRUM_KIT, PRESET_FX_BITCRUSHER, PRESET_FX_CHORUS,
    PRESET_FX_COMPRESSOR, PRESET_FX_DELAY, PRESET_FX_EQ3, PRESET_FX_GAIN, PRESET_FX_GATE,
    PRESET_FX_LIMITER, PRESET_FX_LOWPASS, PRESET_FX_PHASER, PRESET_FX_REVERB, PRESET_FX_SATURATOR,
    PRESET_FX_SIDECHAIN_COMPRESSOR, PRESET_PIANO_TRANSPARENT, PRESET_SAMPLER_BASIC,
    PRESET_SYNTH_BASIC, PRESET_SYNTH_FM, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD, PRESET_SYNTH_PLUCK,
    builtin_groups, node_types,
};

use crate::dto::{PresetSummaryDto, SidechainSourceDto};

/// 返回全部内置透明乐器与效果器预设目录（乐器在前、效果器在后）。
pub fn built_in_preset_summaries() -> Vec<PresetSummaryDto> {
    let groups = builtin_groups();
    let ordered_ids = [
        PRESET_PIANO_TRANSPARENT,
        PRESET_SYNTH_BASIC,
        PRESET_SYNTH_FM,
        PRESET_SYNTH_LEAD,
        PRESET_SYNTH_PAD,
        PRESET_DRUM_KICK,
        PRESET_DRUM_KIT,
        PRESET_SYNTH_PLUCK,
        PRESET_SAMPLER_BASIC,
        PRESET_FX_EQ3,
        PRESET_FX_COMPRESSOR,
        PRESET_FX_SIDECHAIN_COMPRESSOR,
        PRESET_FX_LIMITER,
        PRESET_FX_GATE,
        PRESET_FX_SATURATOR,
        PRESET_FX_BITCRUSHER,
        PRESET_FX_LOWPASS,
        PRESET_FX_DELAY,
        PRESET_FX_REVERB,
        PRESET_FX_CHORUS,
        PRESET_FX_PHASER,
        PRESET_FX_GAIN,
    ];

    let mut presets = Vec::with_capacity(groups.len());
    for preset_id in ordered_ids {
        if let Some(group) = groups.values().find(|item| item.id.as_str() == preset_id) {
            presets.push(PresetSummaryDto {
                group_id: group.id.as_str().to_owned(),
                name: group.name.clone(),
                description: describe_group(group),
                category: if group.is_instrument {
                    "instrument".to_owned()
                } else {
                    "effect".to_owned()
                },
                node_count: group.graph.nodes.len() as u32,
            });
        }
    }
    presets
}

/// 判断节点组 ID 是否属于 Aurtrack v1 内置透明预设集合。
pub(crate) fn is_builtin_preset_id(id: &str) -> bool {
    matches!(
        id,
        PRESET_PIANO_TRANSPARENT
            | PRESET_SYNTH_BASIC
            | PRESET_SYNTH_FM
            | PRESET_SYNTH_LEAD
            | PRESET_SYNTH_PAD
            | PRESET_DRUM_KICK
            | PRESET_DRUM_KIT
            | PRESET_SYNTH_PLUCK
            | PRESET_SAMPLER_BASIC
            | PRESET_FX_EQ3
            | PRESET_FX_COMPRESSOR
            | PRESET_FX_SIDECHAIN_COMPRESSOR
            | PRESET_FX_LIMITER
            | PRESET_FX_GATE
            | PRESET_FX_SATURATOR
            | PRESET_FX_BITCRUSHER
            | PRESET_FX_LOWPASS
            | PRESET_FX_DELAY
            | PRESET_FX_REVERB
            | PRESET_FX_CHORUS
            | PRESET_FX_PHASER
            | PRESET_FX_GAIN
    )
}

/// 返回节点组的简洁中文功能说明。
pub(crate) fn describe_group(group: &NodeGroup) -> String {
    match group.id.as_str() {
        PRESET_PIANO_TRANSPARENT => "8 阶非谐性泛音重复区钢琴，公开节点原语直出立体声".to_owned(),
        PRESET_SYNTH_BASIC => "锯齿波与失谐副正弦减法合成器，内置低通滤波与 ADSR 包络".to_owned(),
        PRESET_SYNTH_FM => "透明双算子 FM 合成器，包络与力度联动调制指数并驱动载波正弦".to_owned(),
        PRESET_SYNTH_LEAD => {
            "LFO 脉宽调制方波叠加低八度三角波减法主音，配谐振低通与双曲正切染色".to_owned()
        },
        PRESET_SYNTH_PAD => {
            "4 阶重复区失谐锯齿/三角波宽声场铺底，配立体声低通与 M/S 宽度控制".to_owned()
        },
        PRESET_DRUM_KICK => {
            "指数音高扫描正弦主体叠加带通噪声敲击瞬态与软削波驱动的透明合成底鼓".to_owned()
        },
        PRESET_DRUM_KIT => {
            "按 GM 音高分区的透明合成鼓组（底鼓、军鼓、闭镲与开镲），全由公开原语拼装".to_owned()
        },
        PRESET_SYNTH_PLUCK => {
            "5 阶谐波正弦重复区叠加拨片瞬态噪声，配明亮度低通滤波的透明拨弦合成器".to_owned()
        },
        PRESET_SAMPLER_BASIC => "立体声音频采样回放乐器，支持根频映射与包络调制".to_owned(),
        PRESET_FX_EQ3 => "双声道独立三段 RBJ 参数均衡器（低架、中频峰值、高架）".to_owned(),
        PRESET_FX_COMPRESSOR => "立体声联动软拐点前馈压缩器，支持干湿平行混合与补偿增益".to_owned(),
        PRESET_FX_SIDECHAIN_COMPRESSOR => {
            "支持外部轨道或总线侧链触发的立体声压缩器，适用于底鼓闪避与动态避让".to_owned()
        },
        PRESET_FX_LIMITER => {
            "立体声峰值母带限制器，支持输入驱动、输出上限、释放时间与干湿比".to_owned()
        },
        PRESET_FX_GATE => {
            "支持外部侧链触发的立体声噪声门，配备保持时间、衰减深度与干湿比".to_owned()
        },
        PRESET_FX_SATURATOR => {
            "前级增益驱动双声道双曲正切软削波，配高频音色低通滤波与干湿比".to_owned()
        },
        PRESET_FX_BITCRUSHER => {
            "位深量化与降采样破碎效果器，串联双声道音色低通滤波与干湿混合".to_owned()
        },
        PRESET_FX_LOWPASS => "双声道独立二阶低通滤波器，可调截止频率与共振 Q 值".to_owned(),
        PRESET_FX_DELAY => "立体声反馈延迟效果器，支持延迟时间、反馈量与干湿比".to_owned(),
        PRESET_FX_REVERB => "6 阶重复区错峰反馈梳状延迟混响，内置高频低通阻尼与干湿比".to_owned(),
        PRESET_FX_CHORUS => {
            "反相双正弦 LFO 调制双路短延迟合唱效果器，支持速率深度与干湿比".to_owned()
        },
        PRESET_FX_PHASER => {
            "4 阶全通滤波重复区级联反相立体声 LFO 扫频移相器，支持中心频率与共振 Q 值".to_owned()
        },
        PRESET_FX_GAIN => "透明立体声线性增益级，零染色调整轨道与总线电平".to_owned(),
        _ => {
            let role = if group.is_instrument {
                "乐器"
            } else {
                "效果器"
            };
            format!(
                "自定义透明{role}节点组（{} 个节点）",
                group.graph.nodes.len()
            )
        },
    }
}

/// 将文档层 [`SidechainSource`] 转换为前端扁平 [`SidechainSourceDto`]。
pub(crate) fn sidechain_source_to_dto(source: &SidechainSource) -> SidechainSourceDto {
    match source {
        SidechainSource::Track {
            track_id,
            pre_fader,
        } => SidechainSourceDto {
            kind: "track".to_owned(),
            id: track_id.as_str().to_owned(),
            pre_fader: *pre_fader,
        },
        SidechainSource::Bus { bus_id } => SidechainSourceDto {
            kind: "bus".to_owned(),
            id: bus_id.as_str().to_owned(),
            pre_fader: false,
        },
        _ => SidechainSourceDto {
            kind: "unknown".to_owned(),
            id: String::new(),
            pre_fader: false,
        },
    }
}

/// 递归检测指定节点组及其传递嵌套子图是否包含 `io.sidechain_in` 侧链输入原语（防环访问）。
pub(crate) fn group_uses_sidechain(
    project: &Project,
    group_id: &GroupId,
    visited: &mut BTreeSet<GroupId>,
) -> bool {
    if !visited.insert(group_id.clone()) {
        return false;
    }
    let Some(group) = project.groups.get(group_id) else {
        return false;
    };
    for node in group.graph.nodes.values() {
        if node.type_id == node_types::IO_SIDECHAIN_IN {
            return true;
        }
        if node.type_id == node_types::NODE_GROUP
            && let Some(nested_id) = &node.group_ref
            && group_uses_sidechain(project, nested_id, visited)
        {
            return true;
        }
    }
    false
}
