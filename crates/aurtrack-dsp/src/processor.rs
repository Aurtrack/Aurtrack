use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{
    BlockProcessor, CoreError, DEFAULT_BLOCK_SIZE, EventBuffer, GroupId, Latency, NoteEvent,
    ParameterDescriptor, ProcessContext, SampleRate, StereoSlice, StereoSliceMut,
};
use aurtrack_graph::{NodeGraph, NodeGroup};

use crate::compiler::{compile_graph_ir, compile_group_ir};
use crate::eval::{EvalContext, VoiceContext, evaluate_subblock};
use crate::ir::{CompileOptions, CompiledGraph};
use crate::jit_abi::{SubblockBackend, invoke_backend};
use crate::math::sanitize_f32;
use crate::state::{
    EvalBuffers, InstanceState, MAX_POLYPHONY, MIN_POLYPHONY, ParamBlockBuffers, VoiceAllocator,
};
use crate::{DspError, SampleBank};

/// 内部运行态：按乐器/效果器区分复音声部池或单实例状态（处理器独占，零锁零 `UnsafeCell`）。
#[derive(Debug)]
enum RuntimeState {
    Instrument(VoiceAllocator),
    Effect(Box<InstanceState>),
}

/// Aurtrack v1 统一的透明节点图立体声块处理器（同时支持复音乐器与立体声效果器）。
#[derive(Debug)]
pub struct CompiledGroupProcessor {
    compiled: Arc<CompiledGraph>,
    backend: Option<Arc<dyn SubblockBackend>>,
    runtime: RuntimeState,
    buffers: EvalBuffers,
    params: ParamBlockBuffers,
    midi_cc: [f32; 128],
    pitch_bend: f32,
    sample_rate: SampleRate,
    polyphony: u16,
}

/// 将任意合法 `NodeGroup` 以默认全优化配置编译为实时 `CompiledGroupProcessor`。
pub fn compile_group(
    group: &NodeGroup,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    polyphony: u16,
) -> Result<CompiledGroupProcessor, DspError> {
    compile_group_with_options(
        group,
        groups,
        samples,
        polyphony,
        CompileOptions::optimized(),
    )
}

/// 使用自定义编译优化选项将 `NodeGroup` 编译为 `CompiledGroupProcessor`。
pub fn compile_group_with_options(
    group: &NodeGroup,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    polyphony: u16,
    options: CompileOptions,
) -> Result<CompiledGroupProcessor, DspError> {
    let compiled = compile_group_ir(group, groups, samples, options)?;
    CompiledGroupProcessor::from_compiled(compiled, polyphony)
}

/// 将任意合法顶层 `NodeGraph`（含 `audio.output`）以默认全优化配置编译为 `CompiledGroupProcessor`。
pub fn compile_graph(
    graph: &NodeGraph,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    polyphony: u16,
) -> Result<CompiledGroupProcessor, DspError> {
    compile_graph_with_options(
        graph,
        groups,
        samples,
        polyphony,
        CompileOptions::optimized(),
    )
}

/// 使用自定义编译优化选项将顶层 `NodeGraph` 编译为 `CompiledGroupProcessor`。
pub fn compile_graph_with_options(
    graph: &NodeGraph,
    groups: &BTreeMap<GroupId, NodeGroup>,
    samples: &SampleBank,
    polyphony: u16,
    options: CompileOptions,
) -> Result<CompiledGroupProcessor, DspError> {
    let compiled = compile_graph_ir(graph, groups, samples, options)?;
    CompiledGroupProcessor::from_compiled(compiled, polyphony)
}

impl CompiledGroupProcessor {
    /// 由已编译的 `CompiledGraph` 构造实时块处理器并预分配默认采样率运行态。
    pub fn from_compiled(compiled: CompiledGraph, polyphony: u16) -> Result<Self, DspError> {
        if !(MIN_POLYPHONY..=MAX_POLYPHONY).contains(&polyphony) {
            return Err(DspError::InvalidPolyphony {
                requested: polyphony,
                min: MIN_POLYPHONY,
                max: MAX_POLYPHONY,
            });
        }

        let sample_rate = SampleRate::DEFAULT;
        let runtime = allocate_runtime(&compiled, polyphony, sample_rate);
        let buffers = EvalBuffers::allocate(compiled.total_buffer_slots(), compiled.num_values());
        let params = ParamBlockBuffers::new(&compiled.parameters, sample_rate);

        Ok(Self {
            compiled: Arc::new(compiled),
            backend: None,
            runtime,
            buffers,
            params,
            midi_cc: [0.0; 128],
            pitch_bend: 0.0,
            sample_rate,
            polyphony,
        })
    }

