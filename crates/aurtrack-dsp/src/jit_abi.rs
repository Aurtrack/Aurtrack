//! 零 `unsafe` 的 JIT 子块执行边界（[`SubblockBackend`]）与 `#[repr(C)]` 调用帧 ABI。
//!
//! 职责：
//! - 为外部 Cranelift JIT 后端（如 `aurtrack-dsp-jit`）提供稳定的 `#[repr(C)]` [`JitCallFrame`] 布局
//! - 暴露不透明宿主句柄 [`JitEvalHost`] 与 [`SubblockBackend`] 执行 trait
//! - 通过单一 `extern "C"` 跳板函数 [`jit_eval_instr`] 复用内置解释器的单指令求值实现，
//!   使有状态 DSP（振荡器、ADSR、二阶滤波含全通、压缩/限制/噪声门/降采样破碎、立体声延迟、
//!   采样回放）、超越函数与 `StereoPan` 与解释器保持 100% 按位一致
//!
//! 约束：
//! - 本模块位于 `#![forbid(unsafe_code)]` 的 `aurtrack-dsp` 内，不包含任何 `unsafe` 代码
//! - 所有函数在音频线程路径上严格零分配、零锁、零 panic
//! - 外部调用方应始终使用 `core::mem::offset_of!(JitCallFrame, ...)` 计算字段偏移，禁止硬编码

use core::fmt;
use core::mem::size_of;
use core::ptr;

use aurtrack_core::DEFAULT_BLOCK_SIZE;

use crate::eval::{EvalContext, eval_single_instr};
use crate::ir::CompiledGraph;
use crate::state::{EvalBuffers, InstanceState};

/// 单个 SSA 缓冲槽的 `f32` 元素步长（与 `DEFAULT_BLOCK_SIZE` 一致，为 64）。
pub const SLOT_STRIDE_FLOATS: usize = DEFAULT_BLOCK_SIZE;

/// 单个 SSA 缓冲槽的字节步长（`64 * 4 = 256` 字节）。
pub const SLOT_STRIDE_BYTES: usize = DEFAULT_BLOCK_SIZE * size_of::<f32>();

/// 传入 `extern "C"` 跳板函数的不透明宿主求值上下文。
///
/// 外部后端（含 JIT 生成的机器码）不得解引用、复制或检查本结构体内部字段，
/// 仅可在 [`SubblockBackend::evaluate`] 单次调用期间将其指针原样回传给 [`jit_eval_instr`]。
pub struct JitEvalHost<'a> {
    compiled: &'a CompiledGraph,
    ctx: &'a EvalContext<'a>,
    state: &'a mut InstanceState,
    buffers: &'a mut EvalBuffers,
    frames: usize,
    any_smoothing: bool,
}

impl fmt::Debug for JitEvalHost<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JitEvalHost")
            .field("frames", &self.frames)
            .field("any_smoothing", &self.any_smoothing)
            .field("instruction_count", &self.compiled.instructions.len())
            .finish_non_exhaustive()
    }
}

