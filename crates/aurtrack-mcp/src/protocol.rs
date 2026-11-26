use aurtrack_command::{CommandRequest, CommandSpec, find_by_mcp_name, registry};
use serde::Serialize;
use serde_json::{Map, Value, json};

/// JSON-RPC 2.0 协议版本字符串。
pub const JSONRPC_VERSION: &str = "2.0";

/// Aurtrack MCP 服务端声明支持的 Model Context Protocol 协议版本。
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// MCP `serverInfo.name` 标识。
pub const SERVER_NAME: &str = "aurtrack-mcp";

/// MCP `serverInfo.version` 版本号（与 crate 版本同步）。
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// JSON-RPC 2.0 解析失败错误码。
pub const JSONRPC_PARSE_ERROR: i64 = -32700;

/// JSON-RPC 2.0 非法请求错误码。
pub const JSONRPC_INVALID_REQUEST: i64 = -32600;

/// JSON-RPC 2.0 未找到方法错误码。
pub const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;

/// JSON-RPC 2.0 参数非法错误码。
pub const JSONRPC_INVALID_PARAMS: i64 = -32602;

/// JSON-RPC 2.0 内部错误码。
pub const JSONRPC_INTERNAL_ERROR: i64 = -32603;

/// JSON-RPC 2.0 错误体。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
}

/// JSON-RPC 2.0 响应帧（成功时携带 `result`，失败时携带 `error`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    /// 构造成功响应帧。
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: Some(result),
            error: None,
        }
    }

    /// 构造错误响应帧。
    pub fn error(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION,
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// 解析后的单条 JSON-RPC 2.0 入站消息（显式保留 `id` 键是否存在以准确区分通知与请求）。
#[derive(Debug, Clone)]
pub(crate) struct IncomingRequest {
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    pub(crate) params: Option<Value>,
}

/// 解析单行 JSON-RPC 2.0 请求文本；语法损坏返回 `-32700`，结构违约返回 `-32600`。
pub(crate) fn parse_incoming_line(line: &str) -> Result<IncomingRequest, JsonRpcResponse> {
    let parsed: Value = serde_json::from_str(line).map_err(|err| {
        JsonRpcResponse::error(
            Value::Null,
            JSONRPC_PARSE_ERROR,
            format!("JSON-RPC 报文解析失败：{err}"),
        )
    })?;

    let Value::Object(mut map) = parsed else {
        return Err(JsonRpcResponse::error(
            Value::Null,
            JSONRPC_INVALID_REQUEST,
            "JSON-RPC 请求必须为 JSON 对象",
        ));
    };

    // 手动从 Map 取出 `id` 而非依赖 serde `Option<Value>`，避免把显式 `"id": null` 误判为无 id 通知。
    let raw_id = map.remove("id");
    if let Some(id_val) = &raw_id
        && !matches!(id_val, Value::String(_) | Value::Number(_) | Value::Null)
    {
        return Err(JsonRpcResponse::error(
            Value::Null,
            JSONRPC_INVALID_REQUEST,
            "JSON-RPC 请求字段 `id` 必须为字符串、数字或 null",
        ));
    }

    let response_id = raw_id.clone().unwrap_or(Value::Null);
    match map.remove("jsonrpc") {
        Some(Value::String(version)) if version == JSONRPC_VERSION => {},
        _ => {
            return Err(JsonRpcResponse::error(
                response_id,
                JSONRPC_INVALID_REQUEST,
                "JSON-RPC 请求缺少或不支持的 `jsonrpc` 版本，期望 \"2.0\"",
            ));
        },
    }

    let method = match map.remove("method") {
        Some(Value::String(name)) if !name.is_empty() => name,
        _ => {
            return Err(JsonRpcResponse::error(
                response_id,
                JSONRPC_INVALID_REQUEST,
                "JSON-RPC 请求缺少有效的字符串字段 `method`",
            ));
        },
    };

    let params = map.remove("params");
    Ok(IncomingRequest {
        id: raw_id,
        method,
        params,
    })
}

/// 构造 MCP `initialize` 响应载荷。
pub fn initialize_result() -> Value {
    json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "capabilities": {
            "tools": {
                "listChanged": false,
            },
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION,
        },
    })
}

