use aurtrack_graph::{Node, node_types};

use super::lower::LowerCtx;
use crate::DspError;
use crate::ir::{BiquadMode, IrOp, OscKind, ValType};

/// 降级有状态信号源、包络、滤波器、动态处理、延迟与采样回放节点。
pub(super) fn lower_signal_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    match node.type_id.as_str() {
        node_types::OSC_SINE
        | node_types::OSC_SAW
        | node_types::OSC_SQUARE
        | node_types::OSC_TRIANGLE
        | node_types::OSC_NOISE
        | node_types::ENV_ADSR
        | node_types::ENV_FOLLOWER => lower_osc_or_env(ctx, node),
        node_types::FILTER_BIQUAD_LOWPASS
        | node_types::FILTER_BIQUAD_HIGHPASS
        | node_types::FILTER_BIQUAD_BANDPASS
        | node_types::FILTER_BIQUAD_NOTCH
        | node_types::FILTER_BIQUAD_PEAKING
        | node_types::FILTER_BIQUAD_LOWSHELF
        | node_types::FILTER_BIQUAD_HIGHSHELF
        | node_types::FILTER_BIQUAD_ALLPASS => lower_biquad_node(ctx, node),
        node_types::DYNAMICS_COMPRESSOR
        | node_types::DYNAMICS_LIMITER
        | node_types::DYNAMICS_GATE
        | node_types::DYNAMICS_BITCRUSH
        | node_types::DELAY_STEREO
        | node_types::BUFFER_SAMPLE => lower_stereo_dsp_node(ctx, node),
        other => Err(DspError::UnsupportedNodeType {
            node: node.id.clone(),
            node_type: other.to_owned(),
        }),
    }
}

