//! 纯 SSA 浮点数学算子的 Cranelift IR 内联降级（语义与 `aurtrack-dsp/src/math.rs` 完全对齐）。

use aurtrack_dsp::{BinaryOp, EvalRate, IrInstr, IrOp, UnaryOp};
use cranelift_codegen::ir::condcodes::FloatCC;
use cranelift_codegen::ir::{InstBuilder, Value};
use cranelift_frontend::FunctionBuilder;

use crate::lower::LowerCtx;
use crate::lower_io::{ScalarHint, hint_for_rate};

/// 除零与退化区间保护阈值（与 `aurtrack-dsp/src/math.rs` 保持一致）。
const EPSILON_F32: f32 = 1.0e-12;

/// 判断 `f32` 是否为有限数（`v - v == 0.0` 在 IEEE-754 下仅对有限数为真）。
#[inline]
pub(crate) fn is_finite_f32(builder: &mut FunctionBuilder<'_>, v: Value) -> Value {
    let diff = builder.ins().fsub(v, v);
    let zero = builder.ins().f32const(0.0);
    builder.ins().fcmp(FloatCC::Equal, diff, zero)
}

/// 将非有限 `f32`（`NaN` / `±Inf`）归零，保留有限值原样。
#[inline]
pub(crate) fn sanitize_f32(builder: &mut FunctionBuilder<'_>, v: Value) -> Value {
    let finite = is_finite_f32(builder, v);
    let zero = builder.ins().f32const(0.0);
    builder.ins().select(finite, v, zero)
}

/// 安全的 `[min, max]` 钳制：防御 `value`/`min`/`max` 非有限及 `min > max` 反转区间。
#[inline]
pub(crate) fn emit_clamp_f32(
    builder: &mut FunctionBuilder<'_>,
    value: Value,
    min: Value,
    max: Value,
) -> Value {
    let smin = sanitize_f32(builder, min);
    let smax = sanitize_f32(builder, max);
    let ordered = builder.ins().fcmp(FloatCC::LessThanOrEqual, smin, smax);
    let lo = builder.ins().select(ordered, smin, smax);
    let hi = builder.ins().select(ordered, smax, smin);

    let below = builder.ins().fcmp(FloatCC::LessThan, value, lo);
    let clamped_lo = builder.ins().select(below, lo, value);
    let above = builder.ins().fcmp(FloatCC::GreaterThan, clamped_lo, hi);
    let clamped = builder.ins().select(above, hi, clamped_lo);

    let finite = is_finite_f32(builder, value);
    let zero = builder.ins().f32const(0.0);
    builder.ins().select(finite, clamped, zero)
}

/// 常量边界 `[min, max]` 的安全钳制（与 `aurtrack_core::safe_clamp_f32` 一致，非有限数归零）。
#[inline]
pub(crate) fn emit_clamp_range(
    builder: &mut FunctionBuilder<'_>,
    value: Value,
    min: f32,
    max: f32,
) -> Value {
    debug_assert!(min.is_finite() && max.is_finite());
    let (lo_f, hi_f) = if min <= max { (min, max) } else { (max, min) };
    let lo = builder.ins().f32const(lo_f);
    let hi = builder.ins().f32const(hi_f);
    let below = builder.ins().fcmp(FloatCC::LessThan, value, lo);
    let clamped_lo = builder.ins().select(below, lo, value);
    let above = builder.ins().fcmp(FloatCC::GreaterThan, clamped_lo, hi);
    let clamped = builder.ins().select(above, hi, clamped_lo);
    let finite = is_finite_f32(builder, value);
    let zero = builder.ins().f32const(0.0);
    builder.ins().select(finite, clamped, zero)
}

