use std::fmt;
use std::fs;
use std::io::{self, BufRead, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use aurtrack_command::{DocumentSession, find_by_mcp_name, registry};
use aurtrack_ipc::{ServerConfig, generate_bearer_token, start_server_with_config};
use serde_json::{Value, json};

use crate::args::{CliAction, parse_cli_args};
use crate::backend::McpBackend;
use crate::error::McpError;
use crate::protocol::{
    JSONRPC_INVALID_PARAMS, JSONRPC_INVALID_REQUEST, JSONRPC_METHOD_NOT_FOUND, JSONRPC_PARSE_ERROR,
    MCP_PROTOCOL_VERSION, SERVER_NAME,
};
use crate::server::{McpServer, run_cli_with_io};

fn must_ok<T, E: fmt::Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("预期成功，实际失败：{err:?}"),
    }
}

fn must_some<T>(option: Option<T>, context: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("预期存在值，实际为 None：{context}"),
    }
}

fn must_err<T: fmt::Debug, E>(result: Result<T, E>) -> E {
    match result {
        Ok(value) => panic!("预期失败，实际成功：{value:?}"),
        Err(err) => err,
    }
}

/// 任何读取尝试都会立刻 panic，用于证明 `--help` / `--version` 绝不触碰标准输入。
struct PanicReader;

impl Read for PanicReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        panic!("预期不读取 stdin，但触发了 Read::read")
    }
}

impl BufRead for PanicReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        panic!("预期不读取 stdin，但触发了 BufRead::fill_buf")
    }

    fn consume(&mut self, _amt: usize) {
        panic!("预期不读取 stdin，但触发了 BufRead::consume")
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let token = must_ok(generate_bearer_token());
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-mcp-test-{label}-{}-{}",
            std::process::id(),
            &token[..16]
        ));
        must_ok(fs::create_dir_all(&dir));
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_session_lines(server: &mut McpServer, lines: &[String]) -> (Vec<Value>, String) {
    let input = format!("{}\n", lines.join("\n"));
    let mut reader = Cursor::new(input.into_bytes());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    must_ok(server.serve(&mut reader, &mut stdout, &mut stderr));

    let out_text = must_ok(String::from_utf8(stdout));
    let err_text = must_ok(String::from_utf8(stderr));
    let responses = out_text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| must_ok(serde_json::from_str::<Value>(line)))
        .collect();
    (responses, err_text)
}

fn call_tool(server: &mut McpServer, id: u64, name: &str, arguments: &Value) -> (bool, Value) {
    let line = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    })
    .to_string();
    let response = must_some(server.handle_line(&line), "tools/call 应返回响应帧");
    let value = must_ok(serde_json::to_value(response));
    let result = must_some(value.get("result"), "tools/call 响应缺少 result");
    let is_error = must_some(
        result.get("isError").and_then(Value::as_bool),
        "tools/call 响应缺少布尔字段 isError",
    );
    let text = must_some(
        result.pointer("/content/0/text").and_then(Value::as_str),
        "tools/call 响应缺少 content[0].text",
    );
    (is_error, must_ok(serde_json::from_str::<Value>(text)))
}

#[test]
fn cli_help_and_version_exit_zero_without_touching_stdio_or_ipc() {
    for flag in ["--help", "-h", "--version", "-V"] {
        let mut reader = PanicReader;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_cli_with_io([flag], &mut reader, &mut stdout, &mut stderr);

        assert_eq!(code, ExitCode::SUCCESS);
        assert!(must_ok(String::from_utf8(stdout)).contains(SERVER_NAME));
        assert_eq!(stderr, [] as [u8; 0]);
    }

    assert!(matches!(
        must_ok(parse_cli_args(["--local", "--audio", "--project", "demo"])),
        CliAction::Serve(opts)
            if opts.local && opts.audio && opts.project == Some(PathBuf::from("demo"))
    ));
    for (args, expected) in [
        (["--audio"].as_slice(), "--local"),
        (["--project", "demo"].as_slice(), "--local"),
        (["--local", "--session", "s.json"].as_slice(), "互斥"),
        (["--unknown"].as_slice(), "--help"),
    ] {
        let msg = must_err(parse_cli_args(args.iter().copied())).to_string();
        assert!(msg.contains(expected), "实际错误：{msg}");
    }
}

