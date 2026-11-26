use std::fmt;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aurtrack_command::{CommandError, DocumentSession};
use aurtrack_ipc::{ServerConfig, generate_bearer_token, start_server_with_config};
use serde_json::{Value, json};

use crate::{EXIT_ERROR, EXIT_OK, run_cli};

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

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let token = must_ok(generate_bearer_token());
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-cli-test-{label}-{}-{}",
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

fn invoke(args: &[&str], stdin_bytes: &[u8]) -> (i32, String, String) {
    let mut stdin = Cursor::new(stdin_bytes);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let code = run_cli(args, &mut stdin, &mut stdout, &mut stderr);
    let out_text = must_ok(String::from_utf8(stdout));
    let err_text = must_ok(String::from_utf8(stderr));
    (code, out_text, err_text)
}

fn parse_single_json(text: &str) -> Value {
    must_ok(serde_json::from_str(text.trim()))
}

fn parse_jsonl(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| must_ok(serde_json::from_str(line)))
        .collect()
}

#[test]
fn help_and_version_succeed_without_ipc_server() {
    let dir = TempDirGuard::new("help-no-ipc");
    let nonexistent = dir.path().join("missing-session.json");
    let nonexistent_str = must_some(nonexistent.to_str(), "临时路径应为 UTF-8");

    for args in [
        vec!["--help"],
        vec!["-h"],
        vec!["--session", nonexistent_str, "--help"],
    ] {
        let (code, stdout, stderr) = invoke(&args, b"");
        assert_eq!(code, EXIT_OK);
        assert!(stdout.contains("aurtrack"));
        assert!(stdout.contains("system.describe"));
        assert!(stdout.contains("--local"));
        assert_eq!(stderr, "");
    }

    for args in [vec!["--version"], vec!["-V"]] {
        let (code, stdout, stderr) = invoke(&args, b"");
        assert_eq!(code, EXIT_OK);
        assert!(stdout.contains("aurtrack"));
        assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(stderr, "");
    }
}

#[test]
fn local_system_describe_supports_compact_pretty_args_and_dry_run() {
    let (code, stdout, stderr) = invoke(&["--local", "system.describe"], b"");
    assert_eq!(code, EXIT_OK);
    assert_eq!(stderr, "");
    assert_eq!(stdout.lines().count(), 1, "默认应输出单行紧凑 JSON");
    let value = parse_single_json(&stdout);
    assert_eq!(value["ok"], Value::Bool(true));
    let commands = must_some(value["data"]["commands"].as_array(), "应包含 commands 数组");
    assert_ne!(commands.as_slice(), &[] as &[Value]);

    let (pretty_code, pretty_out, pretty_err) = invoke(
        &[
            "--local",
            "--pretty",
            "--args",
            r#"{"id":"system.describe"}"#,
            "system.describe",
        ],
        b"",
    );
    assert_eq!(pretty_code, EXIT_OK);
    assert_eq!(pretty_err, "");
    assert!(
        pretty_out.lines().count() > 3,
        "--pretty 应输出多行缩进 JSON"
    );
    let pretty_val = parse_single_json(&pretty_out);
    assert_eq!(pretty_val["ok"], Value::Bool(true));
    assert_eq!(pretty_val["data"]["total"], json!(1));

    let (dry_code, dry_out, _) = invoke(
        &[
            "--local",
            "--dry-run",
            "--gesture",
            "g-test",
            "system.describe",
            r#"{"prefix":"track."}"#,
        ],
        b"",
    );
    assert_eq!(dry_code, EXIT_OK);
    let dry_val = parse_single_json(&dry_out);
    assert_eq!(dry_val["ok"], Value::Bool(true));
    assert_eq!(dry_val["dry_run"], Value::Bool(true));
}

