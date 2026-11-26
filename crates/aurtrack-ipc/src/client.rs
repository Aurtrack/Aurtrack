use std::fmt;
use std::io::{self, BufReader, BufWriter};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use aurtrack_command::{CommandRequest, CommandResponse};

use crate::error::IpcError;
use crate::session_file::{default_session_file, read_session_file};
use crate::wire::{
    MAX_FRAME_BYTES, WireRequest, WireResponse, read_bounded_line, write_bounded_line,
};

/// 客户端建立 TCP 连接的默认超时时间。
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// 客户端单次请求发送与响应接收的默认超时时间。
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(15);

/// 本地会话 IPC 阻塞客户端，负责 Bearer 令牌封装、有界帧读写、超时控制与断线单次自动重连。
pub struct IpcClient {
    session_file: Option<PathBuf>,
    port: u16,
    token: String,
    connect_timeout: Duration,
    io_timeout: Duration,
    max_frame_bytes: usize,
    reader: BufReader<TcpStream>,
    writer: BufWriter<TcpStream>,
}

impl IpcClient {
    /// 读取默认会话文件（`AURTRACK_SESSION_FILE` 或缓存目录）并建立认证连接。
    pub fn connect_default() -> Result<Self, IpcError> {
        Self::connect_file(default_session_file())
    }

    /// 读取指定会话文件并建立连接（支持链路断开后自动读取会话文件重连一次）。
    pub fn connect_file(path: impl AsRef<Path>) -> Result<Self, IpcError> {
        Self::connect_file_with_timeout(path, DEFAULT_IO_TIMEOUT)
    }

    /// 读取指定会话文件并以自定义 IO 超时建立连接。
    pub fn connect_file_with_timeout(
        path: impl AsRef<Path>,
        io_timeout: Duration,
    ) -> Result<Self, IpcError> {
        validate_timeout(io_timeout)?;
        let path_buf = path.as_ref().to_path_buf();
        let descriptor = read_session_file(&path_buf)?;
        let connect_timeout = io_timeout.min(DEFAULT_CONNECT_TIMEOUT);
        let (reader, writer) = open_connection(
            descriptor.port,
            connect_timeout,
            io_timeout,
            Some(&path_buf),
        )?;

        Ok(Self {
            session_file: Some(path_buf),
            port: descriptor.port,
            token: descriptor.token,
            connect_timeout,
            io_timeout,
            max_frame_bytes: MAX_FRAME_BYTES,
            reader,
            writer,
        })
    }

    /// 直接连接指定本机回环端口并使用给定 Bearer 令牌（不绑定会话文件，不自动重连）。
    pub fn connect_addr(port: u16, token: impl Into<String>) -> Result<Self, IpcError> {
        Self::connect_addr_with_timeout(port, token, DEFAULT_IO_TIMEOUT)
    }

    /// 直接连接指定本机回环端口并配置自定义 IO 超时。
    pub fn connect_addr_with_timeout(
        port: u16,
        token: impl Into<String>,
        io_timeout: Duration,
    ) -> Result<Self, IpcError> {
        if port == 0 {
            return Err(IpcError::InvalidSession("连接端口不能为 0".to_owned()));
        }
        validate_timeout(io_timeout)?;
        let connect_timeout = io_timeout.min(DEFAULT_CONNECT_TIMEOUT);
        let (reader, writer) = open_connection(port, connect_timeout, io_timeout, None)?;

        Ok(Self {
            session_file: None,
            port,
            token: token.into(),
            connect_timeout,
            io_timeout,
            max_frame_bytes: MAX_FRAME_BYTES,
            reader,
            writer,
        })
    }

    /// 动态调整当前连接的读写超时，并在后续自动重连时沿用该配置。
    pub fn set_io_timeout(&mut self, timeout: Duration) -> Result<(), IpcError> {
        validate_timeout(timeout)?;
        self.reader.get_ref().set_read_timeout(Some(timeout))?;
        self.writer.get_ref().set_write_timeout(Some(timeout))?;
        self.io_timeout = timeout;
        self.connect_timeout = timeout.min(DEFAULT_CONNECT_TIMEOUT);
        Ok(())
    }

