use std::fmt;
use std::hint::black_box;
use std::io::{self, BufRead, Write};

use aurtrack_command::{CommandRequest, CommandResponse, ErrorResponse};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::IpcError;

/// 单条 IPC 换行分隔 JSON 报文的最大字节上限（4 MiB），防止无换行恶意流导致 OOM。
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// 服务端与客户端共享的认证错误码常量。
pub const CODE_UNAUTHORIZED: &str = "unauthorized";

/// 带 Bearer 令牌的请求线协议信封。
#[non_exhaustive]
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireRequest {
    pub token: String,
    pub request: CommandRequest,
}

impl WireRequest {
    /// 构造携带会话令牌的请求信封。
    pub fn new(token: impl Into<String>, request: CommandRequest) -> Self {
        Self {
            token: token.into(),
            request,
        }
    }
}

impl fmt::Debug for WireRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WireRequest")
            .field("token", &"<redacted>")
            .field("request", &self.request)
            .finish()
    }
}

/// 线协议响应信封：兼容直接序列化为 `CommandResponse` 或 `ErrorResponse`。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WireResponse {
    Ok(CommandResponse),
    Err(ErrorResponse),
}

impl WireResponse {
    /// 按显式 `ok` 字段严格解析响应 JSON，避免误把 `ok=false` 报文归类为成功响应。
    pub fn from_json_str(line: &str) -> Result<Self, IpcError> {
        let value: Value = serde_json::from_str(line)?;
        match value.get("ok").and_then(Value::as_bool) {
            Some(true) => serde_json::from_value(value)
                .map(Self::Ok)
                .map_err(IpcError::from),
            Some(false) => serde_json::from_value(value)
                .map(Self::Err)
                .map_err(IpcError::from),
            None => Err(IpcError::Protocol("响应信封缺少布尔字段 `ok`".to_owned())),
        }
    }

    /// 将线协议响应转换为客户端返回值，识别认证失败并保留业务错误体。
    pub fn into_result(self) -> Result<CommandResponse, IpcError> {
        match self {
            Self::Ok(response) => {
                if response.ok {
                    Ok(response)
                } else {
                    Err(IpcError::Protocol(
                        "收到 `ok=false` 的异常成功响应信封".to_owned(),
                    ))
                }
            },
            Self::Err(err_resp) => {
                if err_resp.error.code == CODE_UNAUTHORIZED {
                    Err(IpcError::Unauthorized(err_resp.error.message))
                } else {
                    Err(IpcError::RemoteCommand(err_resp.error))
                }
            },
        }
    }
}

/// 常量时间字节序列比较：遍历完整切片并以异或累计差异，降低令牌比对的时序侧信道风险。
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (&lhs, &rhs) in a.iter().zip(b.iter()) {
        diff |= lhs ^ rhs;
    }
    black_box(diff) == 0
}

/// 有界读取单行 UTF-8 报文（返回 `Ok(None)` 表示对端正常到达 EOF）。
/// 当累计字节数（含换行符）超过 `max_bytes` 时立即拒绝，不再继续分配或消费后续数据。
pub fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, IpcError> {
    let mut buf = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(slice) => slice,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(IpcError::from_io(err)),
        };

        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }

        if let Some(newline_pos) = available.iter().position(|&byte| byte == b'\n') {
            let take_len = newline_pos + 1;
            if buf.len().saturating_add(take_len) > max_bytes {
                return Err(IpcError::FrameTooLarge { max_bytes });
            }
            buf.extend_from_slice(&available[..take_len]);
            reader.consume(take_len);
            break;
        }

        let chunk_len = available.len();
        if buf.len().saturating_add(chunk_len) > max_bytes {
            return Err(IpcError::FrameTooLarge { max_bytes });
        }
        buf.extend_from_slice(available);
        reader.consume(chunk_len);
    }

    if buf.last() == Some(&b'\n') {
        buf.pop();
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }

    String::from_utf8(buf)
        .map(Some)
        .map_err(|err| IpcError::Protocol(format!("报文不是合法的 UTF-8 文本：{err}")))
}

