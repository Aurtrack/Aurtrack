use std::fmt::Debug;
use std::fs;
use std::io::{BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_ipc::{
    CODE_UNAUTHORIZED, IpcClient, IpcError, ServerConfig, WireResponse, generate_bearer_token,
    read_bounded_line, read_session_file, start_server_with_config,
};
use serde_json::json;

fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("预期执行成功，实际失败：{err:?}"),
    }
}

fn must_err<T: Debug, E>(result: Result<T, E>) -> E {
    match result {
        Ok(value) => panic!("预期执行失败，实际成功：{value:?}"),
        Err(err) => err,
    }
}

/// 每个测试独占一个临时目录，绝不触碰用户默认的 `session.json`。
struct TestTempDir(PathBuf);

impl TestTempDir {
    fn new(name: &str) -> Self {
        let nonce = must_ok(generate_bearer_token());
        let dir = std::env::temp_dir().join(format!(
            "aurtrack-ipc-it-{name}-{}-{}",
            std::process::id(),
            &nonce[..16]
        ));
        must_ok(fs::create_dir_all(&dir));
        Self(dir)
    }

    fn session_file(&self) -> PathBuf {
        self.0.join("session.json")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_until(timeout: Duration, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    condition()
}

#[test]
fn authenticated_round_trip_and_remote_command_error() {
    let dir = TestTempDir::new("round-trip");
    let session_path = dir.session_file();
    let config = ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(3));

    let server = must_ok(start_server_with_config(config, |request| {
        if request.cmd == "fail.args" {
            return Err(CommandError::InvalidArgs("参数校验未通过".to_owned()));
        }
        Ok(CommandResponse::ok(
            json!({ "echo_cmd": request.cmd, "args": request.args }),
            7,
            request.dry_run,
        ))
    }));

    assert!(session_path.exists());
    let mut client = must_ok(IpcClient::connect_file(&session_path));
    assert_eq!(client.port(), server.port());
    assert_eq!(client.session_file(), Some(session_path.as_path()));

    let first = must_ok(client.execute(&CommandRequest::new(
        "project.summary",
        json!({ "detail": "brief" }),
    )));
    assert!(first.ok);
    assert_eq!(first.revision, 7);
    assert_eq!(first.data["echo_cmd"], "project.summary");
    assert_eq!(first.data["args"]["detail"], "brief");

    let remote_err = must_err(client.execute(&CommandRequest::empty("fail.args")));
    match remote_err {
        IpcError::RemoteCommand(body) => {
            assert_eq!(body.code, "invalid_args");
            assert!(body.message.contains("参数校验未通过"));
        },
        other => panic!("预期 RemoteCommand 错误，实际为：{other:?}"),
    }

    // 业务错误后长连接保持可用，可继续执行后续命令。
    let dry_req = CommandRequest::empty("system.describe").with_dry_run(true);
    let second = must_ok(client.execute(&dry_req));
    assert!(second.dry_run);
    assert_eq!(second.data["echo_cmd"], "system.describe");

    drop(client);
    drop(server);
    assert!(!session_path.exists());
}

#[test]
fn wrong_token_and_missing_token_are_rejected_as_unauthorized() {
    let dir = TestTempDir::new("unauthorized");
    let session_path = dir.session_file();
    let handler_calls = Arc::new(AtomicUsize::new(0));
    let calls_in_handler = Arc::clone(&handler_calls);

    let server = must_ok(start_server_with_config(
        ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(3)),
        move |request| {
            calls_in_handler.fetch_add(1, Ordering::AcqRel);
            Ok(CommandResponse::ok(json!({ "cmd": request.cmd }), 1, false))
        },
    ));

    // 1. 携带错误 Bearer 令牌必须返回明确 Unauthorized。
    let mut bad_client = must_ok(IpcClient::connect_addr(
        server.port(),
        "0000000000000000000000000000000000000000000000000000000000000000",
    ));
    let auth_err = must_err(bad_client.execute(&CommandRequest::empty("project.summary")));
    assert!(matches!(auth_err, IpcError::Unauthorized(_)));
    assert_eq!(auth_err.code(), CODE_UNAUTHORIZED);