    /// 调整客户端允许发送和接收的单行报文上限。
    pub fn set_max_frame_bytes(&mut self, max_frame_bytes: usize) -> Result<(), IpcError> {
        if max_frame_bytes == 0 {
            return Err(IpcError::Protocol(
                "客户端最大报文长度必须大于 0".to_owned(),
            ));
        }
        self.max_frame_bytes = max_frame_bytes;
        Ok(())
    }

    /// 返回当前生效的 IO 超时时间。
    pub const fn io_timeout(&self) -> Duration {
        self.io_timeout
    }

    /// 返回当前连接的服务端回环端口。
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// 若客户端通过会话文件建立连接，则返回对应会话文件路径。
    pub fn session_file(&self) -> Option<&Path> {
        self.session_file.as_deref()
    }

    /// 向服务端发送一条命令并等待响应；若连接断开且关联会话文件仍有效，则自动重连并重试一次。
    pub fn execute(&mut self, request: &CommandRequest) -> Result<CommandResponse, IpcError> {
        match self.execute_once(request) {
            Ok(response) => Ok(response),
            Err(err) if err.is_retryable_disconnect() && self.session_file.is_some() => {
                self.reconnect_from_session_file()?;
                self.execute_once(request)
            },
            Err(err) => Err(err),
        }
    }

    fn execute_once(&mut self, request: &CommandRequest) -> Result<CommandResponse, IpcError> {
        let wire_request = WireRequest::new(self.token.clone(), request.clone());
        let payload = serde_json::to_vec(&wire_request)?;
        write_bounded_line(&mut self.writer, &payload, self.max_frame_bytes)?;

        let Some(line) = read_bounded_line(&mut self.reader, self.max_frame_bytes)? else {
            return Err(IpcError::ConnectionClosed("服务端关闭了连接".to_owned()));
        };
        WireResponse::from_json_str(&line)?.into_result()
    }

    fn reconnect_from_session_file(&mut self) -> Result<(), IpcError> {
        let Some(path) = self.session_file.as_deref() else {
            return Err(IpcError::ConnectionClosed(
                "直接端口连接未绑定会话文件，无法自动重连".to_owned(),
            ));
        };

        let descriptor = read_session_file(path)?;
        let (reader, writer) = open_connection(
            descriptor.port,
            self.connect_timeout,
            self.io_timeout,
            Some(path),
        )?;
        self.port = descriptor.port;
        self.token = descriptor.token;
        self.reader = reader;
        self.writer = writer;
        Ok(())
    }
}

impl fmt::Debug for IpcClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IpcClient")
            .field("port", &self.port)
            .field("session_file", &self.session_file)
            .field("io_timeout", &self.io_timeout)
            .field("token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

fn validate_timeout(timeout: Duration) -> Result<(), IpcError> {
    if timeout.is_zero() {
        return Err(IpcError::Protocol(
            "客户端 IO 超时时间必须大于 0".to_owned(),
        ));
    }
    Ok(())
}

fn open_connection(
    port: u16,
    connect_timeout: Duration,
    io_timeout: Duration,
    session_file: Option<&Path>,
) -> Result<(BufReader<TcpStream>, BufWriter<TcpStream>), IpcError> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let stream = match TcpStream::connect_timeout(&addr, connect_timeout) {
        Ok(stream) => stream,
        Err(err) if err.kind() == io::ErrorKind::ConnectionRefused => {
            if let Some(path) = session_file {
                return Err(IpcError::SessionNotRunning {
                    path: path.to_path_buf(),
                });
            }
            return Err(IpcError::from_io(err));
        },
        Err(err) => return Err(IpcError::from_io(err)),
    };

    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(io_timeout))?;
    stream.set_write_timeout(Some(io_timeout))?;

    let reader = BufReader::new(stream.try_clone()?);
    let writer = BufWriter::new(stream);
    Ok((reader, writer))
}
