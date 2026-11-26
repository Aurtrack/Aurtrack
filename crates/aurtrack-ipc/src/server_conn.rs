use std::collections::BTreeMap;
use std::io::{BufReader, BufWriter, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use aurtrack_command::{CommandError, CommandRequest, CommandResponse, ErrorBody, ErrorResponse};
use serde_json::Value;

use crate::error::IpcError;
use crate::wire::{
    CODE_UNAUTHORIZED, WireRequest, WireResponse, constant_time_eq, read_bounded_line,
    write_bounded_line,
};

pub(crate) struct ServerState<F> {
    pub(crate) token: String,
    pub(crate) io_timeout: Duration,
    pub(crate) max_connections: usize,
    pub(crate) max_frame_bytes: usize,
    pub(crate) shutdown: Arc<AtomicBool>,
    pub(crate) active_connections: Arc<AtomicUsize>,
    pub(crate) active_streams: Arc<Mutex<BTreeMap<u64, TcpStream>>>,
    pub(crate) auth_failures: Arc<AtomicU64>,
    pub(crate) next_conn_id: AtomicU64,
    pub(crate) handler: F,
}

struct ConnectionGuard {
    conn_id: u64,
    active_connections: Arc<AtomicUsize>,
    active_streams: Arc<Mutex<BTreeMap<u64, TcpStream>>>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        let mut streams = lock_streams(&self.active_streams);
        streams.remove(&self.conn_id);
        drop(streams);
        self.active_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectionAction {
    Continue,
    Close,
}

pub(crate) fn accept_connection<F>(stream: TcpStream, state: &Arc<ServerState<F>>)
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    if state.shutdown.load(Ordering::Acquire) {
        return;
    }
    if !try_acquire_slot(&state.active_connections, state.max_connections) {
        reject_over_limit(stream, state.max_connections);
        return;
    }

    let conn_id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    let Ok(tracked_clone) = stream.try_clone() else {
        state.active_connections.fetch_sub(1, Ordering::AcqRel);
        return;
    };
    {
        let mut streams = lock_streams(&state.active_streams);
        streams.insert(conn_id, tracked_clone);
    }

    let guard = ConnectionGuard {
        conn_id,
        active_connections: Arc::clone(&state.active_connections),
        active_streams: Arc::clone(&state.active_streams),
    };
    let worker_state = Arc::clone(state);

    // 若工作线程派生失败，guard 会在本作用域立即析构并归还连接槽位。
    let _ = thread::Builder::new()
        .name(format!("aurtrack-ipc-conn-{conn_id}"))
        .spawn(move || handle_connection(stream, &worker_state, guard));
}

pub(crate) fn drain_active_streams(streams: &Mutex<BTreeMap<u64, TcpStream>>) -> Vec<TcpStream> {
    let mut guard = lock_streams(streams);
    let drained = std::mem::take(&mut *guard);
    drained.into_values().collect()
}

fn handle_connection<F>(stream: TcpStream, state: &ServerState<F>, _guard: ConnectionGuard)
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    // 部分平台从 nonblocking 监听器 accept 得到的连接会继承非阻塞标记，必须显式还原。
    if stream.set_nonblocking(false).is_err()
        || stream.set_nodelay(true).is_err()
        || stream.set_read_timeout(Some(state.io_timeout)).is_err()
        || stream.set_write_timeout(Some(state.io_timeout)).is_err()
    {
        return;
    }

    let peer_label = stream
        .peer_addr()
        .map_or_else(|_| "unknown".to_owned(), |addr| addr.to_string());
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut writer = BufWriter::new(writer_stream);

    while !state.shutdown.load(Ordering::Acquire) {
        match read_bounded_line(&mut reader, state.max_frame_bytes) {
            Ok(Some(line)) => {
                if line.trim().is_empty() {
                    continue;
                }
                let (response, action) = dispatch_line(&line, state, &peer_label);
                if send_wire_response(&mut writer, &response, state.max_frame_bytes).is_err() {
                    break;
                }
                if action == ConnectionAction::Close {
                    let _ = writer.get_ref().shutdown(Shutdown::Write);
                    break;
                }
            },
            Err(err @ (IpcError::FrameTooLarge { .. } | IpcError::Protocol(_))) => {
                let response = WireResponse::Err(ErrorResponse::new(err.to_error_body()));
                let _ = send_wire_response(&mut writer, &response, state.max_frame_bytes);
                let _ = writer.get_ref().shutdown(Shutdown::Write);
                break;
            },
            Ok(None) | Err(_) => break,
        }
    }
}

fn dispatch_line<F>(
    line: &str,
    state: &ServerState<F>,
    peer_label: &str,
) -> (WireResponse, ConnectionAction)
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    let raw_value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => {
            let body = ErrorBody::new("invalid_args", format!("请求 JSON 格式错误：{err}"));
            return (
                WireResponse::Err(ErrorResponse::new(body)),
                ConnectionAction::Close,
            );
        },
    };

    // 必须先以常量时间核验 Bearer 令牌，认证通过前绝不解析或执行命令体。
    let provided_token = raw_value.get("token").and_then(Value::as_str);
    let is_authorized = provided_token
        .is_some_and(|token| constant_time_eq(token.as_bytes(), state.token.as_bytes()));
    if !is_authorized {
        let count = state.auth_failures.fetch_add(1, Ordering::Relaxed) + 1;
        eprintln!("[aurtrack-ipc] 拒绝未认证请求（来源：{peer_label}，累计失败：{count}）");
        let body = ErrorBody::new(CODE_UNAUTHORIZED, "认证失败：会话令牌缺失或无效");
        return (
            WireResponse::Err(ErrorResponse::new(body)),
            ConnectionAction::Close,
        );
    }

    let wire_request: WireRequest = match serde_json::from_value(raw_value) {
        Ok(request) => request,
        Err(err) => {
            let body = ErrorBody::new("invalid_args", format!("请求信封格式错误：{err}"));
            return (
                WireResponse::Err(ErrorResponse::new(body)),
                ConnectionAction::Continue,
            );
        },
    };

    let response = match (state.handler)(wire_request.request) {
        Ok(resp) => WireResponse::Ok(resp),
        Err(err) => WireResponse::Err(ErrorResponse::from_error(&err)),
    };
    (response, ConnectionAction::Continue)
}

fn send_wire_response<W: Write>(
    writer: &mut W,
    response: &WireResponse,
    max_frame_bytes: usize,
) -> Result<(), IpcError> {
    let encoded = serde_json::to_vec(response)?;
    write_bounded_line(writer, &encoded, max_frame_bytes)
}

fn try_acquire_slot(counter: &AtomicUsize, limit: usize) -> bool {
    let mut current = counter.load(Ordering::Acquire);
    while current < limit {
        match counter.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
    false
}

fn reject_over_limit(mut stream: TcpStream, max_connections: usize) {
    let _ = stream.set_nonblocking(true);
    let body = IpcError::ConnectionLimitReached { max_connections }.to_error_body();
    let response = WireResponse::Err(ErrorResponse::new(body));
    if let Ok(mut encoded) = serde_json::to_vec(&response) {
        encoded.push(b'\n');
        let _ = stream.write_all(&encoded);
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn lock_streams(
    streams: &Mutex<BTreeMap<u64, TcpStream>>,
) -> MutexGuard<'_, BTreeMap<u64, TcpStream>> {
    match streams.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