/// 将单行 JSON 负载按长度上限写入流并立即刷新。
pub(crate) fn write_bounded_line<W: Write>(
    writer: &mut W,
    payload: &[u8],
    max_bytes: usize,
) -> Result<(), IpcError> {
    if payload.len().saturating_add(1) > max_bytes {
        return Err(IpcError::FrameTooLarge { max_bytes });
    }
    if payload.iter().any(|&byte| matches!(byte, b'\n' | b'\r')) {
        return Err(IpcError::Protocol(
            "单行协议负载禁止包含未转义换行符".to_owned(),
        ));
    }
    writer.write_all(payload)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use aurtrack_command::{CommandRequest, CommandResponse, ErrorBody, ErrorResponse};
    use serde_json::json;

    use super::{
        CODE_UNAUTHORIZED, WireRequest, WireResponse, constant_time_eq, read_bounded_line,
    };
    use crate::error::IpcError;

    fn must_ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(err) => panic!("预期成功，实际失败：{err:?}"),
        }
    }

    fn must_err<T: std::fmt::Debug, E>(result: Result<T, E>) -> E {
        match result {
            Ok(value) => panic!("预期失败，实际成功：{value:?}"),
            Err(err) => err,
        }
    }

    #[test]
    fn constant_time_eq_handles_equal_diff_and_lengths() {
        assert!(constant_time_eq(b"", b""));
        assert!(constant_time_eq(b"abcdef0123456789", b"abcdef0123456789"));
        assert!(!constant_time_eq(b"abcdef0123456789", b"bbcdef0123456789"));
        assert!(!constant_time_eq(b"abcdef0123456789", b"abcdef0123456780"));
        assert!(!constant_time_eq(b"short", b"shorter"));
    }

    #[test]
    fn read_bounded_line_reads_multiple_lines_and_eof() {
        let mut cursor = Cursor::new(b"first\nsecond\r\n".as_slice());
        assert_eq!(
            must_ok(read_bounded_line(&mut cursor, 32)).as_deref(),
            Some("first")
        );
        assert_eq!(
            must_ok(read_bounded_line(&mut cursor, 32)).as_deref(),
            Some("second")
        );
        assert_eq!(must_ok(read_bounded_line(&mut cursor, 32)), None);
    }

    #[test]
    fn read_bounded_line_rejects_oversized_unterminated_input() {
        let payload = vec![b'x'; 256];
        let mut cursor = Cursor::new(payload.as_slice());
        let err = must_err(read_bounded_line(&mut cursor, 64));
        assert!(matches!(err, IpcError::FrameTooLarge { max_bytes: 64 }));
    }

    #[test]
    fn wire_request_redacts_token_in_debug() {
        let secret = "super-secret-bearer-token-value";
        let req = WireRequest::new(secret, CommandRequest::empty("system.describe"));
        let debug_text = format!("{req:?}");
        assert!(!debug_text.contains(secret));
        assert!(debug_text.contains("<redacted>"));
    }

    #[test]
    fn wire_response_round_trip_and_unauthorized_mapping() {
        let ok_resp = WireResponse::Ok(CommandResponse::ok(json!({ "ready": true }), 3, false));
        let encoded_ok = must_ok(serde_json::to_string(&ok_resp));
        let decoded_ok = must_ok(WireResponse::from_json_str(&encoded_ok));
        assert_eq!(decoded_ok, ok_resp);

        let err_resp = WireResponse::Err(ErrorResponse::new(ErrorBody::new(
            CODE_UNAUTHORIZED,
            "令牌无效",
        )));
        let encoded_err = must_ok(serde_json::to_string(&err_resp));
        let decoded_err = must_ok(WireResponse::from_json_str(&encoded_err));
        let mapped = must_err(decoded_err.into_result());
        assert!(matches!(mapped, IpcError::Unauthorized(_)));
    }
}
