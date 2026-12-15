//! 职责：
//! - 导出仓内真实 CLAP 测试夹具动态库，包含立体声效果器（`dev.aurtrack.fixture.gain`）
//!   与立体声正弦波乐器（`dev.aurtrack.fixture.synth`），用于 `aurtrack-host` 端到端集成测试。
//!
//! 禁止：
//! - 依赖任何 Aurtrack 内部 crate 或外部硬件/网络资源
//! - 在插件代码内手写 `unsafe`（仅放行 `clack_export_entry!` 宏展开的 C ABI 入口符号）

// `clack_export_entry!` 宏展开包含 `#[allow(unsafe_code)]` 与 `#[unsafe(no_mangle)]` 导出 `clap_entry`，
// 因此 crate 顶层使用 `deny` 并在各子模块强制 `forbid(unsafe_code)`。
#![deny(unsafe_code)]

#[forbid(unsafe_code)]
mod gain;
#[forbid(unsafe_code)]
mod gain_gui;
#[forbid(unsafe_code)]
mod synth;

use std::ffi::CStr;

use clack_plugin::entry::prelude::*;
use clack_plugin::prelude::*;

use crate::gain::{GainMainThread, GainPlugin, GainShared};
use crate::synth::{SynthMainThread, SynthPlugin, SynthShared};

/// 测试夹具 CLAP 入口点，对外注册包含 2 个测试插件的工厂。
pub struct FixtureEntry {
    plugin_factory: PluginFactoryWrapper<FixturePluginFactory>,
}

impl std::fmt::Debug for FixtureEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FixtureEntry")
            .finish_non_exhaustive()
    }
}

impl Entry for FixtureEntry {
    fn new(_bundle_path: Option<&CStr>) -> Result<Self, EntryLoadError> {
        Ok(Self {
            plugin_factory: PluginFactoryWrapper::new(FixturePluginFactory::new()),
        })
    }

    fn declare_factories<'a>(&'a self, builder: &mut EntryFactories<'a>) {
        builder.register_factory(&self.plugin_factory);
    }
}

/// 导出 2 个测试插件的 CLAP 工厂。
struct FixturePluginFactory {
    gain_descriptor: PluginDescriptor,
    synth_descriptor: PluginDescriptor,
}

impl FixturePluginFactory {
    fn new() -> Self {
        Self {
            gain_descriptor: gain::descriptor(),
            synth_descriptor: synth::descriptor(),
        }
    }
}

impl PluginFactoryImpl for FixturePluginFactory {
    fn plugin_count(&self) -> u32 {
        2
    }

    fn plugin_descriptor(&self, index: u32) -> Option<&PluginDescriptor> {
        match index {
            0 => Some(&self.gain_descriptor),
            1 => Some(&self.synth_descriptor),
            _ => None,
        }
    }

    fn create_plugin<'a>(
        &'a self,
        host_info: HostInfo<'a>,
        plugin_id: &CStr,
    ) -> Option<PluginInstance<'a>> {
        if self.gain_descriptor.id() == Some(plugin_id) {
            Some(PluginInstance::new::<GainPlugin>(
                host_info,
                &self.gain_descriptor,
                |_host| Ok(GainShared::new()),
                |_host, shared| Ok(GainMainThread::new(shared)),
            ))
        } else if self.synth_descriptor.id() == Some(plugin_id) {
            Some(PluginInstance::new::<SynthPlugin>(
                host_info,
                &self.synth_descriptor,
                |_host| Ok(SynthShared::new()),
                |_host, shared| Ok(SynthMainThread::new(shared)),
            ))
        } else {
            None
        }
    }
}

clack_export_entry!(FixtureEntry);
