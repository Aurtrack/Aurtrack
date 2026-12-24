use core::mem::{align_of, offset_of, size_of};
use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, MidiPitch, NoteEvent, ParamEvent, SampleRate,
    StereoBlock, Velocity,
};
use aurtrack_graph::{PRESET_FX_REVERB, PRESET_PIANO_TRANSPARENT, builtin_groups};

use super::{TestResult, group_by_id, make_ctx};
use crate::jit_abi::{
    JitCallFrame, JitEvalHost, SLOT_STRIDE_BYTES, SLOT_STRIDE_FLOATS, jit_eval_instr,
};
use crate::{DEFAULT_POLYPHONY, SampleBank, SubblockBackend, ValId, compile_group};

/// 纯安全跳板后端：逐条委托给 `jit_eval_instr`，同时记录调用帧字段观测结果。
#[derive(Debug)]
struct TrampolineBackend {
    instr_count: u32,
    calls: AtomicU32,
    saw_smoothing: AtomicBool,
    saw_audio_in: AtomicBool,
    saw_sidechain_in: AtomicBool,
    saw_note: AtomicBool,
    saw_subblock: AtomicBool,
}

impl TrampolineBackend {
    fn new(instr_count: usize) -> Self {
        Self {
            instr_count: instr_count as u32,
            calls: AtomicU32::new(0),
            saw_smoothing: AtomicBool::new(false),
            saw_audio_in: AtomicBool::new(false),
            saw_sidechain_in: AtomicBool::new(false),
            saw_note: AtomicBool::new(false),
            saw_subblock: AtomicBool::new(false),
        }
    }
}

impl SubblockBackend for TrampolineBackend {
    fn evaluate(&self, frame: &mut JitCallFrame, host: &mut JitEvalHost<'_>) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        #[allow(clippy::used_underscore_binding)]
        {
            assert_eq!(frame._pad, 0);
        }
        assert!(frame.frames as usize <= DEFAULT_BLOCK_SIZE);
        assert!(!frame.slots_ptr.is_null());
        assert!(!frame.is_scalar_ptr.is_null());
        assert!(!frame.midi_cc.is_null());
        assert!(frame.pitch_bend.is_finite());
        if frame.any_smoothing != 0 {
            self.saw_smoothing.store(true, Ordering::Relaxed);
        }
        if frame.has_audio_in != 0 {
            assert!(!frame.audio_in_left.is_null());
            assert!(!frame.audio_in_right.is_null());
            self.saw_audio_in.store(true, Ordering::Relaxed);
        } else {
            assert!(frame.audio_in_left.is_null());
            assert!(frame.audio_in_right.is_null());
        }
        if frame.has_sidechain_in != 0 {
            assert!(!frame.sidechain_in_left.is_null());
            assert!(!frame.sidechain_in_right.is_null());
            self.saw_sidechain_in.store(true, Ordering::Relaxed);
        } else {
            assert!(frame.sidechain_in_left.is_null());
            assert!(frame.sidechain_in_right.is_null());
        }
        if frame.has_note != 0 {
            assert!(frame.note_pitch_hz > 0.0);
            assert!(frame.note_index >= 0);
            assert!(frame.note_elapsed_frames >= 0);
            self.saw_note.store(true, Ordering::Relaxed);
        } else {
            assert_eq!(frame.note_elapsed_frames, 0);
            assert_eq!(frame.note_index, 0);
        }
        if frame.frames < DEFAULT_BLOCK_SIZE as u32 {
            self.saw_subblock.store(true, Ordering::Relaxed);
        }

        let initial_slots = frame.slots_ptr;
        let initial_flags = frame.is_scalar_ptr;
        for idx in 0..self.instr_count {
            jit_eval_instr(frame, host, idx);
            assert_eq!(frame.slots_ptr, initial_slots);
            assert_eq!(frame.is_scalar_ptr, initial_flags);
        }
        // 越界指令索引应安全空操作并保持指针刷新。
        jit_eval_instr(frame, host, u32::MAX);
        assert_eq!(frame.slots_ptr, initial_slots);
        assert_eq!(frame.is_scalar_ptr, initial_flags);
    }
}

