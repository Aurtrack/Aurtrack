use std::io;
use std::path::PathBuf;

use thiserror::Error;

/// MCP 服务端在参数解析、本地运行时初始化与标准流传输阶段的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum McpError {
    /// 命令行参数非法、缺失取值或存在互斥组合。
    #[error("命令行参数错误：{0}")]
    InvalidArgs(String),

    /// `--local` 模式下初始化嵌入式无头运行时失败。
    #[error("初始化本地无头运行时失败：{0}")]
    RuntimeInit(String),

    /// `--local --project <dir>` 启动阶段打开指定工程文件夹失败。
    #[error("打开工程目录 `{}` 失败：{reason}", path.display())]
    ProjectOpen { path: PathBuf, reason: String },

    /// 标准输入输出流读写失败。
    #[error("标准输入输出 IO 错误：{0}")]
    Io(#[from] io::Error),

    /// 单行 JSON-RPC 报文超过最大字节上限，拒绝继续读取以防无换行输入导致内存耗尽。
    #[error("单行 JSON-RPC 报文超出最大长度限制（上限 {max_bytes} 字节）")]
    FrameTooLarge { max_bytes: usize },
}
