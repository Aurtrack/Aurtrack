use aurtrack_graph::{Node, node_types};

use super::lower::LowerCtx;
use crate::DspError;
use crate::ir::{BiquadMode, IrOp, OscKind, ValType};

/// 降级有状态信号源、包络、滤波器、延迟与采样回放节点。
pub(super) fn lower_signal_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::OSC_SINE
        | node_types::OSC_SAW
        | node_types::OSC_NOISE
        | node_types::ENV_ADSR => lower_osc_or_env(ctx, node),
        node_types::FILTER_BIQUAD_LOWPASS
        | node_types::FILTER_BIQUAD_HIGHPASS
        | node_types::DELAY_STEREO
        | node_types::BUFFER_SAMPLE => lower_filter_delay_sample(ctx, node),
        other => Err(DspError::UnsupportedNodeType {
            node: node.id.clone(),
            node_type: other.to_owned(),
        }),
    }
}

fn lower_osc_or_env(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    let id = match node.type_id.as_str() {
        node_types::OSC_SINE | node_types::OSC_SAW => {
            if node.bypassed {
                ctx.builder.emit_const(ctx.out, 0.0)
            } else {
                let freq = ctx.read_scalar(node, "freq", 440.0)?;
                let phase = ctx.read_scalar(node, "phase", 0.0)?;
                let kind = if node.type_id == node_types::OSC_SINE {
                    OscKind::Sine
                } else {
                    OscKind::Saw
                };
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::OscTone {
                        kind,
                        freq,
                        phase,
                        state_slot: 0,
                    },
                )
            }
        },
        node_types::OSC_NOISE => {
            if node.bypassed {
                ctx.builder.emit_const(ctx.out, 0.0)
            } else {
                let seed = ctx.read_scalar(node, "seed", 1.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::OscNoise {
                        seed,
                        state_slot: 0,
                    },
                )
            }
        },
        node_types::ENV_ADSR => {
            let gate = ctx.read_scalar(node, "gate", 0.0)?;
            if node.bypassed {
                gate
            } else {
                let attack = ctx.read_scalar(node, "attack", 0.01)?;
                let decay = ctx.read_scalar(node, "decay", 0.15)?;
                let sustain = ctx.read_scalar(node, "sustain", 0.7)?;
                let release = ctx.read_scalar(node, "release", 0.25)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::EnvAdsr {
                        gate,
                        attack,
                        decay,
                        sustain,
                        release,
                        state_slot: 0,
                    },
                )
            }
        },
        other => {
            return Err(DspError::UnsupportedNodeType {
                node: node.id.clone(),
                node_type: other.to_owned(),
            });
        },
    };
    ctx.set_scalar(node, "out", id);
    Ok(())
}

fn lower_filter_delay_sample(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::FILTER_BIQUAD_LOWPASS | node_types::FILTER_BIQUAD_HIGHPASS => {
            let audio = ctx.read_scalar(node, "audio", 0.0)?;
            let id = if node.bypassed {
                audio
            } else {
                let is_lp = node.type_id == node_types::FILTER_BIQUAD_LOWPASS;
                let default_cutoff = if is_lp { 2000.0 } else { 120.0 };
                let cutoff = ctx.read_scalar(node, "cutoff", default_cutoff)?;
                let q = ctx.read_scalar(node, "q", 0.707)?;
                let mode = if is_lp {
                    BiquadMode::Lowpass
                } else {
                    BiquadMode::Highpass
                };
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::Biquad {
                        mode,
                        audio,
                        cutoff,
                        q,
                        state_slot: 0,
                    },
                )
            };
            ctx.set_scalar(node, "out", id);
        },
        node_types::DELAY_STEREO => {
            let audio = ctx.read_stereo(node, "audio")?;
            let id = if node.bypassed {
                audio
            } else {
                let time_ms = ctx.read_scalar(node, "time_ms", 250.0)?;
                let feedback = ctx.read_scalar(node, "feedback", 0.35)?;
                let mix = ctx.read_scalar(node, "mix", 0.3)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Stereo,
                    IrOp::DelayStereo {
                        audio,
                        time_ms,
                        feedback,
                        mix,
                        state_slot: 0,
                    },
                )
            };
            ctx.set_stereo(node, "out", id);
        },
        node_types::BUFFER_SAMPLE => {
            let id = if node.bypassed {
                ctx.builder.emit_zero_stereo(ctx.out)
            } else {
                let sample_slot = ctx.builder.bind_sample(node)?;
                let gate = ctx.read_scalar(node, "gate", 0.0)?;
                let pitch_hz = ctx.read_scalar(node, "pitch_hz", 261.625_565)?;
                let root_hz = ctx.read_scalar(node, "root_hz", 261.625_565)?;
                let gain = ctx.read_scalar(node, "gain", 1.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Stereo,
                    IrOp::BufferSample {
                        gate,
                        pitch_hz,
                        root_hz,
                        gain,
                        sample_slot,
                        state_slot: 0,
                    },
                )
            };
            ctx.set_stereo(node, "out", id);
        },
        other => {
            return Err(DspError::UnsupportedNodeType {
                node: node.id.clone(),
                node_type: other.to_owned(),
            });
        },
    }
    Ok(())
}

/// 降级立体声声像、混音、增益、单转双与双拆单路由节点。
pub(super) fn lower_routing_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::STEREO_PAN => {
            let audio = ctx.read_scalar(node, "audio", 0.0)?;
            let id = if node.bypassed {
                ctx.builder
                    .emit(ctx.out, ValType::Stereo, IrOp::StereoFromMono { audio })
            } else {
                let pan = ctx.read_scalar(node, "pan", 0.0)?;
                ctx.builder
                    .emit(ctx.out, ValType::Stereo, IrOp::StereoPan { audio, pan })
            };
            ctx.set_stereo(node, "out", id);
        },
        node_types::STEREO_MIX => {
            let inputs = ctx.read_multi_stereo(node, "audio")?;
            let id = if inputs.is_empty() {
                ctx.builder.emit_zero_stereo(ctx.out)
            } else {
                ctx.builder
                    .emit(ctx.out, ValType::Stereo, IrOp::StereoMix { inputs })
            };
            ctx.set_stereo(node, "out", id);
        },
        node_types::STEREO_GAIN => {
            let audio = ctx.read_stereo(node, "audio")?;
            let id = if node.bypassed {
                audio
            } else {
                let gain = ctx.read_scalar(node, "gain", 1.0)?;
                ctx.builder
                    .emit(ctx.out, ValType::Stereo, IrOp::StereoGain { audio, gain })
            };
            ctx.set_stereo(node, "out", id);
        },
        node_types::STEREO_FROM_MONO => {
            let audio = ctx.read_scalar(node, "audio", 0.0)?;
            let id = ctx
                .builder
                .emit(ctx.out, ValType::Stereo, IrOp::StereoFromMono { audio });
            ctx.set_stereo(node, "out", id);
        },
        node_types::MONO_TO_STEREO_SPLIT => {
            let audio = ctx.read_stereo(node, "audio")?;
            let left = ctx
                .builder
                .emit(ctx.out, ValType::Scalar, IrOp::StereoSplitLeft { audio });
            let right =
                ctx.builder
                    .emit(ctx.out, ValType::Scalar, IrOp::StereoSplitRight { audio });
            ctx.set_scalar(node, "left", left);
            ctx.set_scalar(node, "right", right);
        },
        other => {
            return Err(DspError::UnsupportedNodeType {
                node: node.id.clone(),
                node_type: other.to_owned(),
            });
        },
    }
    Ok(())
}
