mod ops;

use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::ParameterDescriptor;

use crate::SampleData;

pub use self::ops::{BinaryOp, BiquadMode, IrOp, NoteField, OscKind, UnaryOp};

/// 编译期静态 SSA 值标识（按拓扑序连续编号，索引对应的预分配块缓冲）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ValId(pub u32);

impl ValId {
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// SSA 值的通道布局：单通道标量流（`Control`/`AudioMono`/`Int`）或双通道立体声流。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValType {
    Scalar,
    Stereo,
}

impl ValType {
    /// 该类型在 `EvalBuffers` 中占用的单通道 64 帧缓冲槽数。
    #[inline]
    pub const fn buffer_slots(self) -> usize {
        match self {
            Self::Scalar => 1,
            Self::Stereo => 2,
        }
    }
}

/// 指令求值速率分级（偏序满足 `Scalar < ParamScalar < Audio`）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvalRate {
    /// 整个子块内严格恒定（常量、音符基频/力度/门控/索引等），每子块仅算 1 次。
    Scalar,
    /// 仅依赖参数与标量；参数静止时每子块仅算 1 次，拖动平滑期自动按逐帧求值。
    ParamScalar,
    /// 依赖逐帧时间、输入音频或有状态 DSP，必须逐帧遍历 0..frames。
    Audio,
}

/// 平坦拓扑序中的单条 SSA 指令。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct IrInstr {
    pub result: ValId,
    pub val_type: ValType,
    pub rate: EvalRate,
    pub op: IrOp,
}

/// 编译期分配的紧凑连续状态槽布局，决定 `prepare()` 预分配多少各类 DSP 运行态。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StateLayout {
    pub osc_tones: usize,
    pub osc_noises: usize,
    pub adsrs: usize,
    pub env_followers: usize,
    pub biquads: usize,
    pub compressors: usize,
    pub limiters: usize,
    pub gates: usize,
    pub bitcrushers: usize,
    pub delays: usize,
    pub samplers: usize,
}

/// 编译器优化选项（支持在测试中对比优化与未优化输出的一致性）。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompileOptions {
    /// 是否执行常量折叠、代数化简、CSE 与 DCE。
    pub optimize: bool,
    /// 是否对 `RepeatZone` 执行循环不变式提升（LICM）。
    pub enable_licm: bool,
    /// 是否启用标量/参数级速率提升。
    pub enable_scalar_promotion: bool,
}

impl CompileOptions {
    /// 全优化默认配置（生产环境推荐）。
    pub const fn optimized() -> Self {
        Self {
            optimize: true,
            enable_licm: true,
            enable_scalar_promotion: true,
        }
    }

    /// 关闭全部优化 Pass（用于测试验证优化前后语义完全等价）。
    pub const fn unoptimized() -> Self {
        Self {
            optimize: false,
            enable_licm: false,
            enable_scalar_promotion: false,
        }
    }
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self::optimized()
    }
}

/// 编译期优化统计信息，供性能基准与单元测试验证优化生效。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OptimizationStats {
    pub licm_hoisted: usize,
    pub const_folded: usize,
    pub cse_eliminated: usize,
    pub dce_removed: usize,
    pub scalar_promoted: usize,
}

/// 统一节点图编译产物：包含平坦拓扑 SSA 指令序列、紧凑状态布局、参数表与绑定采样。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct CompiledGraph {
    pub instructions: Vec<IrInstr>,
    pub output: ValId,
    pub is_instrument: bool,
    pub uses_audio_input: bool,
    pub uses_sidechain_input: bool,
    pub state_layout: StateLayout,
    pub parameters: Vec<ParameterDescriptor>,
    pub param_key_to_id: BTreeMap<String, u32>,
    pub samples: Vec<Arc<SampleData>>,
    pub stats: OptimizationStats,
    pub(crate) val_offsets: Vec<usize>,
    pub(crate) total_buffer_slots: usize,
}

impl CompiledGraph {
    pub fn instruction_count(&self) -> usize {
        self.instructions.len()
    }

    pub const fn state_layout(&self) -> StateLayout {
        self.state_layout
    }

    pub fn parameters(&self) -> &[ParameterDescriptor] {
        &self.parameters
    }

    pub fn param_id(&self, key: &str) -> Option<u32> {
        self.param_key_to_id.get(key).copied()
    }

    pub const fn stats(&self) -> OptimizationStats {
        self.stats
    }

    /// 查询编译后的节点图是否包含 `io.sidechain_in` 外部侧链输入节点。
    #[inline]
    pub const fn has_sidechain_input(&self) -> bool {
        self.uses_sidechain_input
    }

    /// 查询 SSA 值在 `EvalBuffers` 中的起始单通道槽位偏移（越界时返回 `None`）。
    #[inline]
    pub fn val_offset(&self, id: ValId) -> Option<usize> {
        self.val_offsets.get(id.0 as usize).copied()
    }

    #[inline]
    pub(crate) fn val_offset_index(&self, id: ValId) -> usize {
        self.val_offsets[id.index()]
    }

    /// 返回编译产物在 `EvalBuffers` 中所需的 64 帧单通道缓冲槽总数。
    #[inline]
    pub const fn total_buffer_slots(&self) -> usize {
        self.total_buffer_slots
    }

    #[inline]
    pub(crate) fn num_values(&self) -> usize {
        self.val_offsets.len()
    }
}

/// 重复区单个携带槽在展开前的 SSA 绑定关系。
#[derive(Debug, Clone)]
#[allow(clippy::struct_field_names)]
pub(crate) struct CarryBinding {
    pub(crate) entry_val: ValId,
    pub(crate) init_val: ValId,
    pub(crate) next_val: ValId,
    pub(crate) exit_val: ValId,
}

/// 展开前的结构化重复区表示（支持嵌套重复区与自底向上 LICM 提升）。
#[derive(Debug, Clone)]
pub(crate) struct RepeatRegion {
    pub(crate) iterations: u32,
    pub(crate) iter_val: ValId,
    pub(crate) carries: Vec<CarryBinding>,
    pub(crate) body: Vec<StructuredStmt>,
}

/// 展开前的结构化 SSA 语句（普通指令或重复区）。
#[derive(Debug, Clone)]
pub(crate) enum StructuredStmt {
    Instr(IrInstr),
    Repeat(RepeatRegion),
}