    /// 批量设置初始参数覆盖（同步更新当前值与目标值，避免首块启动滑音）。
    pub fn set_initial_params<I, K, V>(&mut self, overrides: I) -> Result<(), DspError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: Borrow<f64>,
    {
        for (key, value) in overrides {
            self.set_param_by_key(key.as_ref(), *value.borrow())?;
        }
        Ok(())
    }

    /// 按参数键直接设置初始/静态参数值（同步当前值与目标值）。
    pub fn set_param_by_key(&mut self, key: &str, value: f64) -> Result<(), DspError> {
        let Some(param_id) = self.compiled.param_id(key) else {
            return Err(DspError::InvalidParameter {
                key: key.to_owned(),
                reason: "未在节点组公开输入接口中声明该参数".to_owned(),
            });
        };
        self.set_param_by_id(param_id, value)
    }

    /// 按参数编号直接设置初始/静态参数值（同步当前值与目标值）。
    pub fn set_param_by_id(&mut self, param_id: u32, value: f64) -> Result<(), DspError> {
        let Some(desc) = self.compiled.parameters.get(param_id as usize) else {
            return Err(DspError::InvalidParameter {
                key: param_id.to_string(),
                reason: "参数编号超出范围".to_owned(),
            });
        };
        if !value.is_finite() {
            return Err(DspError::InvalidParameter {
                key: desc.key.clone(),
                reason: format!("参数值不是有限数：{value}"),
            });
        }
        if value < desc.min || value > desc.max {
            return Err(DspError::InvalidParameter {
                key: desc.key.clone(),
                reason: format!("参数值 {value} 超出声明范围 [{}, {}]", desc.min, desc.max),
            });
        }
        self.params.set_initial(param_id as usize, value);
        Ok(())
    }

    /// 按参数键查询稳定 `param_id`。
    pub fn param_id(&self, key: &str) -> Option<u32> {
        self.compiled.param_id(key)
    }

    /// 查询指定参数当前目标值。
    pub fn param_value(&self, param_id: u32) -> Option<f64> {
        self.params.current_value(param_id)
    }

    /// 查询当前仍在发声（含释音阶段）的活跃复音声部数；效果器恒返回 0。
    pub fn active_voices(&self) -> usize {
        match &self.runtime {
            RuntimeState::Instrument(allocator) => allocator.active_count(),
            RuntimeState::Effect(_) => 0,
        }
    }

    /// 查询已配置的复音上限（效果器返回 0）。
    pub fn polyphony(&self) -> usize {
        match &self.runtime {
            RuntimeState::Instrument(allocator) => allocator.polyphony(),
            RuntimeState::Effect(_) => 0,
        }
    }

    /// 挂载或清除自定义子块求值后端；传入 `None` 时回退为内置安全解释器。
    #[must_use]
    pub fn with_backend(mut self, backend: Option<Arc<dyn SubblockBackend>>) -> Self {
        self.backend = backend;
        self
    }

    pub fn is_instrument(&self) -> bool {
        self.compiled.is_instrument
    }

    /// 查询当前处理器对应的节点图是否使用了外部侧链输入（`io.sidechain_in`）。
    pub fn has_sidechain_input(&self) -> bool {
        self.compiled.has_sidechain_input()
    }

    /// 返回共享只读的已编译 SSA 图句柄（便于外部 JIT 后端零深拷贝引用）。
    pub const fn compiled(&self) -> &Arc<CompiledGraph> {
        &self.compiled
    }

    /// 查询当前处理器是否已挂载自定义子块求值后端。
    pub const fn has_custom_backend(&self) -> bool {
        self.backend.is_some()
    }

