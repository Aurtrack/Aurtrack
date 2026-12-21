use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use aurtrack_core::{BusId, NodeId, TrackId};
use aurtrack_doc::{DeviceSlot, MASTER_BUS_ID, Project, SidechainSource};

use super::ExecStep;
use crate::EngineError;

/// 侧链抽头信号来源标识（用于统一去重分配与 PDC 对齐计算）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TapKey {
    TrackPre(usize),
    TrackPost(usize),
    BusPost(usize),
}

/// 统一轨道、总线与侧链依赖的编译期路由与抽头规划结果。
pub(super) struct RoutingDagPlan {
    pub(super) exec_order: Vec<ExecStep>,
    pub(super) bus_index_map: BTreeMap<BusId, usize>,
    pub(super) track_pre_taps: Vec<Option<usize>>,
    pub(super) track_post_taps: Vec<Option<usize>>,
    pub(super) bus_post_taps: Vec<Option<usize>>,
    pub(super) tap_keys: Vec<TapKey>,
    pub(super) device_taps: BTreeMap<NodeId, usize>,
}

struct TapRegistry {
    key_to_idx: BTreeMap<TapKey, usize>,
    tap_keys: Vec<TapKey>,
    track_pre_taps: Vec<Option<usize>>,
    track_post_taps: Vec<Option<usize>>,
    bus_post_taps: Vec<Option<usize>>,
    device_taps: BTreeMap<NodeId, usize>,
}

impl TapRegistry {
    fn new(track_count: usize, bus_count: usize) -> Self {
        Self {
            key_to_idx: BTreeMap::new(),
            tap_keys: Vec::new(),
            track_pre_taps: vec![None; track_count],
            track_post_taps: vec![None; track_count],
            bus_post_taps: vec![None; bus_count],
            device_taps: BTreeMap::new(),
        }
    }

    fn register_device_tap(&mut self, device_id: &NodeId, key: TapKey) {
        let tap_idx = if let Some(&existing) = self.key_to_idx.get(&key) {
            existing
        } else {
            let idx = self.tap_keys.len();
            self.key_to_idx.insert(key, idx);
            self.tap_keys.push(key);
            match key {
                TapKey::TrackPre(t) => self.track_pre_taps[t] = Some(idx),
                TapKey::TrackPost(t) => self.track_post_taps[t] = Some(idx),
                TapKey::BusPost(b) => self.bus_post_taps[b] = Some(idx),
            }
            idx
        };
        self.device_taps.insert(device_id.clone(), tap_idx);
    }
}

/// 对全工程轨道、自定义总线与侧链依赖构建确定性 Kahn 拓扑执行序，并分配去重侧链抽头。
///
/// 节点编号：`0..track_count` 表示轨道，`track_count..total` 表示自定义总线；
/// `session.tracks` 与 `session.buses` 均保持原文档顺序，仅通过 `exec_order` 驱动执行序。
pub(super) fn plan_routing_dag(project: &Project) -> Result<RoutingDagPlan, EngineError> {
    let track_count = project.tracks.len();
    let bus_count = project.buses.len();
    let total = track_count + bus_count;

    let mut track_index_map: BTreeMap<TrackId, usize> = BTreeMap::new();
    for (idx, track) in project.tracks.iter().enumerate() {
        track_index_map.insert(track.id.clone(), idx);
    }
    let mut bus_index_map: BTreeMap<BusId, usize> = BTreeMap::new();
    for (idx, bus) in project.buses.iter().enumerate() {
        bus_index_map.insert(bus.id.clone(), idx);
    }

    let mut adj = vec![Vec::<usize>::new(); total];
    let mut in_degree = vec![0_usize; total];
    let mut taps = TapRegistry::new(track_count, bus_count);

    for (track_idx, track) in project.tracks.iter().enumerate() {
        let targets =
            std::iter::once(&track.output_bus).chain(track.sends.iter().map(|send| &send.target));
        for target in targets {
            if target.as_str() == MASTER_BUS_ID {
                continue;
            }
            if let Some(&dst_bus) = bus_index_map.get(target) {
                let dst_node = track_count + dst_bus;
                adj[track_idx].push(dst_node);
                in_degree[dst_node] += 1;
            }
        }
        for device in &track.devices {
            if let Some((src_node, key)) =
                resolve_sidechain_edge(device, track_count, &track_index_map, &bus_index_map)?
            {
                adj[src_node].push(track_idx);
                in_degree[track_idx] += 1;
                if !track.is_frozen() {
                    taps.register_device_tap(device.id(), key);
                }
            }
        }
    }

    for (bus_idx, bus) in project.buses.iter().enumerate() {
        let bus_node = track_count + bus_idx;
        let targets =
            std::iter::once(&bus.output_bus).chain(bus.sends.iter().map(|send| &send.target));
        for target in targets {
            if target.as_str() == MASTER_BUS_ID {
                continue;
            }
            if let Some(&dst_bus) = bus_index_map.get(target) {
                let dst_node = track_count + dst_bus;
                adj[bus_node].push(dst_node);
                in_degree[dst_node] += 1;
            }
        }
        for device in &bus.devices {
            if let Some((src_node, key)) =
                resolve_sidechain_edge(device, track_count, &track_index_map, &bus_index_map)?
            {
                adj[src_node].push(bus_node);
                in_degree[bus_node] += 1;
                taps.register_device_tap(device.id(), key);
            }
        }
    }

    // 主总线位于整个拓扑末端，其设备可引用任意轨道或自定义总线作为侧链输入源。
    for device in &project.master_devices {
        if let Some((_, key)) =
            resolve_sidechain_edge(device, track_count, &track_index_map, &bus_index_map)?
        {
            taps.register_device_tap(device.id(), key);
        }
    }

    let exec_order = kahn_toposort(total, track_count, &adj, &mut in_degree)?;
    Ok(RoutingDagPlan {
        exec_order,
        bus_index_map,
        track_pre_taps: taps.track_pre_taps,
        track_post_taps: taps.track_post_taps,
        bus_post_taps: taps.bus_post_taps,
        tap_keys: taps.tap_keys,
        device_taps: taps.device_taps,
    })
}

