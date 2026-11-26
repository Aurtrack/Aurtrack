use std::collections::{BTreeMap, BTreeSet};

use aurtrack_core::{AssetId, GroupId, SampleRate};
use aurtrack_graph::{Connection, GroupSocket, Node, NodeGroup, RepeatZoneConfig};

use crate::LoadedMediaBank;

/// 设备槽结构指纹：仅在结构、插件身份或绑定素材发生变化时改变。
///
/// 刻意排除设备槽的实时参数覆盖值（`params`），以便 `SwapSession` 期间
/// 仅改动参数时能够无缝迁移并保活正在发声的处理器实例。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeviceSignature {
    kind: DeviceKindTag,
    hash_lo: u64,
    hash_hi: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceKindTag {
    NodeGroup,
    ClapPlugin,
}

/// 轻量双路 FNV-1a 128 位确定性哈希器，零外部依赖。
struct Hasher128 {
    lo: u64,
    hi: u64,
}

impl Hasher128 {
    const fn new() -> Self {
        Self {
            lo: 0xcbf2_9ce4_8422_2325,
            hi: 0xaf63_bd4c_8601_b7df,
        }
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.lo ^= u64::from(byte);
            self.lo = self.lo.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi ^= u64::from(byte).wrapping_add(0x9e);
            self.hi = self.hi.wrapping_mul(0x0000_0100_0000_01b3);
            self.hi = self.hi.rotate_left(7) ^ self.lo;
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_bytes(&[value]);
    }

    fn write_u16(&mut self, value: u16) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_u32(&mut self, value: u32) {
        self.write_bytes(&value.to_le_bytes());
    }

    fn write_usize(&mut self, value: usize) {
        self.write_bytes(&(value as u64).to_le_bytes());
    }

    fn write_f64(&mut self, value: f64) {
        // 统一将 -0.0 规范化为 +0.0，保证浮点语义相等时指纹一致。
        let normalized = if value == 0.0 { 0.0_f64 } else { value };
        self.write_bytes(&normalized.to_bits().to_le_bytes());
    }

    fn write_str(&mut self, text: &str) {
        self.write_usize(text.len());
        self.write_bytes(text.as_bytes());
    }

    const fn finish(self, kind: DeviceKindTag) -> DeviceSignature {
        DeviceSignature {
            kind,
            hash_lo: self.lo,
            hash_hi: self.hi,
        }
    }
}

/// 为透明节点组设备槽计算结构指纹，递归覆盖全部引用子组与素材身份。
pub(crate) fn hash_node_group_slot(
    group_id: &GroupId,
    groups: &BTreeMap<GroupId, NodeGroup>,
    asset_ref: Option<&AssetId>,
    polyphony: u16,
    sample_rate: SampleRate,
    media: &LoadedMediaBank,
) -> DeviceSignature {
    let mut hasher = Hasher128::new();
    hasher.write_str(group_id.as_str());
    hasher.write_u16(polyphony);
    hasher.write_u32(sample_rate.as_u32());
    hash_optional_asset(&mut hasher, asset_ref, media);

    let mut visited = BTreeSet::new();
    hash_group_recursive(&mut hasher, group_id, groups, media, &mut visited);
    hasher.finish(DeviceKindTag::NodeGroup)
}

/// 为第三方 CLAP 插件设备槽计算结构指纹。
pub(crate) fn hash_clap_slot(
    plugin_id: &str,
    plugin_path: &str,
    state_base64: Option<&str>,
    sample_rate: SampleRate,
) -> DeviceSignature {
    let mut hasher = Hasher128::new();
    hasher.write_str(plugin_id);
    hasher.write_str(plugin_path);
    hasher.write_u32(sample_rate.as_u32());
    match state_base64 {
        Some(state) => {
            hasher.write_u8(1);
            hasher.write_str(state);
        },
        None => hasher.write_u8(0),
    }
    hasher.finish(DeviceKindTag::ClapPlugin)
}