fn lower_osc_or_env(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    let id = match node.type_id.as_str() {
        node_types::OSC_SINE
        | node_types::OSC_SAW
        | node_types::OSC_SQUARE
        | node_types::OSC_TRIANGLE => {
            if node.bypassed {
                ctx.builder.emit_const(ctx.out, 0.0)
            } else {
                let freq = ctx.read_scalar(node, "freq", 440.0)?;
                let phase = ctx.read_scalar(node, "phase", 0.0)?;
                let (kind, pulse_width) = match node.type_id.as_str() {
                    node_types::OSC_SINE => (OscKind::Sine, ctx.builder.emit_const(ctx.out, 0.5)),
                    node_types::OSC_SAW => (OscKind::Saw, ctx.builder.emit_const(ctx.out, 0.5)),
                    node_types::OSC_SQUARE => {
                        (OscKind::Square, ctx.read_scalar(node, "pulse_width", 0.5)?)
                    },
                    _ => (OscKind::Triangle, ctx.builder.emit_const(ctx.out, 0.5)),
                };
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::OscTone {
                        kind,
                        freq,
                        phase,
                        pulse_width,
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
        node_types::ENV_FOLLOWER => {
            if node.bypassed {
                ctx.builder.emit_const(ctx.out, 0.0)
            } else {
                let audio = ctx.read_scalar(node, "audio", 0.0)?;
                let attack_ms = ctx.read_scalar(node, "attack_ms", 10.0)?;
                let release_ms = ctx.read_scalar(node, "release_ms", 100.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Scalar,
                    IrOp::EnvFollower {
                        audio,
                        attack_ms,
                        release_ms,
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

fn lower_biquad_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    let audio = ctx.read_scalar(node, "audio", 0.0)?;
    let id = if node.bypassed {
        audio
    } else {
        let (mode, default_cutoff, default_q, has_gain_db) = match node.type_id.as_str() {
            node_types::FILTER_BIQUAD_LOWPASS => (BiquadMode::Lowpass, 2000.0, 0.707, false),
            node_types::FILTER_BIQUAD_HIGHPASS => (BiquadMode::Highpass, 120.0, 0.707, false),
            node_types::FILTER_BIQUAD_BANDPASS => (BiquadMode::Bandpass, 1000.0, 1.0, false),
            node_types::FILTER_BIQUAD_NOTCH => (BiquadMode::Notch, 1000.0, 2.0, false),
            node_types::FILTER_BIQUAD_PEAKING => (BiquadMode::Peaking, 1000.0, 1.0, true),
            node_types::FILTER_BIQUAD_LOWSHELF => (BiquadMode::LowShelf, 200.0, 0.707, true),
            node_types::FILTER_BIQUAD_HIGHSHELF => (BiquadMode::HighShelf, 4000.0, 0.707, true),
            node_types::FILTER_BIQUAD_ALLPASS => (BiquadMode::Allpass, 1000.0, 0.707, false),
            other => {
                return Err(DspError::UnsupportedNodeType {
                    node: node.id.clone(),
                    node_type: other.to_owned(),
                });
            },
        };
        let cutoff = ctx.read_scalar(node, "cutoff", default_cutoff)?;
        let q = ctx.read_scalar(node, "q", default_q)?;
        let gain_db = if has_gain_db {
            ctx.read_scalar(node, "gain_db", 0.0)?
        } else {
            ctx.builder.emit_const(ctx.out, 0.0)
        };
        ctx.builder.emit(
            ctx.out,
            ValType::Scalar,
            IrOp::Biquad {
                mode,
                audio,
                cutoff,
                q,
                gain_db,
                state_slot: 0,
            },
        )
    };
    ctx.set_scalar(node, "out", id);
    Ok(())
}

fn lower_stereo_dsp_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<(), DspError> {
    let id = match node.type_id.as_str() {
        node_types::DYNAMICS_COMPRESSOR => {
            let audio = ctx.read_stereo(node, "audio")?;
            if node.bypassed {
                audio
            } else {
                let sidechain = ctx.read_optional_stereo(node, "sidechain")?;
                let threshold_db = ctx.read_scalar(node, "threshold_db", -18.0)?;
                let ratio = ctx.read_scalar(node, "ratio", 4.0)?;
                let attack_ms = ctx.read_scalar(node, "attack_ms", 10.0)?;
                let release_ms = ctx.read_scalar(node, "release_ms", 120.0)?;
                let knee_db = ctx.read_scalar(node, "knee_db", 6.0)?;
                let makeup_db = ctx.read_scalar(node, "makeup_db", 0.0)?;
                ctx.builder.emit(
                    ctx.out,
                    ValType::Stereo,
                    IrOp::CompressorStereo {
                        audio,
                        sidechain,
                        threshold_db,
                        ratio,
                        attack_ms,
                        release_ms,
                        knee_db,
                        makeup_db,
                        state_slot: 0,
                    },
                )
            }
        },
        node_types::DYNAMICS_LIMITER => lower_limiter_node(ctx, node)?,
        node_types::DYNAMICS_GATE => lower_gate_node(ctx, node)?,
        node_types::DYNAMICS_BITCRUSH => lower_bitcrush_node(ctx, node)?,
        node_types::DELAY_STEREO => {
            let audio = ctx.read_stereo(node, "audio")?;
            if node.bypassed {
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
            }
        },
        node_types::BUFFER_SAMPLE => {
            if node.bypassed {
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
            }
        },
        other => {
            return Err(DspError::UnsupportedNodeType {
                node: node.id.clone(),
                node_type: other.to_owned(),
            });
        },
    };
    ctx.set_stereo(node, "out", id);
    Ok(())
}

fn lower_limiter_node(
    ctx: &mut LowerCtx<'_, '_>,
    node: &Node,
) -> Result<crate::ir::ValId, DspError> {
    let audio = ctx.read_stereo(node, "audio")?;
    if node.bypassed {
        return Ok(audio);
    }
    let drive_db = ctx.read_scalar(node, "drive_db", 0.0)?;
    let ceiling_db = ctx.read_scalar(node, "ceiling_db", -1.0)?;
    let release_ms = ctx.read_scalar(node, "release_ms", 80.0)?;
    Ok(ctx.builder.emit(
        ctx.out,
        ValType::Stereo,
        IrOp::Limiter {
            audio,
            drive_db,
            ceiling_db,
            release_ms,
            state_slot: 0,
        },
    ))
}

fn lower_gate_node(ctx: &mut LowerCtx<'_, '_>, node: &Node) -> Result<crate::ir::ValId, DspError> {
    let audio = ctx.read_stereo(node, "audio")?;
    if node.bypassed {
        return Ok(audio);
    }
    let sidechain = ctx.read_optional_stereo(node, "sidechain")?;
    let threshold_db = ctx.read_scalar(node, "threshold_db", -40.0)?;
    let ratio = ctx.read_scalar(node, "ratio", 10.0)?;
    let attack_ms = ctx.read_scalar(node, "attack_ms", 2.0)?;
    let hold_ms = ctx.read_scalar(node, "hold_ms", 40.0)?;
    let release_ms = ctx.read_scalar(node, "release_ms", 120.0)?;
    let range_db = ctx.read_scalar(node, "range_db", -60.0)?;
    Ok(ctx.builder.emit(
        ctx.out,
        ValType::Stereo,
        IrOp::Gate {
            audio,
            sidechain,
            threshold_db,
            ratio,
            attack_ms,
            hold_ms,
            release_ms,
            range_db,
            state_slot: 0,
        },
    ))
}

fn lower_bitcrush_node(
    ctx: &mut LowerCtx<'_, '_>,
    node: &Node,
) -> Result<crate::ir::ValId, DspError> {
    let audio = ctx.read_stereo(node, "audio")?;
    if node.bypassed {
        return Ok(audio);
    }
    let bits = ctx.read_scalar(node, "bits", 12.0)?;
    let downsample = ctx.read_scalar(node, "downsample", 4.0)?;
    let mix = ctx.read_scalar(node, "mix", 1.0)?;
    Ok(ctx.builder.emit(
        ctx.out,
        ValType::Stereo,
        IrOp::Bitcrush {
            audio,
            bits,
            downsample,
            mix,
            state_slot: 0,
        },
    ))
}

/// 降级立体声声像、混音、增益、宽度、单转双与双拆单路由节点。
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
        node_types::STEREO_WIDTH => {
            let audio = ctx.read_stereo(node, "audio")?;
            let id = if node.bypassed {
                audio
            } else {
                let width = ctx.read_scalar(node, "width", 1.0)?;
                ctx.builder
                    .emit(ctx.out, ValType::Stereo, IrOp::StereoWidth { audio, width })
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