    // 2. 缺失令牌的裸 JSON 请求同样必须在调用 handler 前被拒绝为 unauthorized。
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, server.port()));
    let mut raw = must_ok(TcpStream::connect_timeout(&addr, Duration::from_secs(2)));
    must_ok(raw.set_read_timeout(Some(Duration::from_secs(2))));
    must_ok(raw.set_write_timeout(Some(Duration::from_secs(2))));
    must_ok(raw.write_all(b"{\"cmd\":\"project.summary\",\"args\":{}}\n"));
    must_ok(raw.flush());

    let mut reader = BufReader::new(raw);
    let line = must_ok(read_bounded_line(&mut reader, 4096));
    let Some(line_text) = line else {
        panic!("预期收到 unauthorized 错误报文，实际连接提前关闭");
    };
    let parsed = must_ok(WireResponse::from_json_str(&line_text));
    match parsed {
        WireResponse::Err(err_resp) => {
            assert!(!err_resp.ok);
            assert_eq!(err_resp.error.code, CODE_UNAUTHORIZED);
        },
        other => panic!("未认证请求不应返回成功响应：{other:?}"),
    }

    assert_eq!(handler_calls.load(Ordering::Acquire), 0);
    assert_eq!(server.auth_failure_count(), 2);
}

#[test]
fn oversized_unterminated_frame_is_rejected_without_oom_or_blocking() {
    let dir = TestTempDir::new("oversized");
    let session_path = dir.session_file();
    let config = ServerConfig::new(&session_path)
        .with_io_timeout(Duration::from_secs(3))
        .with_max_frame_bytes(1024);

    let server = must_ok(start_server_with_config(config, |request| {
        Ok(CommandResponse::ok(json!({ "cmd": request.cmd }), 1, false))
    }));

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, server.port()));
    let mut raw = must_ok(TcpStream::connect_timeout(&addr, Duration::from_secs(2)));
    must_ok(raw.set_read_timeout(Some(Duration::from_secs(2))));
    must_ok(raw.set_write_timeout(Some(Duration::from_secs(2))));

    let started = Instant::now();
    let malicious = vec![b'a'; 4096];
    must_ok(raw.write_all(&malicious));
    must_ok(raw.flush());

    let mut reader = BufReader::new(raw);
    let reply_line = must_ok(read_bounded_line(&mut reader, 4096));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "超长无换行报文应立即被拒，不应阻塞至 IO 超时"
    );
    let Some(line_text) = reply_line else {
        panic!("预期服务端返回 frame_too_large 错误响应");
    };
    let parsed = must_ok(WireResponse::from_json_str(&line_text));
    match parsed {
        WireResponse::Err(err_resp) => {
            assert_eq!(err_resp.error.code, "frame_too_large");
        },
        other => panic!("超长恶意报文不应返回成功响应：{other:?}"),
    }

    // 攻击连接被拒绝后，正常认证客户端依然能立即访问服务端。
    let mut healthy = must_ok(IpcClient::connect_file(&session_path));
    let response = must_ok(healthy.execute(&CommandRequest::empty("system.describe")));
    assert_eq!(response.data["cmd"], "system.describe");
    drop(healthy);
    drop(server);
}

#[test]
fn server_handle_drop_stops_gracefully_and_preserves_newer_session_file() {
    let dir = TestTempDir::new("graceful-drop");
    let session_path = dir.session_file();

    let server_a = must_ok(start_server_with_config(
        ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(2)),
        |_| Ok(CommandResponse::ok(json!({ "server": "A" }), 1, false)),
    ));
    let port_a = server_a.port();
    assert_eq!(
        must_ok(read_session_file(&session_path)),
        *server_a.descriptor()
    );

    // 启动新实例覆盖同一会话文件。
    let server_b = must_ok(start_server_with_config(
        ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(2)),
        |_| Ok(CommandResponse::ok(json!({ "server": "B" }), 2, false)),
    ));
    let desc_b = server_b.descriptor().clone();
    assert_ne!(port_a, server_b.port());
    assert_ne!(server_a.token(), server_b.token());

    // 释放旧实例：应优雅关闭旧监听端口，且绝不能误删新实例的 session.json。
    drop(server_a);
    let old_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port_a));
    assert!(
        TcpStream::connect_timeout(&old_addr, Duration::from_millis(200)).is_err(),
        "旧实例 drop 后应立即停止监听原端口"
    );
    assert!(session_path.exists(), "旧实例 drop 不得误删新实例会话文件");
    assert_eq!(must_ok(read_session_file(&session_path)), desc_b);

    let mut client = must_ok(IpcClient::connect_file(&session_path));
    let resp = must_ok(client.execute(&CommandRequest::empty("ping")));
    assert_eq!(resp.data["server"], "B");
    drop(client);

    // 释放新实例后，匹配的会话文件应被自动清理。
    drop(server_b);
    assert!(
        !session_path.exists(),
        "匹配的新实例 drop 后应自动删除会话文件"
    );
    assert!(dir.path().exists());
}

