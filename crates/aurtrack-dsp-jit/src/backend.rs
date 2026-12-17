//! Cranelift JIT 模块初始化、可执行页生命周期管理与 [`SubblockBackend`] 实现。

use core::ffi::c_void;
use core::fmt;
use std::sync::Arc;

use aurtrack_dsp::jit_abi::{JitCallFrame, JitEvalHost, jit_eval_instr};
use aurtrack_dsp::{CompiledGraph, SubblockBackend};
use cranelift_codegen::ir::{AbiParam, types};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::FunctionBuilderContext;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};

use crate::error::JitError;
use crate::lower::lower_graph;
use crate::validate::validate_graph;

/// 跳板函数在 Cranelift JIT 符号表中的注册名。
const EVAL_INSTR_SYMBOL: &str = "aurtrack_jit_eval_instr";
/// 生成的子块内核函数名。
const KERNEL_SYMBOL: &str = "aurtrack_jit_eval_subblock";

/// JIT 生成的子块内核入口签名（与平台默认 C ABI 严格一致）。
type KernelEntry = unsafe extern "C" fn(*mut JitCallFrame, *mut c_void);

/// 编译期 `JITModule` RAII 守卫：确保编译中途出错时也会释放已申请的 JIT 内存。
struct ModuleGuard(Option<JITModule>);

impl ModuleGuard {
    fn take(mut self) -> Option<JITModule> {
        self.0.take()
    }
}

impl Drop for ModuleGuard {
    fn drop(&mut self) {
        if let Some(module) = self.0.take() {
            // SAFETY: 仅在编译失败路径或 `CraneliftKernel` 尚未对外暴露任何函数指针时执行，
            // 没有任何线程持有或正在调用该 `JITModule` 生成的代码。
            unsafe {
                module.free_memory();
            }
        }
    }
}

/// 持有已定型只读可执行代码页的 Cranelift 子块内核。
///
/// `JITModule` 与函数指针同生命周期；当最后一个 `Arc<dyn SubblockBackend>` 在控制线程
/// 释放时，[`Drop`] 显式调用 `JITModule::free_memory` 回收可执行页，绝不泄漏。
struct CraneliftKernel {
    module: Option<JITModule>,
    entry: KernelEntry,
    instruction_count: usize,
}

impl fmt::Debug for CraneliftKernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CraneliftKernel")
            .field("instruction_count", &self.instruction_count)
            .field("entry", &(self.entry as *const ()))
            .finish_non_exhaustive()
    }
}

// SAFETY: `JITModule::finalize_definitions` 在 `compile_kernel` 中已执行完毕且仅调用一次；
// 此后 JIT 代码页为只读可执行内存（macOS aarch64 上由 `cranelift-jit` 完成 W^X 切换），
// 内核本身不含任何内部可变状态。`self.module` 仅在 `Drop` 中被独占消费一次。
unsafe impl Send for CraneliftKernel {}

// SAFETY: 同上；多线程可并发调用 `self.entry`，每次调用仅读写调用方独占传入的
// `JitCallFrame` 与 `JitEvalHost`，共享代码页永不再被写入。
unsafe impl Sync for CraneliftKernel {}

impl Drop for CraneliftKernel {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // SAFETY: `CraneliftKernel` 独占该 `JITModule`，此时 `Arc` 引用计数已归零，
            // 不会再有任何线程持有或执行 `self.entry`，调用 `free_memory` 安全释放代码页。
            unsafe {
                module.free_memory();
            }
        }
    }
}

impl SubblockBackend for CraneliftKernel {
    fn evaluate(&self, frame: &mut JitCallFrame, host: &mut JitEvalHost<'_>) {
        if frame.frames == 0 {
            return;
        }
        let frame_ptr = core::ptr::from_mut(frame);
        let host_ptr = core::ptr::from_mut(host).cast::<c_void>();
        // SAFETY:
        // 1. `self.entry` 指向 `self.module` 中已完成 `finalize_definitions` 的只读可执行函数，
        //    生命周期与 `self` 绑定，调用约定与 `CallConv::triple_default(isa.triple())` 一致。
        // 2. `frame_ptr` 与 `host_ptr` 均由当前独占可变引用派生，在本次调用期间全程有效；
        //    机器码仅在调用 `jit_eval_instr` 时原样传回 `host_ptr`，且返回后立即重新从
        //    `frame_ptr` 加载 `slots_ptr` 与 `is_scalar_ptr`，满足 Stacked/Tree Borrows。
        // 3. `validate_graph` 已在编译期验证全部槽位、标量标志与参数索引边界；机器码仅向
        //    `is_scalar_ptr` 写入 `0` 或 `1`，并将 `frames` 钳制至 `0..=64`。
        unsafe {
            (self.entry)(frame_ptr, host_ptr);
        }
    }
}