/// 动态从 `aurtrack_command::registry()` 生成 MCP `tools/list` 完整工具目录，杜绝手写漂移副本。
pub fn tools_list_result() -> Value {
    let tools: Vec<Value> = registry()
        .iter()
        .map(|spec| {
            json!({
                "name": spec.mcp_name,
                "description": spec.summary,
                "inputSchema": build_enriched_input_schema(spec),
            })
        })
        .collect();

    json!({ "tools": tools })
}

/// 将 `schemars` 自动生成的命令参数 Schema 注入可选的 `dry_run` 与 `gesture_id` 信封属性。
pub fn build_enriched_input_schema(spec: &CommandSpec) -> Value {
    let mut schema =
        serde_json::to_value(spec.args_schema()).unwrap_or_else(|_| json!({ "type": "object" }));
    if !schema.is_object() {
        schema = json!({ "type": "object" });
    }

    if let Some(root) = schema.as_object_mut() {
        root.entry("type".to_owned())
            .or_insert_with(|| Value::String("object".to_owned()));

        // 空参数结构体（如 `EmptyArgs`）在 schemars 中可能省略 `properties`，这里确保始终存在对象容器。
        let props_entry = root
            .entry("properties".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !props_entry.is_object() {
            *props_entry = Value::Object(Map::new());
        }
        if let Some(props) = props_entry.as_object_mut() {
            props.insert(
                "dry_run".to_owned(),
                json!({
                    "type": "boolean",
                    "description": "仅预演校验，不写入状态或撤销栈",
                }),
            );
            props.insert(
                "gesture_id".to_owned(),
                json!({
                    "type": "string",
                    "description": "连续手势合并撤销标识",
                }),
            );
        }
    }

    schema
}

/// 解析 MCP `tools/call` 参数：严格经由注册表精确反查命令 ID，并剥离信封字段 `dry_run` 与 `gesture_id`。
pub fn parse_tool_call(params: Option<Value>) -> Result<CommandRequest, (i64, String)> {
    let Some(Value::Object(mut obj)) = params else {
        return Err((
            JSONRPC_INVALID_PARAMS,
            "tools/call 参数 `params` 必须为 JSON 对象".to_owned(),
        ));
    };

    let name = match obj.remove("name") {
        Some(Value::String(name)) if !name.is_empty() => name,
        _ => {
            return Err((
                JSONRPC_INVALID_PARAMS,
                "tools/call 缺少有效的字符串参数 `name`".to_owned(),
            ));
        },
    };

    // 严格通过静态注册表双向查表还原命令 ID，严禁做任何脆弱的字符串替换猜测。
    let Some(spec) = find_by_mcp_name(&name) else {
        return Err((
            JSONRPC_INVALID_PARAMS,
            format!("未知的 MCP 工具 `{name}`，请先通过 tools/list 查询可用工具"),
        ));
    };

    let mut args_map = match obj.remove("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => {
            return Err((
                JSONRPC_INVALID_PARAMS,
                "tools/call 的 `arguments` 字段必须为 JSON 对象".to_owned(),
            ));
        },
    };

    // 在反序列化强类型 Rust 参数前弹出信封控制字段，兼容各参数结构体的 `deny_unknown_fields`。
    let dry_run = match args_map.remove("dry_run") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => flag,
        Some(_) => {
            return Err((
                JSONRPC_INVALID_PARAMS,
                "参数 `dry_run` 必须为布尔类型（true/false）".to_owned(),
            ));
        },
    };

    let gesture_id = match args_map.remove("gesture_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id),
        Some(_) => {
            return Err((
                JSONRPC_INVALID_PARAMS,
                "参数 `gesture_id` 必须为字符串类型".to_owned(),
            ));
        },
    };

    let mut request = CommandRequest::new(spec.id, Value::Object(args_map)).with_dry_run(dry_run);
    if let Some(gesture_id) = gesture_id {
        request = request.with_gesture_id(gesture_id);
    }

    Ok(request)
}

/// 将后端返回的统一命令响应信封封装为 MCP `tools/call` 结果载荷（根据 `ok` 设置 `isError`）。
pub fn tool_call_result(envelope: &Value) -> Value {
    let ok = envelope.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let (compact_text, is_error) = match serde_json::to_string(envelope) {
        Ok(text) => (text, !ok),
        Err(err) => (
            json!({
                "ok": false,
                "error": {
                    "code": "internal_error",
                    "message": format!("序列化命令响应信封失败：{err}"),
                },
            })
            .to_string(),
            true,
        ),
    };

    json!({
        "content": [
            {
                "type": "text",
                "text": compact_text,
            }
        ],
        "isError": is_error,
    })
}