fn hash_optional_asset(
    hasher: &mut Hasher128,
    asset_ref: Option<&AssetId>,
    media: &LoadedMediaBank,
) {
    match asset_ref {
        Some(asset_id) => {
            hasher.write_u8(1);
            hasher.write_str(asset_id.as_str());
            if let Some(audio) = media.get(asset_id) {
                hasher.write_str(audio.hash.as_str());
                hasher.write_usize(audio.frames());
            }
        },
        None => hasher.write_u8(0),
    }
}

fn hash_group_recursive(
    hasher: &mut Hasher128,
    group_id: &GroupId,
    groups: &BTreeMap<GroupId, NodeGroup>,
    media: &LoadedMediaBank,
    visited: &mut BTreeSet<GroupId>,
) {
    hasher.write_str(group_id.as_str());
    if !visited.insert(group_id.clone()) {
        return;
    }
    let Some(group) = groups.get(group_id) else {
        hasher.write_u8(0);
        return;
    };

    hasher.write_u8(1);
    hasher.write_u8(u8::from(group.is_instrument));
    hasher.write_usize(group.interface.inputs.len());
    for socket in &group.interface.inputs {
        hash_socket(hasher, socket);
    }
    hasher.write_usize(group.interface.outputs.len());
    for socket in &group.interface.outputs {
        hash_socket(hasher, socket);
    }

    hasher.write_usize(group.graph.nodes.len());
    let mut nested_groups = Vec::new();
    for (node_id, node) in &group.graph.nodes {
        hasher.write_str(node_id.as_str());
        hash_node(hasher, node, media);
        if let Some(child_group) = &node.group_ref {
            nested_groups.push(child_group.clone());
        }
    }

    hasher.write_usize(group.graph.connections.len());
    for conn in &group.graph.connections {
        hash_connection(hasher, conn);
    }

    for child_group in nested_groups {
        hash_group_recursive(hasher, &child_group, groups, media, visited);
    }
}

fn hash_socket(hasher: &mut Hasher128, socket: &GroupSocket) {
    hasher.write_str(&socket.id);
    hasher.write_str(&format!("{:?}", socket.socket_type));
    hash_optional_f64(hasher, socket.default_value);
    hash_optional_f64(hasher, socket.min);
    hash_optional_f64(hasher, socket.max);
}

fn hash_node(hasher: &mut Hasher128, node: &Node, media: &LoadedMediaBank) {
    hasher.write_str(&node.type_id);
    hasher.write_u8(u8::from(node.bypassed));
    hasher.write_usize(node.params.len());
    for (key, &value) in &node.params {
        hasher.write_str(key);
        hasher.write_f64(value);
    }
    match &node.group_ref {
        Some(group_id) => {
            hasher.write_u8(1);
            hasher.write_str(group_id.as_str());
        },
        None => hasher.write_u8(0),
    }
    hash_optional_asset(hasher, node.asset_ref.as_ref(), media);
    match &node.repeat_zone {
        Some(zone) => {
            hasher.write_u8(1);
            hash_repeat_zone(hasher, zone);
        },
        None => hasher.write_u8(0),
    }
}

fn hash_repeat_zone(hasher: &mut Hasher128, zone: &RepeatZoneConfig) {
    hasher.write_str(&zone.zone_id);
    hasher.write_u32(zone.iterations);
    hasher.write_usize(zone.carry_slots.len());
    for slot in &zone.carry_slots {
        hasher.write_str(&slot.id);
        hasher.write_str(&format!("{:?}", slot.socket_type));
        hash_optional_f64(hasher, slot.default_value);
    }
}

fn hash_connection(hasher: &mut Hasher128, conn: &Connection) {
    hasher.write_str(conn.from.node.as_str());
    hasher.write_str(&conn.from.port);
    hasher.write_str(conn.to.node.as_str());
    hasher.write_str(&conn.to.port);
    hasher.write_u8(u8::from(conn.muted));
}

fn hash_optional_f64(hasher: &mut Hasher128, value: Option<f64>) {
    match value {
        Some(v) => {
            hasher.write_u8(1);
            hasher.write_f64(v);
        },
        None => hasher.write_u8(0),
    }
}