#[test]
fn local_stdin_persists_session_and_recovers_from_malformed_lines() {
    let script = concat!(
        "{\"cmd\":\"project.create\",\"args\":{\"name\":\"CLI Demo\"}}\n",
        "\n",
        "   \t  \n",
        "{not valid json\n",
        "{\"args\":{\"name\":\"missing-cmd\"}}\n",
        "{\"cmd\":\"track.create\",\"args\":{\"name\":\"Lead\",\"kind\":\"midi\"}}\n",
        "{\"cmd\":\"project.summary\"}\n",
    );

    let (code, stdout, stderr) = invoke(&["--local", "--stdin"], script.as_bytes());
    // 中间存在坏行，因此退出码为 1，但后续有效命令仍应在同一会话内成功执行。
    assert_eq!(code, EXIT_ERROR);
    assert_eq!(stderr, "");

    let lines = parse_jsonl(&stdout);
    assert_eq!(lines.len(), 5);
    assert_eq!(lines[0]["ok"], Value::Bool(true));
    assert_eq!(lines[1]["ok"], Value::Bool(false));
    assert_eq!(lines[1]["error"]["code"], json!("invalid_args"));
    assert_eq!(lines[2]["ok"], Value::Bool(false));
    assert_eq!(lines[2]["error"]["code"], json!("invalid_args"));
    assert_eq!(lines[3]["ok"], Value::Bool(true));
    assert_eq!(lines[4]["ok"], Value::Bool(true));
    assert_eq!(lines[4]["data"]["name"], json!("CLI Demo"));
    assert_eq!(lines[4]["data"]["counts"]["tracks"], json!(1));
    assert_eq!(lines[4]["data"]["tracks"][0]["name"], json!("Lead"));

    let clean_script = concat!(
        "{\"cmd\":\"project.create\",\"args\":{\"name\":\"Clean Session\"}}\n",
        "{\"cmd\":\"track.create\",\"args\":{\"name\":\"Bass\",\"kind\":\"midi\"}}\n",
        "{\"cmd\":\"project.summary\"}\n",
    );
    let (clean_code, clean_out, _) = invoke(&["--local", "--stdin"], clean_script.as_bytes());
    assert_eq!(clean_code, EXIT_OK);
    let clean_lines = parse_jsonl(&clean_out);
    assert_eq!(clean_lines.len(), 3);
    assert!(
        clean_lines
            .iter()
            .all(|item| item["ok"] == Value::Bool(true))
    );
}

#[test]
fn ipc_mode_executes_commands_against_document_session_server() {
    let dir = TempDirGuard::new("ipc-server");
    let session_path = dir.path().join("session.json");
    let session_str = must_some(session_path.to_str(), "会话路径应为 UTF-8");

    let doc_session = Mutex::new(DocumentSession::new());
    let server = must_ok(start_server_with_config(
        ServerConfig::new(&session_path),
        move |request| {
            let mut guard = doc_session
                .lock()
                .map_err(|_| CommandError::InternalError("测试会话锁中毒".to_owned()))?;
            guard.execute(request)
        },
    ));

    let (code, stdout, stderr) = invoke(&["--session", session_str, "system.describe"], b"");
    assert_eq!(code, EXIT_OK);
    assert_eq!(stderr, "");
    let resp = parse_single_json(&stdout);
    assert_eq!(resp["ok"], Value::Bool(true));
    assert!(resp["data"]["commands"].is_array());

    let ipc_batch = concat!(
        "{\"cmd\":\"project.create\",\"args\":{\"name\":\"IPC Song\"}}\n",
        "{\"cmd\":\"track.create\",\"args\":{\"name\":\"Drums\",\"kind\":\"midi\"}}\n",
        "{\"cmd\":\"project.summary\"}\n",
    );
    let (batch_code, batch_out, batch_err) =
        invoke(&["--session", session_str, "--stdin"], ipc_batch.as_bytes());
    assert_eq!(batch_code, EXIT_OK);
    assert_eq!(batch_err, "");
    let batch_lines = parse_jsonl(&batch_out);
    assert_eq!(batch_lines.len(), 3);
    assert_eq!(batch_lines[2]["data"]["name"], json!("IPC Song"));
    assert_eq!(batch_lines[2]["data"]["counts"]["tracks"], json!(1));

    // 服务端返回的业务错误应保持原错误码，不误报为未连接。
    let (err_code, err_out, err_stderr) =
        invoke(&["--session", session_str, "nonexistent.command"], b"");
    assert_eq!(err_code, EXIT_ERROR);
    assert_eq!(err_stderr, "");
    let err_json = parse_single_json(&err_out);
    assert_eq!(err_json["ok"], Value::Bool(false));
    assert_eq!(err_json["error"]["code"], json!("unknown_command"));

    drop(server);
}