#[test]
fn jit_call_frame_offsets_and_compiled_graph_accessors() -> TestResult {
    assert_eq!(SLOT_STRIDE_FLOATS, DEFAULT_BLOCK_SIZE);
    assert_eq!(SLOT_STRIDE_BYTES, DEFAULT_BLOCK_SIZE * 4);
    assert!(align_of::<JitCallFrame>() >= align_of::<*mut f32>());
    assert!(align_of::<JitCallFrame>() >= align_of::<i64>());

    let offsets = [
        offset_of!(JitCallFrame, slots_ptr),
        offset_of!(JitCallFrame, is_scalar_ptr),
        offset_of!(JitCallFrame, params_ptr),
        offset_of!(JitCallFrame, params_scalar_ptr),
        offset_of!(JitCallFrame, audio_in_left),
        offset_of!(JitCallFrame, audio_in_right),
        offset_of!(JitCallFrame, sidechain_in_left),
        offset_of!(JitCallFrame, sidechain_in_right),
        offset_of!(JitCallFrame, midi_cc),
        offset_of!(JitCallFrame, note_elapsed_frames),
        offset_of!(JitCallFrame, note_pitch_hz),
        offset_of!(JitCallFrame, note_velocity),
        offset_of!(JitCallFrame, note_gate),
        offset_of!(JitCallFrame, pitch_bend),
        offset_of!(JitCallFrame, sample_rate),
        offset_of!(JitCallFrame, frames),
        offset_of!(JitCallFrame, note_index),
        offset_of!(JitCallFrame, any_smoothing),
        offset_of!(JitCallFrame, has_audio_in),
        offset_of!(JitCallFrame, has_sidechain_in),
        offset_of!(JitCallFrame, has_note),
        offset_of!(JitCallFrame, _pad),
    ];
    for pair in offsets.windows(2) {
        assert!(pair[0] < pair[1], "JitCallFrame 字段偏移应严格递增");
    }
    assert!(offsets[offsets.len() - 1] < size_of::<JitCallFrame>());

    let groups = builtin_groups();
    let piano = group_by_id(&groups, PRESET_PIANO_TRANSPARENT)?;
    let proc = compile_group(&piano, &groups, &SampleBank::new(), DEFAULT_POLYPHONY)?;
    assert!(!proc.has_custom_backend());

    let graph: Arc<_> = Arc::clone(proc.compiled());
    assert!(Arc::ptr_eq(&graph, proc.compiled()));
    assert!(graph.total_buffer_slots() >= 2);
    assert_eq!(graph.val_offset(ValId(0)), Some(0));
    assert!(graph.val_offset(graph.output).is_some());
    assert_eq!(graph.val_offset(ValId(u32::MAX)), None);

    let backend = Arc::new(TrampolineBackend::new(graph.instruction_count()));
    let proc = proc.with_backend(Some(backend));
    assert!(proc.has_custom_backend());
    let proc = proc.with_backend(None);
    assert!(!proc.has_custom_backend());
    Ok(())
}

#[test]
fn trampoline_backend_matches_interpreter_bit_exact_on_piano() -> TestResult {
    let groups = builtin_groups();
    let piano = group_by_id(&groups, PRESET_PIANO_TRANSPARENT)?;
    let bank = SampleBank::new();

    let mut reference = compile_group(&piano, &groups, &bank, DEFAULT_POLYPHONY)?;
    let jit_proc = compile_group(&piano, &groups, &bank, DEFAULT_POLYPHONY)?;
    let backend = Arc::new(TrampolineBackend::new(
        jit_proc.compiled().instruction_count(),
    ));
    let mut candidate = jit_proc.with_backend(Some(Arc::clone(&backend) as Arc<_>));

    reference.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    candidate.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let first_param = reference
        .parameters()
        .first()
        .map(|desc| (desc.id, f64::midpoint(desc.min, desc.max)));

    let input = StereoBlock::with_capacity(0);
    let mut ref_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut jit_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(16, 4);
    let chord = [60_u8, 64, 67, 72];
    let mut peak = 0.0_f32;

    for block_idx in 0..180 {
        events.clear();
        if block_idx == 0 {
            for (idx, &midi) in chord.iter().enumerate() {
                events.push_note(NoteEvent::NoteOn {
                    sample_offset: if idx == 0 { 0 } else { 13 },
                    note_id: (idx + 1) as u32,
                    pitch: MidiPitch::new(midi)?,
                    velocity: Velocity::new(0.8),
                });
            }
        } else if block_idx == 12
            && let Some((param_id, target)) = first_param
        {
            events.push_param(ParamEvent::new(7, param_id, target));
        } else if block_idx == 45 {
            for (idx, &midi) in chord.iter().enumerate() {
                events.push_note(NoteEvent::NoteOff {
                    sample_offset: 0,
                    note_id: (idx + 1) as u32,
                    pitch: MidiPitch::new(midi)?,
                });
            }
        }

        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
        candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;
        assert_eq!(candidate.active_voices(), reference.active_voices());

        for i in 0..DEFAULT_BLOCK_SIZE {
            assert_eq!(
                jit_out.left()[i].to_bits(),
                ref_out.left()[i].to_bits(),
                "piano 左声道第 {block_idx} 块第 {i} 帧未按位一致"
            );
            assert_eq!(
                jit_out.right()[i].to_bits(),
                ref_out.right()[i].to_bits(),
                "piano 右声道第 {block_idx} 块第 {i} 帧未按位一致"
            );
            peak = peak
                .max(jit_out.left()[i].abs())
                .max(jit_out.right()[i].abs());
        }
    }

    assert!(peak > 0.05, "透明钢琴输出应非静音：{peak}");
    assert!(backend.calls.load(Ordering::Relaxed) > 0);
    assert!(backend.saw_note.load(Ordering::Relaxed));
    assert!(!backend.saw_audio_in.load(Ordering::Relaxed));
    assert!(!backend.saw_sidechain_in.load(Ordering::Relaxed));
    assert!(backend.saw_subblock.load(Ordering::Relaxed));
    Ok(())
}