fn build_host_isa() -> Result<OwnedTargetIsa, JitError> {
    let mut flag_builder = settings::builder();
    flag_builder
        .set("opt_level", "speed")
        .map_err(|err| JitError::Cranelift(format!("设置 opt_level=speed 失败：{err}")))?;
    flag_builder
        .set("enable_verifier", "true")
        .map_err(|err| JitError::Cranelift(format!("设置 enable_verifier=true 失败：{err}")))?;
    // 与 `JITBuilder::with_flags` 保持一致：禁用近距重定位，避免 Linux/macOS ASLR 下超距跳转失败。
    flag_builder
        .set("use_colocated_libcalls", "false")
        .map_err(|err| {
            JitError::Cranelift(format!("设置 use_colocated_libcalls=false 失败：{err}"))
        })?;
    flag_builder
        .set("is_pic", "false")
        .map_err(|err| JitError::Cranelift(format!("设置 is_pic=false 失败：{err}")))?;

    let isa_builder = cranelift_native::builder()
        .map_err(|msg| JitError::Cranelift(format!("初始化宿主 ISA 失败：{msg}")))?;
    let flags = settings::Flags::new(flag_builder);
    isa_builder
        .finish(flags)
        .map_err(|err| JitError::Cranelift(format!("构造宿主 TargetIsa 失败：{err}")))
}

/// 将 `compiled` 编译为 [`CraneliftKernel`] 并装箱为 `Arc<dyn SubblockBackend>`。
pub(crate) fn compile_kernel(
    compiled: &CompiledGraph,
) -> Result<Arc<dyn SubblockBackend>, JitError> {
    let validated = validate_graph(compiled)?;
    let isa = build_host_isa()?;
    let call_conv = CallConv::triple_default(isa.triple());

    let mut jit_builder = JITBuilder::with_isa(isa, default_libcall_names());
    jit_builder.symbol(
        EVAL_INSTR_SYMBOL,
        (jit_eval_instr as *const ()).cast::<u8>(),
    );
    let mut guard = ModuleGuard(Some(JITModule::new(jit_builder)));

    let Some(module) = guard.0.as_mut() else {
        return Err(JitError::Cranelift("JITModule 初始化异常".to_owned()));
    };
    let ptr_ty = module.target_config().pointer_type();

    let mut eval_sig = module.make_signature();
    eval_sig.call_conv = call_conv;
    eval_sig.params.push(AbiParam::new(ptr_ty));
    eval_sig.params.push(AbiParam::new(ptr_ty));
    eval_sig.params.push(AbiParam::new(types::I32));
    let eval_instr_id = module
        .declare_function(EVAL_INSTR_SYMBOL, Linkage::Import, &eval_sig)
        .map_err(|err| JitError::Cranelift(format!("声明跳板符号失败：{err}")))?;

    let mut kernel_sig = module.make_signature();
    kernel_sig.call_conv = call_conv;
    kernel_sig.params.push(AbiParam::new(ptr_ty));
    kernel_sig.params.push(AbiParam::new(ptr_ty));
    let kernel_id = module
        .declare_function(KERNEL_SYMBOL, Linkage::Export, &kernel_sig)
        .map_err(|err| JitError::Cranelift(format!("声明内核函数失败：{err}")))?;

    let mut ctx = module.make_context();
    ctx.func.signature = kernel_sig;
    let eval_instr_ref = module.declare_func_in_func(eval_instr_id, &mut ctx.func);

    let mut fn_builder_ctx = FunctionBuilderContext::new();
    lower_graph(
        compiled,
        &validated,
        ptr_ty,
        eval_instr_ref,
        &mut ctx.func,
        &mut fn_builder_ctx,
    )?;

    module
        .define_function(kernel_id, &mut ctx)
        .map_err(|err| JitError::Cranelift(format!("编译内核函数失败：{err:?}")))?;
    module.clear_context(&mut ctx);

    // 仅在编译期调用一次 `finalize_definitions`，此后永不再写入代码页。
    module
        .finalize_definitions()
        .map_err(|err| JitError::Cranelift(format!("定型 JIT 可执行页失败：{err}")))?;

    let code_ptr = module.get_finalized_function(kernel_id);
    if code_ptr.is_null() {
        return Err(JitError::Cranelift(
            "JIT 返回了空的内核函数入口指针".to_owned(),
        ));
    }

    // SAFETY: `code_ptr` 指向刚刚在 `module` 中完成定义与 `finalize_definitions` 的函数，
    // 其 Cranelift 签名与调用约定（`CallConv::triple_default`）严格匹配
    // `unsafe extern "C" fn(*mut JitCallFrame, *mut c_void)`，且所有权随后整体移入
    // `CraneliftKernel` 保持与函数指针同生命周期。
    let entry = unsafe { core::mem::transmute::<*const u8, KernelEntry>(code_ptr) };

    Ok(Arc::new(CraneliftKernel {
        module: guard.take(),
        entry,
        instruction_count: compiled.instruction_count(),
    }))
}