#[test]
fn client_auto_reconnects_once_after_server_restart() {
    let dir = TestTempDir::new("auto-reconnect");
    let session_path = dir.session_file();

    let server1 = must_ok(start_server_with_config(
        ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(3)),
        |_| Ok(CommandResponse::ok(json!({ "generation": 1 }), 1, false)),
    ));
    let mut client = must_ok(IpcClient::connect_file(&session_path));
    let first = must_ok(client.execute(&CommandRequest::empty("status")));
    assert_eq!(first.data["generation"], 1);

    // 模拟桌面端重启：旧服务端退出并关闭活跃连接，新服务端以新端口与新令牌接管同一会话文件。
    drop(server1);
    let server2 = must_ok(start_server_with_config(
        ServerConfig::new(&session_path).with_io_timeout(Duration::from_secs(3)),
        |_| Ok(CommandResponse::ok(json!({ "generation": 2 }), 2, false)),
    ));

    let second = must_ok(client.execute(&CommandRequest::empty("status")));
    assert_eq!(second.data["generation"], 2);
    assert_eq!(client.port(), server2.port());
}

#[test]
fn connection_limit_rejects_excess_and_recovers_after_disconnect() {
    let dir = TestTempDir::new("conn-limit");
    let session_path = dir.session_file();
    let excess_called = Arc::new(AtomicUsize::new(0));
    let excess_counter = Arc::clone(&excess_called);

    let server = must_ok(start_server_with_config(
        ServerConfig::new(&session_path)
            .with_io_timeout(Duration::from_secs(3))
            .with_max_connections(2),
        move |request| {
            if request.cmd == "excess.only" {
                excess_counter.fetch_add(1, Ordering::AcqRel);
            }
            Ok(CommandResponse::ok(
                json!({ "ok_cmd": request.cmd }),
                1,
                false,
            ))
        },
    ));

    let mut c1 = must_ok(IpcClient::connect_file(&session_path));
    let mut c2 = must_ok(IpcClient::connect_file(&session_path));
    let _ = must_ok(c1.execute(&CommandRequest::empty("keepalive.1")));
    let _ = must_ok(c2.execute(&CommandRequest::empty("keepalive.2")));
    assert_eq!(server.active_connections(), 2);

    let mut c3 = must_ok(IpcClient::connect_addr_with_timeout(
        server.port(),
        server.token(),
        Duration::from_secs(1),
    ));
    let err = must_err(c3.execute(&CommandRequest::empty("excess.only")));
    assert!(
        err.code() == "connection_limit_reached"
            || matches!(err, IpcError::ConnectionClosed(_) | IpcError::Io(_)),
        "超出并发上限的连接应被拒绝，实际错误：{err:?}"
    );
    assert_eq!(excess_called.load(Ordering::Acquire), 0);

    drop(c3);
    drop(c1);
    drop(c2);
    assert!(
        wait_until(Duration::from_secs(1), || server.active_connections() == 0),
        "关闭客户端后服务端连接槽位应及时归零"
    );

    let mut c4 = must_ok(IpcClient::connect_file(&session_path));
    let resp = must_ok(c4.execute(&CommandRequest::empty("recovered")));
    assert_eq!(resp.data["ok_cmd"], "recovered");
}

#[test]
fn server_io_timeout_reclaims_stalled_slowloris_connection() {
    let dir = TestTempDir::new("slowloris-timeout");
    let session_path = dir.session_file();

    let server = must_ok(start_server_with_config(
        ServerConfig::new(&session_path)
            .with_io_timeout(Duration::from_millis(250))
            .with_max_connections(1),
        |request| Ok(CommandResponse::ok(json!({ "cmd": request.cmd }), 1, false)),
    ));

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, server.port()));
    let mut stalled = must_ok(TcpStream::connect_timeout(&addr, Duration::from_secs(1)));
    must_ok(stalled.write_all(b"{\"token\":\"incomplete"));
    must_ok(stalled.flush());

    assert!(
        wait_until(Duration::from_secs(1), || server.active_connections() == 1),
        "预期慢速连接已占用唯一槽位"
    );
    assert!(
        wait_until(Duration::from_secs(2), || server.active_connections() == 0),
        "服务端读超时应回收卡死连接槽位"
    );
    drop(stalled);

    let mut client = must_ok(IpcClient::connect_file(&session_path));
    let resp = must_ok(client.execute(&CommandRequest::empty("after.timeout")));
    assert_eq!(resp.data["cmd"], "after.timeout");
}