#[test]
fn trampoline_backend_matches_interpreter_bit_exact_on_reverb() -> TestResult {
    let groups = builtin_groups();
    let reverb = group_by_id(&groups, PRESET_FX_REVERB)?;
    let bank = SampleBank::new();

    let mut reference = compile_group(&reverb, &groups, &bank, 1)?;
    let jit_proc = compile_group(&reverb, &groups, &bank, 1)?;
    let backend = Arc::new(TrampolineBackend::new(
        jit_proc.compiled().instruction_count(),
    ));
    let mut candidate = jit_proc.with_backend(Some(Arc::clone(&backend) as Arc<_>));

    reference.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;
    candidate.prepare(SampleRate::DEFAULT, DEFAULT_BLOCK_SIZE)?;

    let Some(mix_id) = reference.param_id("mix") else {
        panic!("preset.fx.reverb 缺少 mix 参数");
    };
    let sr = SampleRate::DEFAULT.as_f32();
    let mut input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut ref_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut jit_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(4, 4);
    let mut tail_peak = 0.0_f32;

    for block_idx in 0..120 {
        events.clear();
        input.clear();
        if block_idx < 4 {
            let base = block_idx * DEFAULT_BLOCK_SIZE;
            for i in 0..DEFAULT_BLOCK_SIZE {
                let sample = (TAU * 1000.0 * ((base + i) as f32 / sr)).sin();
                input.left_mut()[i] = sample;
                input.right_mut()[i] = sample * 0.5;
            }
        }
        if block_idx == 10 {
            events.push_param(ParamEvent::new(19, mix_id, 0.85));
        }

        let ctx = make_ctx(DEFAULT_BLOCK_SIZE, (block_idx * DEFAULT_BLOCK_SIZE) as i64);
        reference.process(&ctx, input.as_slice(), ref_out.as_slice_mut(), &events)?;
        candidate.process(&ctx, input.as_slice(), jit_out.as_slice_mut(), &events)?;

        for i in 0..DEFAULT_BLOCK_SIZE {
            assert_eq!(
                jit_out.left()[i].to_bits(),
                ref_out.left()[i].to_bits(),
                "reverb 左声道第 {block_idx} 块第 {i} 帧未按位一致"
            );
            assert_eq!(
                jit_out.right()[i].to_bits(),
                ref_out.right()[i].to_bits(),
                "reverb 右声道第 {block_idx} 块第 {i} 帧未按位一致"
            );
            if block_idx >= 16 {
                tail_peak = tail_peak
                    .max(jit_out.left()[i].abs())
                    .max(jit_out.right()[i].abs());
            }
        }
    }

    assert!(tail_peak > 0.02, "混响尾音应非静音：{tail_peak}");
    assert!(backend.calls.load(Ordering::Relaxed) > 0);
    assert!(backend.saw_audio_in.load(Ordering::Relaxed));
    assert!(backend.saw_smoothing.load(Ordering::Relaxed));
    assert!(backend.saw_subblock.load(Ordering::Relaxed));
    assert!(!backend.saw_note.load(Ordering::Relaxed));
    Ok(())
}
