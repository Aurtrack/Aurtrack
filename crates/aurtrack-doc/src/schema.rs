use schemars::schema::RootSchema;
use schemars::schema_for;

use crate::error::DocError;
use crate::model::Project;

/// 生成 `Project` 根工程文档的 JSON Schema 对象，供 CLI、前端与 MCP 契约共享。
pub fn project_json_schema() -> RootSchema {
    schema_for!(Project)
}

/// 将 `Project` 的 JSON Schema 序列化为格式化的 JSON 字符串。
pub fn project_schema_json() -> Result<String, DocError> {
    Ok(serde_json::to_string_pretty(&project_json_schema())?)
}
