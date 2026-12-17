mod freeze;
mod midi;
mod midi_io;
mod plugins;
mod preset;
mod project_ops;
mod recording;
mod transport;

use std::path::{Path, PathBuf};

use aurtrack_command::CommandError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// 统一反序列化运行时命令参数：将缺省的 `null` 归一化为空对象 `{}`。
pub(crate) fn parse_args<T: DeserializeOwned>(raw: Value) -> Result<T, CommandError> {
    let normalized = if raw.is_null() {
        Value::Object(Map::new())
    } else {
        raw
    };
    serde_json::from_value(normalized).map_err(|err| CommandError::InvalidArgs(err.to_string()))
}

/// 将可序列化响应结构转换为 `serde_json::Value`。
pub(crate) fn to_json<T: Serialize>(value: &T) -> Result<Value, CommandError> {
    serde_json::to_value(value)
        .map_err(|err| CommandError::InternalError(format!("序列化命令响应失败：{err}")))
}

/// 解析保存/导出归档使用的工程目录路径。
pub(crate) fn resolve_save_dir(
    explicit: Option<&str>,
    current_dir: Option<&Path>,
) -> Result<PathBuf, CommandError> {
    if let Some(dir) = explicit {
        if dir.trim().is_empty() {
            return Err(CommandError::ValidationFailed(
                "工程目录路径不能为空白字符串".to_owned(),
            ));
        }
        return Ok(PathBuf::from(dir));
    }
    current_dir.map(Path::to_path_buf).ok_or_else(|| {
        CommandError::InvalidArgs("尚未关联工程目录，请显式传入 dir 参数".to_owned())
    })
}