#[inline]
fn emit_unary_value(builder: &mut FunctionBuilder<'_>, op: UnaryOp, x: Value) -> Value {
    match op {
        UnaryOp::Abs => {
            let abs_x = builder.ins().fabs(x);
            sanitize_f32(builder, abs_x)
        },
        UnaryOp::Sqrt => {
            let zero = builder.ins().f32const(0.0);
            let finite = is_finite_f32(builder, x);
            let positive = builder.ins().fcmp(FloatCC::GreaterThan, x, zero);
            let ok = builder.ins().band(finite, positive);
            let rooted = builder.ins().sqrt(x);
            builder.ins().select(ok, rooted, zero)
        },
        _ => builder.ins().f32const(0.0),
    }
}

#[inline]
fn emit_binary_value(builder: &mut FunctionBuilder<'_>, op: BinaryOp, a: Value, b: Value) -> Value {
    match op {
        BinaryOp::Add => {
            let sum = builder.ins().fadd(a, b);
            sanitize_f32(builder, sum)
        },
        BinaryOp::Sub => {
            let diff = builder.ins().fsub(a, b);
            sanitize_f32(builder, diff)
        },
        BinaryOp::Mul => {
            let prod = builder.ins().fmul(a, b);
            sanitize_f32(builder, prod)
        },
        BinaryOp::Div => {
            let abs_b = builder.ins().fabs(b);
            let eps = builder.ins().f32const(EPSILON_F32);
            let finite_a = is_finite_f32(builder, a);
            let finite_b = is_finite_f32(builder, b);
            let finite_ab = builder.ins().band(finite_a, finite_b);
            let denom_ok = builder.ins().fcmp(FloatCC::GreaterThanOrEqual, abs_b, eps);
            let ok = builder.ins().band(finite_ab, denom_ok);
            let quot = builder.ins().fdiv(a, b);
            let safe_quot = sanitize_f32(builder, quot);
            let zero = builder.ins().f32const(0.0);
            builder.ins().select(ok, safe_quot, zero)
        },
        _ => builder.ins().f32const(0.0),
    }
}

#[inline]
fn emit_map_range_value(
    builder: &mut FunctionBuilder<'_>,
    value: Value,
    from_min: Value,
    from_max: Value,
    to_min: Value,
    to_max: Value,
) -> Value {
    let span = builder.ins().fsub(from_max, from_min);
    let abs_span = builder.ins().fabs(span);
    let eps = builder.ins().f32const(EPSILON_F32);
    let valid_v = is_finite_f32(builder, value);
    let valid_span = is_finite_f32(builder, span);
    let wide_enough = builder
        .ins()
        .fcmp(FloatCC::GreaterThanOrEqual, abs_span, eps);
    let valid_vs = builder.ins().band(valid_v, valid_span);
    let valid = builder.ins().band(valid_vs, wide_enough);

    let delta = builder.ins().fsub(value, from_min);
    let ratio = builder.ins().fdiv(delta, span);
    let to_span = builder.ins().fsub(to_max, to_min);
    let scaled = builder.ins().fmul(ratio, to_span);
    let mapped_raw = builder.ins().fadd(to_min, scaled);
    let mapped = sanitize_f32(builder, mapped_raw);
    let fallback = sanitize_f32(builder, to_min);
    builder.ins().select(valid, mapped, fallback)
}

#[inline]
fn emit_select_value(
    builder: &mut FunctionBuilder<'_>,
    condition: Value,
    when_true: Value,
    when_false: Value,
) -> Value {
    let zero = builder.ins().f32const(0.0);
    let finite = is_finite_f32(builder, condition);
    let positive = builder.ins().fcmp(FloatCC::GreaterThan, condition, zero);
    let cond = builder.ins().band(finite, positive);
    let t_val = sanitize_f32(builder, when_true);
    let f_val = sanitize_f32(builder, when_false);
    builder.ins().select(cond, t_val, f_val)
}