fn resolve_sidechain_edge(
    device: &DeviceSlot,
    track_count: usize,
    track_index_map: &BTreeMap<TrackId, usize>,
    bus_index_map: &BTreeMap<BusId, usize>,
) -> Result<Option<(usize, TapKey)>, EngineError> {
    let Some(source) = device.sidechain_source() else {
        return Ok(None);
    };
    match source {
        SidechainSource::Track {
            track_id,
            pre_fader,
        } => {
            let Some(&track_idx) = track_index_map.get(track_id) else {
                return Err(EngineError::InvalidConfig(format!(
                    "设备 `{}` 的侧链源引用了未定义的轨道：{track_id}",
                    device.id()
                )));
            };
            let key = if *pre_fader {
                TapKey::TrackPre(track_idx)
            } else {
                TapKey::TrackPost(track_idx)
            };
            Ok(Some((track_idx, key)))
        },
        SidechainSource::Bus { bus_id } => {
            let Some(&bus_idx) = bus_index_map.get(bus_id) else {
                return Err(EngineError::InvalidConfig(format!(
                    "设备 `{}` 的侧链源引用了未定义的总线：{bus_id}",
                    device.id()
                )));
            };
            Ok(Some((track_count + bus_idx, TapKey::BusPost(bus_idx))))
        },
        _ => Err(EngineError::InvalidConfig(format!(
            "设备 `{}` 包含尚未支持的侧链源变体",
            device.id()
        ))),
    }
}

fn kahn_toposort(
    total: usize,
    track_count: usize,
    adj: &[Vec<usize>],
    in_degree: &mut [usize],
) -> Result<Vec<ExecStep>, EngineError> {
    if total == 0 {
        return Ok(Vec::new());
    }
    let mut ready = BinaryHeap::new();
    for (node, &deg) in in_degree.iter().enumerate() {
        if deg == 0 {
            ready.push(Reverse(node));
        }
    }

    let mut order = Vec::with_capacity(total);
    while let Some(Reverse(node)) = ready.pop() {
        let step = if node < track_count {
            ExecStep::Track(node)
        } else {
            ExecStep::Bus(node - track_count)
        };
        order.push(step);
        for &next in &adj[node] {
            in_degree[next] -= 1;
            if in_degree[next] == 0 {
                ready.push(Reverse(next));
            }
        }
    }

    if order.len() != total {
        return Err(EngineError::InvalidConfig(
            "检测到混音路由或侧链环路：无法构建无环执行序".to_owned(),
        ));
    }
    Ok(order)
}
