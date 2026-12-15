//! 职责：
//! - 发现、隔离扫描与内省第三方 CLAP 插件（支持效果器与乐器）
//! - 提供实现 `aurtrack_core::BlockProcessor` 的同步零死锁 `ClapPluginProcessor`
//! - 提供 CLAP 原生 GUI 托管、OS 主线程派发器注入、双向无锁参数反馈与活跃实例注册表
//! - 提供跨平台默认插件目录解析与插件状态 Base64 编解码工具
//!
//! 禁止：
//! - 依赖 `aurtrack-engine`、`aurtrack-doc`、会话或任何 UI crate
//! - 在音频线程 `process`/`reset` 路径内扫描目录、加载动态库、分配堆内存或阻塞加锁

mod clap_handlers;
mod config;
pub mod descriptor;
pub mod error;
mod events;
pub mod gui;
mod gui_host;
mod main_thread;
mod main_thread_ops;
pub mod processor;
pub mod registry;
pub mod scanner;

use base64::Engine;

pub use descriptor::{
    AudioPortSummary, NotePortSummary, PluginCapabilities, PluginInfo, PluginKind, ScanFailure,
    ScanReport, ScannerPayload,
};
pub use error::HostError;
pub use gui::{ClapGuiHandle, GuiEvent, GuiInfo, ParamFeedbackEvent, ParamFeedbackKind};
pub use main_thread::MainThreadDispatcher;
pub use processor::{ClapPluginConfig, ClapPluginProcessor};
pub use registry::ClapGuiRegistry;
pub use scanner::{
    DEFAULT_SCAN_TIMEOUT, ScannerConfig, default_plugin_directory, inspect_plugin_in_process,
    scan_directory, scan_directory_with_config, scan_plugin_in_process, scan_plugin_isolated,
    scan_plugin_isolated_with_config,
};

/// 将插件原始二进制状态编码为标准 Base64 字符串，供工程文档持久化。
pub fn encode_state(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// 将工程文档中保存的 Base64 状态解码为原始字节数组。
///
/// # Errors
/// 当输入字符串不是合法的标准 Base64 时返回 [`HostError::State`]。
pub fn decode_state(encoded: &str) -> Result<Vec<u8>, HostError> {
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| HostError::State(format!("Base64 状态解码失败：{error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_base64_roundtrip_and_invalid_rejected() {
        let raw = b"\x00\x01ATFG\xffhello";
        let encoded = encode_state(raw);
        let decoded = decode_state(&encoded);
        assert_eq!(decoded.ok().as_deref(), Some(raw.as_slice()));
        assert!(decode_state("!!!not-valid-base64!!!").is_err());
    }
}