/// 降级纯数学指令（超越函数、`IntRound` 与 `Pow` 自动回退至 `jit_eval_instr` 跳板）。
pub(crate) fn lower_math_op(
    ctx: &mut LowerCtx<'_>,
    builder: &mut FunctionBuilder<'_>,
    instr_index: u32,
    instr: &IrInstr,
) -> ScalarHint {
    let dst = instr.result;
    let dst_off = ctx.dst_offset(dst);
    let scalar_dst = instr.rate == EvalRate::Scalar;
    match instr.op {
        IrOp::Unary { op, x } if matches!(op, UnaryOp::Abs | UnaryOp::Sqrt) => {
            let x_in = ctx.prepare_mono(builder, x, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, b, i| {
                let xv = c.read_mono(b, x_in, i);
                let out = emit_unary_value(b, op, xv);
                c.write_mono(b, dst_off, i, out);
            });
            hint_for_rate(instr.rate)
        },
        IrOp::Unary {
            op: UnaryOp::Sin | UnaryOp::Cos | UnaryOp::Exp | UnaryOp::Tanh | UnaryOp::IntRound,
            ..
        }
        | IrOp::Binary {
            op: BinaryOp::Pow, ..
        } => {
            ctx.call_trampoline(builder, instr_index);
            hint_for_rate(instr.rate)
        },
        IrOp::Binary { op, a, b }
            if matches!(
                op,
                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
            ) =>
        {
            let a_in = ctx.prepare_mono(builder, a, scalar_dst);
            let b_in = ctx.prepare_mono(builder, b, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let av = c.read_mono(fb, a_in, i);
                let bv = c.read_mono(fb, b_in, i);
                let out = emit_binary_value(fb, op, av, bv);
                c.write_mono(fb, dst_off, i, out);
            });
            hint_for_rate(instr.rate)
        },
        IrOp::Clamp { value, min, max } => {
            let v_in = ctx.prepare_mono(builder, value, scalar_dst);
            let lo_in = ctx.prepare_mono(builder, min, scalar_dst);
            let hi_in = ctx.prepare_mono(builder, max, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let vv = c.read_mono(fb, v_in, i);
                let lov = c.read_mono(fb, lo_in, i);
                let hiv = c.read_mono(fb, hi_in, i);
                let out = emit_clamp_f32(fb, vv, lov, hiv);
                c.write_mono(fb, dst_off, i, out);
            });
            hint_for_rate(instr.rate)
        },
        IrOp::MapRange {
            value,
            from_min,
            from_max,
            to_min,
            to_max,
        } => {
            let v_in = ctx.prepare_mono(builder, value, scalar_dst);
            let f_lo = ctx.prepare_mono(builder, from_min, scalar_dst);
            let f_hi = ctx.prepare_mono(builder, from_max, scalar_dst);
            let t_lo = ctx.prepare_mono(builder, to_min, scalar_dst);
            let t_hi = ctx.prepare_mono(builder, to_max, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let vv = c.read_mono(fb, v_in, i);
                let fl = c.read_mono(fb, f_lo, i);
                let fh = c.read_mono(fb, f_hi, i);
                let tl = c.read_mono(fb, t_lo, i);
                let th = c.read_mono(fb, t_hi, i);
                let out = emit_map_range_value(fb, vv, fl, fh, tl, th);
                c.write_mono(fb, dst_off, i, out);
            });
            hint_for_rate(instr.rate)
        },
        IrOp::Select {
            condition,
            when_true,
            when_false,
        } => {
            let c_in = ctx.prepare_mono(builder, condition, scalar_dst);
            let t_in = ctx.prepare_mono(builder, when_true, scalar_dst);
            let f_in = ctx.prepare_mono(builder, when_false, scalar_dst);
            ctx.emit_rate_loop(builder, dst, instr.rate, |c, fb, i| {
                let cv = c.read_mono(fb, c_in, i);
                let tv = c.read_mono(fb, t_in, i);
                let fv = c.read_mono(fb, f_in, i);
                let out = emit_select_value(fb, cv, tv, fv);
                c.write_mono(fb, dst_off, i, out);
            });
            hint_for_rate(instr.rate)
        },
        _ => {
            ctx.call_trampoline(builder, instr_index);
            ScalarHint::Dynamic
        },
    }
}