/// 传入自定义子块求值后端的 `#[repr(C)]` 调用帧（全部为 C 兼容标量与原始指针）。
///
/// 缓冲槽步长固定为 [`SLOT_STRIDE_FLOATS`]（64 个 `f32`，即 [`SLOT_STRIDE_BYTES`] = 256 字节）。
///
/// # 内存安全与别名契约（供包含 `unsafe` 的外部 JIT 后端遵守）
///
/// 1. `slots_ptr` 指向 `compiled.total_buffer_slots() * SLOT_STRIDE_FLOATS` 个连续 `f32`，
///    `is_scalar_ptr` 指向与 SSA 值数量等长的连续 `u8` 标志数组（底层为 `Vec<bool>`）。
/// 2. 写入 `is_scalar_ptr` 时**只允许写入 `0`（`false`）或 `1`（`true`）**，写入其他字节值
///    会导致宿主以 `bool` 读取时触发未定义行为。
/// 3. 每次调用 [`jit_eval_instr`] 返回后，必须重新从本结构体加载 `slots_ptr` 与
///    `is_scalar_ptr`，严禁复用调用前缓存的旧指针（保证满足 Stacked Borrows / Tree Borrows）。
/// 4. 仅当 `has_audio_in != 0` 时，`audio_in_left` 与 `audio_in_right` 才保证非空且各包含
///    至少 `frames` 个可读 `f32`；同理仅当 `has_sidechain_in != 0` 时，`sidechain_in_left`
///    与 `sidechain_in_right` 才保证非空且各包含至少 `frames` 个可读 `f32`。
/// 5. 仅当 `has_note != 0` 时，`note_*` 字段对应当前活跃复音声部的音符快照；否则均为 `0`。
/// 6. `midi_cc` 始终非空且指向 128 个连续可读的归一化 `f32`（索引 `0..=127`）；`pitch_bend` 为
///    当前子块的归一化弯音轮状态（`-1.0..=1.0`）。
#[non_exhaustive]
#[repr(C)]
#[derive(Debug)]
pub struct JitCallFrame {
    /// 可写 SSA 块缓冲首地址（按 `slot * 64 + frame` 扁平寻址）。
    pub slots_ptr: *mut f32,
    /// 可写 SSA 标量复用标志首地址（`0` = `false`，`1` = `true`）。
    pub is_scalar_ptr: *mut u8,
    /// 只读参数平滑曲线首地址（按 `param_id * 64 + frame` 扁平寻址）。
    pub params_ptr: *const f32,
    /// 只读参数标量复用标志首地址（`0` = `false`，`1` = `true`）。
    pub params_scalar_ptr: *const u8,
    /// 只读左声道音频输入切片首地址（`has_audio_in == 0` 时为空指针）。
    pub audio_in_left: *const f32,
    /// 只读右声道音频输入切片首地址（`has_audio_in == 0` 时为空指针）。
    pub audio_in_right: *const f32,
    /// 只读左声道侧链输入切片首地址（`has_sidechain_in == 0` 时为空指针）。
    pub sidechain_in_left: *const f32,
    /// 只读右声道侧链输入切片首地址（`has_sidechain_in == 0` 时为空指针）。
    pub sidechain_in_right: *const f32,
    /// 只读 128 路 MIDI CC 归一化数组首地址（始终非空，长度固定为 128）。
    pub midi_cc: *const f32,
    /// 当前声部自触发起已流逝的采样帧数（`has_note == 0` 时为 `0`）。
    pub note_elapsed_frames: i64,
    /// 当前声部基频（Hz，已应用 ±2 半音弯音偏置）。
    pub note_pitch_hz: f32,
    /// 当前声部力度（`0.0..=1.0`）。
    pub note_velocity: f32,
    /// 当前声部门控（`1.0` 开启，`0.0` 释放）。
    pub note_gate: f32,
    /// 当前子块归一化弯音轮值（`-1.0..=1.0`）。
    pub pitch_bend: f32,
    /// 当前采样率（Hz）。
    pub sample_rate: f32,
    /// 当前子块有效帧数（已钳制至 `0..=64`）。
    pub frames: u32,
    /// 当前声部 MIDI 音高编号（`0..=127`；`has_note == 0` 时为 `0`）。
    pub note_index: i32,
    /// 当前子块是否存在正在平滑变化的参数（`0` 否，`1` 是）。
    pub any_smoothing: u8,
    /// 当前子块是否提供有效双声道音频输入（`0` 否，`1` 是）。
    pub has_audio_in: u8,
    /// 当前子块是否提供有效外部侧链立体声输入（`0` 否，`1` 是）。
    pub has_sidechain_in: u8,
    /// 当前子块是否处于复音乐器声部上下文中（`0` 否，`1` 是）。
    pub has_note: u8,
    /// 显式尾部对齐填充字节（恒为 `0`）。
    #[allow(clippy::pub_underscore_fields)]
    pub _pad: u8,
}