    fn apply_events_at(&mut self, offset: usize, events: &EventBuffer) {
        let target_offset = offset as u32;
        for param_ev in events.params() {
            if param_ev.sample_offset == target_offset {
                self.params.set_target_rt(param_ev.param_id, param_ev.value);
            }
        }
        let has_adsr = self.compiled.state_layout.adsrs > 0;
        for note_ev in events.notes() {
            if note_ev.sample_offset() != target_offset {
                continue;
            }
            match *note_ev {
                NoteEvent::ControlChange {
                    controller, value, ..
                } => {
                    let val = if value.is_finite() {
                        value.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    self.midi_cc[(controller & 0x7F) as usize] = val;
                    if controller == 64
                        && let RuntimeState::Instrument(allocator) = &mut self.runtime
                    {
                        allocator.set_sustain(val >= 0.5, has_adsr);
                    }
                },
                NoteEvent::PitchBend { value, .. } => {
                    self.pitch_bend = if value.is_finite() {
                        value.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                },
                NoteEvent::NoteOn {
                    note_id,
                    pitch,
                    velocity,
                    ..
                } => {
                    if let RuntimeState::Instrument(allocator) = &mut self.runtime {
                        allocator.note_on(note_id, pitch, velocity);
                    }
                },
                NoteEvent::NoteOff { note_id, pitch, .. } => {
                    if let RuntimeState::Instrument(allocator) = &mut self.runtime {
                        allocator.note_off(note_id, pitch, has_adsr);
                    }
                },
                NoteEvent::AllNotesOff { .. } => {
                    if let RuntimeState::Instrument(allocator) = &mut self.runtime {
                        allocator.all_notes_off(has_adsr);
                    }
                },
                _ => {},
            }
        }
    }

    fn render_subblock(
        &mut self,
        start: usize,
        end: usize,
        input: StereoSlice<'_>,
        sidechain: Option<StereoSlice<'_>>,
        output: &mut StereoSliceMut<'_>,
    ) {
        let frames = end - start;
        self.params.prepare_subblock(frames);

        let (in_left, in_right) = if input.frames() >= end {
            (&input.left()[start..end], &input.right()[start..end])
        } else {
            (&[][..], &[][..])
        };
        let (sc_left, sc_right) = match sidechain {
            Some(sc) if sc.frames() >= end => (&sc.left()[start..end], &sc.right()[start..end]),
            _ => (&[][..], &[][..]),
        };

        let (out_left_all, out_right_all) = output.channels_mut();
        let out_left = &mut out_left_all[start..end];
        let out_right = &mut out_right_all[start..end];

        match &mut self.runtime {
            RuntimeState::Effect(instance) => {
                let eval_ctx = EvalContext {
                    frames,
                    sample_rate: self.sample_rate,
                    input_left: in_left,
                    input_right: in_right,
                    sidechain_left: sc_left,
                    sidechain_right: sc_right,
                    pitch_bend: self.pitch_bend,
                    midi_cc: &self.midi_cc,
                    params: &self.params,
                    voice: None,
                };
                let (out_off, out_scalar) = if let Some(b) = self.backend.as_deref() {
                    invoke_backend(b, &self.compiled, &eval_ctx, instance, &mut self.buffers)
                } else {
                    evaluate_subblock(&self.compiled, &eval_ctx, instance, &mut self.buffers)
                };
                let (src_l, src_r) = self.buffers.stereo_slot(out_off);
                let mask = if out_scalar { 0 } else { usize::MAX };
                for i in 0..frames {
                    let idx = i & mask;
                    out_left[i] = sanitize_f32(src_l[idx]);
                    out_right[i] = sanitize_f32(src_r[idx]);
                }
            },
            RuntimeState::Instrument(allocator) => {
                out_left.fill(0.0);
                out_right.fill(0.0);
                let has_adsr = self.compiled.state_layout.adsrs > 0;
                let has_delay = self.compiled.state_layout.delays > 0;
                let bend_ratio = if self.pitch_bend == 0.0 {
                    None
                } else {
                    Some(2.0_f64.powf(f64::from(self.pitch_bend) * (2.0 / 12.0)))
                };

                for voice in allocator.voices_mut() {
                    if !voice.active {
                        continue;
                    }
                    let pitch_hz = match bend_ratio {
                        Some(ratio) => sanitize_f32((f64::from(voice.pitch_hz) * ratio) as f32),
                        None => voice.pitch_hz,
                    };
                    let eval_ctx = EvalContext {
                        frames,
                        sample_rate: self.sample_rate,
                        input_left: in_left,
                        input_right: in_right,
                        sidechain_left: sc_left,
                        sidechain_right: sc_right,
                        pitch_bend: self.pitch_bend,
                        midi_cc: &self.midi_cc,
                        params: &self.params,
                        voice: Some(VoiceContext {
                            pitch_hz,
                            velocity: voice.velocity,
                            gate: voice.gate,
                            elapsed_frames: voice.elapsed_frames,
                            note_index: voice.pitch.as_u8(),
                        }),
                    };
                    let st = &mut voice.state;
                    let (out_off, out_scalar) = if let Some(b) = self.backend.as_deref() {
                        invoke_backend(b, &self.compiled, &eval_ctx, st, &mut self.buffers)
                    } else {
                        evaluate_subblock(&self.compiled, &eval_ctx, st, &mut self.buffers)
                    };
                    let (src_l, src_r) = self.buffers.stereo_slot(out_off);
                    voice.mix_subblock(
                        (src_l, src_r),
                        (out_left, out_right),
                        out_scalar,
                        has_adsr,
                        has_delay,
                    );
                }
            },
        }
    }
}

fn allocate_runtime(
    compiled: &CompiledGraph,
    polyphony: u16,
    sample_rate: SampleRate,
) -> RuntimeState {
    if compiled.is_instrument {
        RuntimeState::Instrument(VoiceAllocator::allocate(
            usize::from(polyphony),
            compiled.state_layout,
            sample_rate,
        ))
    } else {
        RuntimeState::Effect(Box::new(InstanceState::allocate(
            compiled.state_layout,
            sample_rate,
        )))
    }
}

fn next_event_boundary(cursor: usize, limit: usize, events: &EventBuffer) -> usize {
    let mut next = limit;
    for note_ev in events.notes() {
        let off = note_ev.sample_offset() as usize;
        if off > cursor && off < next {
            next = off;
        }
    }
    for param_ev in events.params() {
        let off = param_ev.sample_offset as usize;
        if off > cursor && off < next {
            next = off;
        }
    }
    next
}

impl BlockProcessor for CompiledGroupProcessor {
    fn prepare(
        &mut self,
        sample_rate: SampleRate,
        _max_block_frames: usize,
    ) -> Result<(), CoreError> {
        if sample_rate == self.sample_rate {
            self.reset();
        } else {
            self.sample_rate = sample_rate;
            self.runtime = allocate_runtime(&self.compiled, self.polyphony, sample_rate);
            self.params.set_sample_rate(sample_rate);
            self.midi_cc.fill(0.0);
            self.pitch_bend = 0.0;
        }
        self.buffers.clear();
        self.params.snap_all_to_target();
        Ok(())
    }

    fn reset(&mut self) {
        match &mut self.runtime {
            RuntimeState::Instrument(allocator) => allocator.reset(),
            RuntimeState::Effect(instance) => instance.reset(),
        }
        self.midi_cc.fill(0.0);
        self.pitch_bend = 0.0;
        self.buffers.clear();
        self.params.snap_all_to_target();
    }

    fn latency(&self) -> Latency {
        Latency::ZERO
    }

    fn parameters(&self) -> &[ParameterDescriptor] {
        &self.compiled.parameters
    }

    fn process(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError> {
        self.process_with_sidechain(context, input, None, output, events)
    }

    fn process_with_sidechain(
        &mut self,
        context: &ProcessContext,
        input: StereoSlice<'_>,
        sidechain: Option<StereoSlice<'_>>,
        mut output: StereoSliceMut<'_>,
        events: &EventBuffer,
    ) -> Result<(), CoreError> {
        let total_frames = context.frames;
        if total_frames == 0 {
            return Ok(());
        }
        if output.frames() < total_frames {
            return Err(CoreError::BlockSizeExceeded {
                actual: total_frames,
                max: output.frames(),
            });
        }
        if self.compiled.uses_audio_input && input.frames() < total_frames {
            return Err(CoreError::BlockSizeExceeded {
                actual: total_frames,
                max: input.frames(),
            });
        }
        if self.compiled.uses_sidechain_input
            && let Some(sc) = sidechain
            && sc.frames() < total_frames
        {
            return Err(CoreError::BlockSizeExceeded {
                actual: total_frames,
                max: sc.frames(),
            });
        }

        let mut chunk_start = 0usize;
        while chunk_start < total_frames {
            let chunk_end = (chunk_start + DEFAULT_BLOCK_SIZE).min(total_frames);
            let mut cursor = chunk_start;
            while cursor < chunk_end {
                self.apply_events_at(cursor, events);
                let next = next_event_boundary(cursor, chunk_end, events);
                self.render_subblock(cursor, next, input, sidechain, &mut output);
                cursor = next;
            }
            chunk_start = chunk_end;
        }
        Ok(())
    }
}