#[test]
fn initialize_notifications_ping_and_tools_list_match_registry() {
    let mut server = McpServer::new(McpBackend::ipc_with_session_file(
        std::env::temp_dir().join("aurtrack-nonexistent-session.json"),
    ));

    let lines = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}).to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 1}})
            .to_string(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}).to_string(),
    ];

    let (responses, stderr) = run_session_lines(&mut server, &lines);
    assert_eq!(stderr, "");
    assert_eq!(responses.len(), 3);

    assert_eq!(responses[0]["id"], json!(1));
    assert_eq!(
        responses[0]["result"]["protocolVersion"],
        json!(MCP_PROTOCOL_VERSION)
    );
    assert_eq!(
        responses[0]["result"]["serverInfo"]["name"],
        json!(SERVER_NAME)
    );
    assert_eq!(
        responses[0]["result"]["capabilities"]["tools"]["listChanged"],
        json!(false)
    );

    // 两条 notification 不产生任何响应帧，紧随其后的应是 ping 与 tools/list。
    assert_eq!(responses[1]["id"], json!(2));
    assert_eq!(responses[1]["result"], json!({}));

    assert_eq!(responses[2]["id"], json!(3));
    let tools = must_some(
        responses[2]
            .pointer("/result/tools")
            .and_then(Value::as_array),
        "tools/list 缺少 tools 数组",
    );
    assert_eq!(tools.len(), registry().len());

    for tool in tools {
        let name = must_some(tool.get("name").and_then(Value::as_str), "工具缺少 name");
        let desc = must_some(
            tool.get("description").and_then(Value::as_str),
            "工具缺少 description",
        );
        assert_ne!(desc, "");
        assert!(find_by_mcp_name(name).is_some());

        let schema = must_some(tool.get("inputSchema"), "工具缺少 inputSchema");
        assert_eq!(schema["type"], json!("object"));
        assert_eq!(schema["properties"]["dry_run"]["type"], json!("boolean"));
        assert_eq!(schema["properties"]["gesture_id"]["type"], json!("string"));

        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            assert!(!required.iter().any(|item| item == "dry_run"));
            assert!(!required.iter().any(|item| item == "gesture_id"));
        }
    }
}

#[test]
fn local_mode_supports_project_create_batch_dry_run_summary_and_undo() {
    let mut server = McpServer::new(must_ok(McpBackend::local(false, None)));

    let (is_err, created) = call_tool(
        &mut server,
        1,
        "aurtrack_project_create",
        &json!({ "name": "MCP 本地集成工程" }),
    );
    assert!(!is_err);
    assert_eq!(created["ok"], json!(true));

    let batch_commands = json!([
        {
            "cmd": "track.create",
            "args": { "id": "trk-lead", "name": "Lead", "kind": "midi" }
        },
        {
            "cmd": "clip.create",
            "args": {
                "id": "clp-main",
                "track_id": "trk-lead",
                "name": "主旋律",
                "start": 0,
                "duration": 3840
            }
        },
        {
            "cmd": "note.add",
            "args": {
                "track_id": "trk-lead",
                "clip_id": "clp-main",
                "note": { "pitch": 60, "start": 0, "duration": 960, "velocity": 0.85 }
            }
        }
    ]);

    // 先以 dry_run = true 预演整批事务，确认校验通过但零写入。
    let (is_err, dry_resp) = call_tool(
        &mut server,
        2,
        "aurtrack_transaction_batch",
        &json!({ "commands": batch_commands, "label": "预演批处理", "dry_run": true }),
    );
    assert!(!is_err);
    assert_eq!(dry_resp["ok"], json!(true));
    assert_eq!(dry_resp["dry_run"], json!(true));

    let (is_err, summary_before) =
        call_tool(&mut server, 3, "aurtrack_project_summary", &json!({}));
    assert!(!is_err);
    assert_eq!(summary_before["data"]["counts"]["tracks"], json!(0));

    // 再以 dry_run = false 正式提交，并检查摘要与单次撤销回滚整批事务。
    let (is_err, commit_resp) = call_tool(
        &mut server,
        4,
        "aurtrack_transaction_batch",
        &json!({ "commands": batch_commands, "label": "写入轨道与音符", "dry_run": false }),
    );
    assert!(!is_err);
    assert_eq!(commit_resp["ok"], json!(true));
    assert_eq!(commit_resp["dry_run"], json!(false));
    assert!(commit_resp["undo_token"].is_string());

    let (is_err, summary_after) = call_tool(&mut server, 5, "aurtrack_project_summary", &json!({}));
    assert!(!is_err);
    assert_eq!(summary_after["data"]["counts"]["tracks"], json!(1));
    assert_eq!(summary_after["data"]["counts"]["clips"], json!(1));
    assert_eq!(summary_after["data"]["counts"]["notes"], json!(1));

    let (is_err, undo_resp) = call_tool(&mut server, 6, "aurtrack_history_undo", &json!({}));
    assert!(!is_err);
    assert_eq!(undo_resp["ok"], json!(true));
    assert_eq!(undo_resp["data"]["undone"], json!(true));

    let (is_err, summary_undone) =
        call_tool(&mut server, 7, "aurtrack_project_summary", &json!({}));
    assert!(!is_err);
    assert_eq!(summary_undone["data"]["counts"]["tracks"], json!(0));

    // 验证 gesture_id 信封字段会被剥离，不触发参数结构体的 deny_unknown_fields 校验错误。
    let (is_err, updated) = call_tool(
        &mut server,
        8,
        "aurtrack_project_update",
        &json!({ "tempo": 128.0, "gesture_id": "tempo-drag-1" }),
    );
    assert!(!is_err);
    assert_eq!(updated["ok"], json!(true));
}

