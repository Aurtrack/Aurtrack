use aurtrack_core::safe_clamp_f32;

use crate::ir::{BinaryOp, UnaryOp};

/// 将非有限浮点数（`NaN` / `±Inf`）归零，确保音频线程与编译期常量折叠语义一致且永不崩溃。
#[inline]
pub(crate) fn sanitize_f32(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// 冲洗单精度次正规数并过滤非有限数，避免 IIR 滤波器与反馈延迟在静音尾段触发 CPU 降速。
#[inline]
pub(crate) fn flush_denormal_f32(value: f32) -> f32 {
    if value.is_finite() && value.abs() >= 1.0e-25 {
        value
    } else {
        0.0
    }
}

/// 冲洗双精度次正规数并过滤非有限数（用于二阶滤波器内部状态）。
#[inline]
pub(crate) fn flush_denormal_f64(value: f64) -> f64 {
    if value.is_finite() && value.abs() >= 1.0e-25 {
        value
    } else {
        0.0
    }
}

/// 统一的一元纯数学求值（编译期常量折叠与实时块执行器共用同一份实现）。
#[inline]
pub(crate) fn eval_unary(op: UnaryOp, x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    match op {
        UnaryOp::Sin => sanitize_f32(x.sin()),
        UnaryOp::Cos => sanitize_f32(x.cos()),
        UnaryOp::Exp => {
            if x < -80.0 {
                0.0
            } else {
                sanitize_f32(safe_clamp_f32(x, -80.0, 80.0).exp())
            }
        },
        UnaryOp::Abs => sanitize_f32(x.abs()),
        UnaryOp::Sqrt => {
            if x <= 0.0 {
                0.0
            } else {
                x.sqrt()
            }
        },
        UnaryOp::Tanh => sanitize_f32(x.tanh()),
        UnaryOp::IntRound => sanitize_f32(x.round()),
    }
}

/// 统一的二元纯数学求值（防御除零、负数非整数次幂与非有限数）。
#[inline]
pub(crate) fn eval_binary(op: BinaryOp, a: f32, b: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() {
        return 0.0;
    }
    match op {
        BinaryOp::Add => sanitize_f32(a + b),
        BinaryOp::Sub => sanitize_f32(a - b),
        BinaryOp::Mul => sanitize_f32(a * b),
        BinaryOp::Div => {
            if b.abs() < 1.0e-12 {
                0.0
            } else {
                sanitize_f32(a / b)
            }
        },
        BinaryOp::Pow => sanitize_f32(a.powf(b)),
    }
}

/// 安全的范围钳制：同时防御 `value`/`min`/`max` 非有限以及 `min > max`。
#[inline]
pub(crate) fn eval_clamp(value: f32, min: f32, max: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    safe_clamp_f32(value, sanitize_f32(min), sanitize_f32(max))
}

/// 安全的线性区间映射：当源区间退化为零宽度时回退到 `to_min`。
#[inline]
pub(crate) fn eval_map_range(
    value: f32,
    from_min: f32,
    from_max: f32,
    to_min: f32,
    to_max: f32,
) -> f32 {
    let span = from_max - from_min;
    if !value.is_finite() || !span.is_finite() || span.abs() < 1.0e-12 {
        return sanitize_f32(to_min);
    }
    let ratio = (value - from_min) / span;
    sanitize_f32(to_min + ratio * (to_max - to_min))
}

/// 安全的条件选择：`condition > 0.0` 时取 `when_true`，否则取 `when_false`。
#[inline]
pub(crate) fn eval_select(condition: f32, when_true: f32, when_false: f32) -> f32 {
    if condition.is_finite() && condition > 0.0 {
        sanitize_f32(when_true)
    } else {
        sanitize_f32(when_false)
    }
}

/// 将标量 CC 编号安全规整为 `0..=127` 索引（非有限数与负数归零，超界钳制至 127）。
///
/// 采用 `floor(clamp(raw, 0.0, 127.0) + 0.5)`，确保解释器与 Cranelift JIT 按位一致。
#[inline]
pub(crate) fn midi_cc_index(raw: f32) -> usize {
    if !raw.is_finite() || raw <= 0.0 {
        return 0;
    }
    if raw >= 127.0 {
        return 127;
    }
    let shifted = (raw + 0.5).floor();
    if shifted >= 127.0 {
        127
    } else {
        shifted as usize
    }
}