/// 可插拔的子块级 SSA 求值后端（如 `aurtrack-dsp-jit` 生成的 Cranelift 本地机器码）。
pub trait SubblockBackend: Send + Sync + fmt::Debug {
    /// 对单个子块（`1..=DEFAULT_BLOCK_SIZE` 帧）执行全部 SSA 指令并写入 `compiled.output` 对应槽位。
    ///
    /// 实现可通过 `frame` 直接读写预分配缓冲，或随时调用 [`jit_eval_instr`] 将单条指令委托回
    /// 内置解释器。
    fn evaluate(&self, frame: &mut JitCallFrame, host: &mut JitEvalHost<'_>);
}

/// 委托内置解释器按位等价地执行 `compiled.instructions[instr_index]`，并在返回前刷新缓冲指针。
///
/// 若 `instr_index` 越界则安全空操作（音频线程零 panic），仍会刷新 `frame` 中的指针。
///
/// `host` 在跨 FFI 边界时视为完全不透明的宿主指针（外部代码从不访问其字段，仅原样传回），
/// 因此此处显式放行 `improper_ctypes_definitions`。
#[allow(improper_ctypes_definitions)]
pub extern "C" fn jit_eval_instr(
    frame: &mut JitCallFrame,
    host: &mut JitEvalHost<'_>,
    instr_index: u32,
) {
    if let Some(instr) = host.compiled.instructions.get(instr_index as usize) {
        eval_single_instr(
            instr,
            host.compiled,
            host.ctx,
            host.state,
            host.buffers,
            host.frames,
            host.any_smoothing,
        );
    }
    let (slots_ptr, is_scalar_ptr) = host.buffers.raw_mut_ptrs();
    frame.slots_ptr = slots_ptr;
    frame.is_scalar_ptr = is_scalar_ptr;
}

/// 安全构造 [`JitCallFrame`] 与 [`JitEvalHost`] 并调用自定义子块后端（严格零分配、零锁）。
///
/// 返回输出立体声值在 `EvalBuffers` 中的起始槽位偏移及是否为标量复用标志。
pub(crate) fn invoke_backend(
    backend: &dyn SubblockBackend,
    compiled: &CompiledGraph,
    ctx: &EvalContext<'_>,
    state: &mut InstanceState,
    buffers: &mut EvalBuffers,
) -> (usize, bool) {
    debug_assert!(
        buffers.slot_count() >= compiled.total_buffer_slots(),
        "EvalBuffers 槽位数量小于 CompiledGraph 需求"
    );
    debug_assert!(
        buffers.value_count() >= compiled.num_values(),
        "EvalBuffers 标量标志数量小于 CompiledGraph 需求"
    );

    let frames = ctx.frames.min(DEFAULT_BLOCK_SIZE);
    let any_smoothing = ctx.params.any_smoothing();
    let has_audio_in =
        frames > 0 && ctx.input_left.len() >= frames && ctx.input_right.len() >= frames;
    let (audio_in_left, audio_in_right) = if has_audio_in {
        (ctx.input_left.as_ptr(), ctx.input_right.as_ptr())
    } else {
        (ptr::null(), ptr::null())
    };
    let has_sidechain_in =
        frames > 0 && ctx.sidechain_left.len() >= frames && ctx.sidechain_right.len() >= frames;
    let (sidechain_in_left, sidechain_in_right) = if has_sidechain_in {
        (ctx.sidechain_left.as_ptr(), ctx.sidechain_right.as_ptr())
    } else {
        (ptr::null(), ptr::null())
    };
    let (note_elapsed_frames, note_pitch_hz, note_velocity, note_gate, note_index, has_note) =
        ctx.voice.map_or((0, 0.0, 0.0, 0.0, 0, 0_u8), |voice| {
            (
                voice.elapsed_frames.as_i64(),
                voice.pitch_hz,
                voice.velocity,
                if voice.gate { 1.0 } else { 0.0 },
                i32::from(voice.note_index),
                1_u8,
            )
        });

    let mut host = JitEvalHost {
        compiled,
        ctx,
        state,
        buffers,
        frames,
        any_smoothing,
    };
    let (slots_ptr, is_scalar_ptr) = host.buffers.raw_mut_ptrs();
    let mut frame = JitCallFrame {
        slots_ptr,
        is_scalar_ptr,
        params_ptr: ctx.params.curves_ptr(),
        params_scalar_ptr: ctx.params.is_scalar_ptr(),
        audio_in_left,
        audio_in_right,
        sidechain_in_left,
        sidechain_in_right,
        midi_cc: ctx.midi_cc.as_ptr(),
        note_elapsed_frames,
        note_pitch_hz,
        note_velocity,
        note_gate,
        pitch_bend: ctx.pitch_bend,
        sample_rate: ctx.sample_rate.as_f32(),
        frames: frames as u32,
        note_index,
        any_smoothing: u8::from(any_smoothing),
        has_audio_in: u8::from(has_audio_in),
        has_sidechain_in: u8::from(has_sidechain_in),
        has_note,
        _pad: 0,
    };

    backend.evaluate(&mut frame, &mut host);

    let out_offset = compiled.val_offset_index(compiled.output);
    let out_scalar = buffers.is_scalar(compiled.output);
    (out_offset, out_scalar)
}
