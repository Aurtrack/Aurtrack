use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use aurtrack_command::{CommandError, CommandRequest, CommandResponse};

use crate::error::IpcError;
use crate::server_conn::{ServerState, accept_connection, drain_active_streams};
use crate::session_file::{
    SessionDescriptor, default_session_file, remove_session_file_if_matches, write_session_file,
};
use crate::wire::MAX_FRAME_BYTES;

/// 服务端单条连接读写默认超时，避免慢速或僵尸客户端长期占用线程。
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(15);

/// 服务端默认最大并发连接数上限，防止无界派生线程引发资源耗尽 DoS。
pub const DEFAULT_MAX_CONNECTIONS: usize = 16;

const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(15);

/// 本地会话 IPC 服务端启动配置。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub session_file: PathBuf,
    pub io_timeout: Duration,
    pub max_connections: usize,
    pub max_frame_bytes: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self::new(default_session_file())
    }
}

impl ServerConfig {
    /// 基于显式会话文件路径构造默认超时与并发上限的服务配置。
    pub fn new(session_file: impl Into<PathBuf>) -> Self {
        Self {
            session_file: session_file.into(),
            io_timeout: DEFAULT_IO_TIMEOUT,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_frame_bytes: MAX_FRAME_BYTES,
        }
    }

    /// 配置单条连接的读写超时时间。
    #[must_use]
    pub const fn with_io_timeout(mut self, io_timeout: Duration) -> Self {
        self.io_timeout = io_timeout;
        self
    }

    /// 配置允许同时活跃的最大连接数。
    #[must_use]
    pub const fn with_max_connections(mut self, max_connections: usize) -> Self {
        self.max_connections = max_connections;
        self
    }

    /// 配置单行报文允许的最大字节数。
    #[must_use]
    pub const fn with_max_frame_bytes(mut self, max_frame_bytes: usize) -> Self {
        self.max_frame_bytes = max_frame_bytes;
        self
    }

    fn validate(&self) -> Result<(), IpcError> {
        if self.io_timeout.is_zero() {
            return Err(IpcError::Protocol(
                "服务端 IO 超时时间必须大于 0".to_owned(),
            ));
        }
        if self.max_connections == 0 {
            return Err(IpcError::Protocol(
                "服务端最大并发连接数必须大于 0".to_owned(),
            ));
        }
        if self.max_frame_bytes == 0 {
            return Err(IpcError::Protocol(
                "服务端最大报文长度必须大于 0".to_owned(),
            ));
        }
        Ok(())
    }
}

/// 服务端运行句柄；释放（`Drop`）时优雅停止监听线程、关闭活跃套接字并按 `(port, token)` 条件清理会话文件。
pub struct ServerHandle {
    descriptor: SessionDescriptor,
    session_file: PathBuf,
    shutdown: Arc<AtomicBool>,
    active_connections: Arc<AtomicUsize>,
    active_streams: Arc<Mutex<BTreeMap<u64, TcpStream>>>,
    auth_failures: Arc<AtomicU64>,
    accept_thread: Option<JoinHandle<()>>,
}

impl ServerHandle {
    /// 返回绑定的回环监听端口。
    pub const fn port(&self) -> u16 {
        self.descriptor.port
    }

    /// 返回当前会话实例的随机 Bearer 令牌。
    pub fn token(&self) -> &str {
        &self.descriptor.token
    }

    /// 返回完整会话描述符的只读引用。
    pub const fn descriptor(&self) -> &SessionDescriptor {
        &self.descriptor
    }

    /// 返回本实例写入的会话文件路径。
    pub fn session_file(&self) -> &Path {
        &self.session_file
    }

    /// 返回当前活跃的客户端连接数。
    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::Acquire)
    }

    /// 返回累计拒绝的认证失败请求数（便于审计与测试断言）。
    pub fn auth_failure_count(&self) -> u64 {
        self.auth_failures.load(Ordering::Acquire)
    }

    /// 显式执行幂等优雅停机：通知退出、等待监听线程结束、关闭活跃连接并按匹配条件清理会话文件。
    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        // 在 accept 线程完全退出后再摘除并关闭活跃套接字，避免与新连接登记竞态。
        let streams = drain_active_streams(&self.active_streams);
        for stream in streams {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let _ = remove_session_file_if_matches(
            &self.session_file,
            self.descriptor.port,
            &self.descriptor.token,
        );
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl fmt::Debug for ServerHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ServerHandle")
            .field("descriptor", &self.descriptor)
            .field("session_file", &self.session_file)
            .field("active_connections", &self.active_connections())
            .field("auth_failures", &self.auth_failure_count())
            .finish_non_exhaustive()
    }
}

/// 使用默认配置（`default_session_file()`、15 秒超时、最大 16 并发连接）在 `127.0.0.1:0` 启动本地会话服务。
pub fn start_server<F>(handler: F) -> Result<ServerHandle, IpcError>
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    start_server_with_config(ServerConfig::default(), handler)
}

/// 使用显式配置在 `127.0.0.1:0` 启动本地会话服务，便于桌面宿主与隔离集成测试注入自定义路径及限流参数。
pub fn start_server_with_config<F>(
    config: ServerConfig,
    handler: F,
) -> Result<ServerHandle, IpcError>
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    config.validate()?;

    // 严禁监听非回环地址，确保服务仅对本机可见。
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let descriptor = SessionDescriptor::generate(port)?;
    write_session_file(&config.session_file, &descriptor)?;

    let shutdown = Arc::new(AtomicBool::new(false));
    let active_connections = Arc::new(AtomicUsize::new(0));
    let active_streams = Arc::new(Mutex::new(BTreeMap::new()));
    let auth_failures = Arc::new(AtomicU64::new(0));

    let shared = Arc::new(ServerState {
        token: descriptor.token.clone(),
        io_timeout: config.io_timeout,
        max_connections: config.max_connections,
        max_frame_bytes: config.max_frame_bytes,
        shutdown: Arc::clone(&shutdown),
        active_connections: Arc::clone(&active_connections),
        active_streams: Arc::clone(&active_streams),
        auth_failures: Arc::clone(&auth_failures),
        next_conn_id: AtomicU64::new(1),
        handler,
    });

    let spawn_result = thread::Builder::new()
        .name("aurtrack-ipc-accept".to_owned())
        .spawn(move || run_accept_loop(&listener, &shared));

    let accept_thread = match spawn_result {
        Ok(handle) => handle,
        Err(err) => {
            let _ = remove_session_file_if_matches(
                &config.session_file,
                descriptor.port,
                &descriptor.token,
            );
            return Err(IpcError::from_io(err));
        },
    };

    Ok(ServerHandle {
        descriptor,
        session_file: config.session_file,
        shutdown,
        active_connections,
        active_streams,
        auth_failures,
        accept_thread: Some(accept_thread),
    })
}

fn run_accept_loop<F>(listener: &TcpListener, state: &Arc<ServerState<F>>)
where
    F: Fn(CommandRequest) -> Result<CommandResponse, CommandError> + Send + Sync + 'static,
{
    while !state.shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => accept_connection(stream, state),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(ACCEPT_POLL_INTERVAL);
            },
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {},
            Err(_) => {
                if state.shutdown.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(ACCEPT_POLL_INTERVAL);
            },
        }
    }
}