#[test]
fn protocol_errors_keep_server_alive_and_enforce_bounded_lines() {
    let mut server = McpServer::new(McpBackend::custom(|_| json!({ "ok": true, "data": {} })));

    let lines = vec![
        "{bad json".to_owned(),
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "track_create", "arguments": {} },
        })
        .to_string(),
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "aurtrack_nonexistent_tool", "arguments": {} },
        })
        .to_string(),
        json!({"jsonrpc": "2.0", "id": 12, "method": "unknown/method"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 13, "method": "ping"}).to_string(),
    ];

    let (responses, stderr) = run_session_lines(&mut server, &lines);
    assert_eq!(stderr, "");
    assert_eq!(responses.len(), 5);

    assert_eq!(responses[0]["id"], Value::Null);
    assert_eq!(responses[0]["error"]["code"], json!(JSONRPC_PARSE_ERROR));
    assert_eq!(responses[1]["id"], json!(10));
    assert_eq!(responses[1]["error"]["code"], json!(JSONRPC_INVALID_PARAMS));
    assert_eq!(responses[2]["id"], json!(11));
    assert_eq!(responses[2]["error"]["code"], json!(JSONRPC_INVALID_PARAMS));
    assert_eq!(responses[3]["id"], json!(12));
    assert_eq!(
        responses[3]["error"]["code"],
        json!(JSONRPC_METHOD_NOT_FOUND)
    );
    assert_eq!(responses[4]["id"], json!(13));
    assert_eq!(responses[4]["result"], json!({}));

    let mut bounded =
        McpServer::new(McpBackend::custom(|_| json!({ "ok": true }))).with_max_line_bytes(64);
    let mut reader = Cursor::new(vec![b'a'; 128]);
    let mut stdout = Vec::new();
    let mut err_buf = Vec::new();
    let err = must_err(bounded.serve(&mut reader, &mut stdout, &mut err_buf));
    assert!(matches!(err, McpError::FrameTooLarge { max_bytes: 64 }));
    let err_line = must_ok(String::from_utf8(stdout));
    let err_json: Value = must_ok(serde_json::from_str(err_line.trim()));
    assert_eq!(err_json["error"]["code"], json!(JSONRPC_INVALID_REQUEST));
}

#[test]
fn ipc_mode_connects_lazily_and_executes_tool_calls_end_to_end() {
    let temp = TempDirGuard::new("ipc-lazy");
    let session_file = temp.path().join("session.json");
    let mut server = McpServer::new(McpBackend::ipc_with_session_file(&session_file));

    // 桌面端尚未启动时，initialize 与 tools/list 必须均成功。
    let init_resp = must_some(
        server.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#),
        "initialize 应成功",
    );
    assert!(init_resp.error.is_none());
    let list_resp = must_some(
        server.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#),
        "tools/list 应成功",
    );
    assert!(list_resp.error.is_none());

    // 未启动桌面端时的 tools/call 返回 MCP isError=true 载荷，且不崩溃服务端。
    let (is_err, offline_env) = call_tool(&mut server, 3, "aurtrack_project_summary", &json!({}));
    assert!(is_err);
    assert_eq!(offline_env["ok"], json!(false));
    assert_eq!(offline_env["error"]["code"], json!("session_not_running"));

    // 启动隔离测试 IPC 服务端后，同一 McpServer 实例自动懒连接并完成端到端调用。
    let session = Arc::new(Mutex::new(DocumentSession::new()));
    let handler_session = Arc::clone(&session);
    let mut ipc_handle = must_ok(start_server_with_config(
        ServerConfig::new(&session_file),
        move |req| match handler_session.lock() {
            Ok(mut guard) => guard.execute(req),
            Err(_) => Err(aurtrack_command::CommandError::InternalError(
                "测试会话锁中毒".to_owned(),
            )),
        },
    ));

    let (is_err, create_env) = call_tool(
        &mut server,
        4,
        "aurtrack_project_create",
        &json!({ "name": "IPC 联调工程" }),
    );
    assert!(!is_err);
    assert_eq!(create_env["ok"], json!(true));

    let (is_err, summary_env) = call_tool(&mut server, 5, "aurtrack_project_summary", &json!({}));
    assert!(!is_err);
    assert_eq!(summary_env["ok"], json!(true));
    assert_eq!(summary_env["data"]["name"], json!("IPC 联调工程"));

    // 远端业务错误返回 isError=true 且保留稳定错误码，不破坏已建立的 IPC 连接。
    let (is_err, undo_err) = call_tool(&mut server, 6, "aurtrack_history_undo", &json!({}));
    assert!(is_err);
    assert_eq!(undo_err["ok"], json!(false));
    assert_eq!(undo_err["error"]["code"], json!("nothing_to_undo"));

    let (is_err, describe_env) = call_tool(
        &mut server,
        7,
        "aurtrack_system_describe",
        &json!({ "prefix": "history.", "limit": 10 }),
    );
    assert!(!is_err);
    assert_eq!(describe_env["ok"], json!(true));

    ipc_handle.shutdown();
}
