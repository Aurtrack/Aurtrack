use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::CoreError;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
static FALLBACK_COUNTER: AtomicU64 = AtomicU64::new(1);

/// 生成标准 26 位 Crockford Base32 ULID（48 位毫秒时间戳 + 80 位熵），零额外重依赖。
fn next_ulid_string() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64);
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let count = FALLBACK_COUNTER.fetch_add(1, Ordering::Relaxed);
        bytes[..8].copy_from_slice(&count.to_le_bytes());
    }
    let random = u128::from_le_bytes(bytes) & ((1_u128 << 80) - 1);
    let value = ((u128::from(millis) & ((1_u128 << 48) - 1)) << 80) | random;
    let mut out = [0_u8; 26];
    let mut remaining = value;
    for slot in out.iter_mut().rev() {
        *slot = CROCKFORD[(remaining & 0x1F) as usize];
        remaining >>= 5;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn validate_id(value: &str) -> Result<(), CoreError> {
    let valid = !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    if !valid {
        return Err(CoreError::InvalidId(value.to_string()));
    }
    Ok(())
}

macro_rules! define_id {
    ($name:ident, $doc:expr, $prefix:expr) => {
        #[doc = $doc]
        #[derive(
            Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// 使用显式可读 ID 构造，并校验字符集与长度。
            pub fn new(value: impl Into<String>) -> Result<Self, CoreError> {
                let value = value.into();
                validate_id(&value)?;
                Ok(Self(value))
            }

            /// 生成全局唯一的 ULID 风格实体标识，避免撤销后计数器回卷冲突。
            pub fn generate() -> Self {
                Self(format!("{}-{}", $prefix, next_ulid_string()))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

define_id!(TrackId, "轨道稳定标识。", "trk");
define_id!(ClipId, "片段稳定标识。", "clp");
define_id!(NoteId, "音符稳定标识。", "nte");
define_id!(NodeId, "图节点稳定标识。", "nde");
define_id!(GroupId, "节点组稳定标识。", "grp");
define_id!(AssetId, "媒体素材稳定标识。", "ast");
define_id!(BusId, "混音总线稳定标识。", "bus");
define_id!(ParamId, "参数稳定标识。", "prm");
define_id!(AutomationLaneId, "自动化通道稳定标识。", "aml");
define_id!(AutomationPointId, "自动化控制点稳定标识。", "amp");
define_id!(MarkerId, "工程段落标记稳定标识。", "mrk");
define_id!(TempoEventId, "速度事件稳定标识。", "tmp");
define_id!(TimeSigEventId, "拍号事件稳定标识。", "tsg");
define_id!(MidiExpressionId, "MIDI 表情事件稳定标识。", "mex");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_are_valid_and_unique() {
        let a = TrackId::generate();
        let b = TrackId::generate();
        assert_ne!(a, b);
        assert_eq!(a.as_str().len(), 4 + 26);
        assert!(TrackId::new(a.as_str()).is_ok());

        let lane = AutomationLaneId::generate();
        let point = AutomationPointId::generate();
        let marker = MarkerId::generate();
        let tempo = TempoEventId::generate();
        let time_sig = TimeSigEventId::generate();
        let midi_expr = MidiExpressionId::generate();
        assert!(lane.as_str().starts_with("aml-"));
        assert!(point.as_str().starts_with("amp-"));
        assert!(marker.as_str().starts_with("mrk-"));
        assert!(tempo.as_str().starts_with("tmp-"));
        assert!(time_sig.as_str().starts_with("tsg-"));
        assert!(midi_expr.as_str().starts_with("mex-"));
        assert_eq!(lane.as_str().len(), 4 + 26);
        assert_eq!(point.as_str().len(), 4 + 26);
        assert_eq!(marker.as_str().len(), 4 + 26);
        assert_eq!(tempo.as_str().len(), 4 + 26);
        assert_eq!(time_sig.as_str().len(), 4 + 26);
        assert_eq!(midi_expr.as_str().len(), 4 + 26);
        assert!(MidiExpressionId::new(midi_expr.as_str()).is_ok());
    }

    #[test]
    fn invalid_ids_are_rejected() {
        assert!(NodeId::new("").is_err());
        assert!(NodeId::new("bad/path").is_err());
        assert!(NodeId::new("bad space").is_err());
        assert!(NodeId::new("a".repeat(65)).is_err());
        assert!(NodeId::new("piano.partial_1-a").is_ok());
    }
}