#[test]
fn missing_ipc_session_returns_structured_error_and_chinese_hint() {
    let dir = TempDirGuard::new("missing-ipc");
    let missing = dir.path().join("no-such-session.json");
    let missing_str = must_some(missing.to_str(), "路径应为 UTF-8");

    let (code, stdout, stderr) = invoke(&["--session", missing_str, "system.describe"], b"");
    assert_eq!(code, EXIT_ERROR);

    let resp = parse_single_json(&stdout);
    assert_eq!(resp["ok"], Value::Bool(false));
    assert_eq!(resp["error"]["code"], json!("session_not_running"));
    let msg = must_some(resp["error"]["message"].as_str(), "应包含错误 message");
    assert!(msg.contains("--local"));
    assert!(stderr.contains("--local"));
    assert!(stderr.contains("桌面端"));
}

#[test]
fn local_project_and_hold_flags_work_end_to_end() {
    let dir = TempDirGuard::new("project-preload");
    let project_dir = dir.path().join("demo-song");
    let project_str = must_some(project_dir.to_str(), "工程路径应为 UTF-8");

    let save_line = must_ok(serde_json::to_string(&json!({
        "cmd": "project.save",
        "args": { "dir": project_str }
    })));
    let setup_script = format!(
        "{}\n{}\n{save_line}\n",
        r#"{"cmd":"project.create","args":{"name":"Saved Song"}}"#,
        r#"{"cmd":"track.create","args":{"name":"Pad","kind":"midi"}}"#
    );
    let (setup_code, _, _) = invoke(&["--local", "--stdin"], setup_script.as_bytes());
    assert_eq!(setup_code, EXIT_OK);

    let (code, stdout, stderr) = invoke(
        &[
            "--local",
            "--project",
            project_str,
            "--hold",
            "project.summary",
        ],
        b"\n",
    );
    assert_eq!(code, EXIT_OK);
    assert_eq!(stdout.lines().count(), 1, "预加载工程成功时不应污染 stdout");
    let summary = parse_single_json(&stdout);
    assert_eq!(summary["ok"], Value::Bool(true));
    assert_eq!(summary["data"]["name"], json!("Saved Song"));
    assert_eq!(summary["data"]["counts"]["tracks"], json!(1));
    assert!(stderr.contains("EOF"));
}

#[test]
fn invalid_flag_combinations_fail_cleanly_before_backend() {
    let cases: &[&[&str]] = &[
        &[],
        &["--unknown-flag"],
        &["--audio", "system.describe"],
        &["--project", "./demo", "system.describe"],
        &["--hold", "system.describe"],
        &["--local", "--session", "s.json", "system.describe"],
        &["--local", "--stdin", "system.describe"],
        &["--local", "--args", "{}", "system.describe", "{}"],
        &["--local", "system.describe", "[1,2,3]"],
        &["--local", "system.describe", "{bad"],
    ];

    for case in cases {
        let (code, stdout, stderr) = invoke(case, b"");
        assert_eq!(code, EXIT_ERROR, "用例应返回失败退出码：{case:?}");
        let resp = parse_single_json(&stdout);
        assert_eq!(
            resp["ok"],
            Value::Bool(false),
            "用例应返回 ok=false：{case:?}"
        );
        assert_eq!(
            resp["error"]["code"],
            json!("invalid_args"),
            "用例应返回 invalid_args：{case:?}"
        );
        assert_ne!(stderr, "");
    }
}
