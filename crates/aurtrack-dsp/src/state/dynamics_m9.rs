/// 立体声母带限制器运行态（平滑线性增益，初始 `1.0` 表示无衰减）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LimiterState {
    pub(crate) gain: f32,
}

impl Default for LimiterState {
    fn default() -> Self {
        Self { gain: 1.0 }
    }
}

/// 立体声噪声门运行态（侧链峰值包络、保持帧计数器与平滑线性增益）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GateState {
    pub(crate) env: f32,
    pub(crate) hold_remaining: u32,
    pub(crate) gain: f32,
}

/// 立体声降采样破碎运行态（左右采样保持值与降采样帧计数器）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BitcrushState {
    pub(crate) hold_l: f32,
    pub(crate) hold_r: f32,
    pub(crate) counter: u32,
}
