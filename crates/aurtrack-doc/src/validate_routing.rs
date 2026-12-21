use std::collections::{BTreeMap, BTreeSet, VecDeque};

use aurtrack_core::{BusId, TrackId};

use crate::error::DocError;
use crate::mixer::{MASTER_BUS_ID, master_bus_id};
use crate::model::Project;
use crate::track::{DeviceSlot, SidechainSource};

#[derive(Clone, Copy)]
enum SidechainOwner<'a> {
    Track(&'a TrackId),
    Bus(&'a BusId),
    Master,
}

struct RoutingGraph {
    total: usize,
    adj: Vec<Vec<usize>>,
    in_degree: Vec<usize>,
    sidechain_edges: Vec<(usize, usize)>,
}

/// 校验全工程的侧链源引用合法性与轨道/总线/侧链统一路由有向无环图（DAG）。
pub(crate) fn validate_routing_and_sidechain(
    project: &Project,
    track_ids: &BTreeSet<TrackId>,
    bus_ids: &BTreeSet<BusId>,
) -> Result<(), DocError> {
    let master_id = master_bus_id();
    validate_all_sidechain_sources(project, track_ids, bus_ids, &master_id)?;
    validate_unified_routing_acyclic(project, &master_id)
}

fn validate_all_sidechain_sources(
    project: &Project,
    track_ids: &BTreeSet<TrackId>,
    bus_ids: &BTreeSet<BusId>,
    master_id: &BusId,
) -> Result<(), DocError> {
    for device in &project.master_devices {
        validate_device_sidechain(
            device,
            SidechainOwner::Master,
            track_ids,
            bus_ids,
            master_id,
        )?;
    }
    for bus in &project.buses {
        for device in &bus.devices {
            validate_device_sidechain(
                device,
                SidechainOwner::Bus(&bus.id),
                track_ids,
                bus_ids,
                master_id,
            )?;
        }
    }
    for track in &project.tracks {
        for device in &track.devices {
            validate_device_sidechain(
                device,
                SidechainOwner::Track(&track.id),
                track_ids,
                bus_ids,
                master_id,
            )?;
        }
    }
    Ok(())
}

fn validate_device_sidechain(
    device: &DeviceSlot,
    owner: SidechainOwner<'_>,
    track_ids: &BTreeSet<TrackId>,
    bus_ids: &BTreeSet<BusId>,
    master_id: &BusId,
) -> Result<(), DocError> {
    let Some(source) = device.sidechain_source() else {
        return Ok(());
    };
    match source {
        SidechainSource::Track { track_id, .. } => {
            if !track_ids.contains(track_id) {
                return Err(DocError::MissingReference {
                    kind: "track",
                    id: track_id.to_string(),
                });
            }
            if matches!(owner, SidechainOwner::Track(owner_id) if owner_id == track_id) {
                return Err(DocError::Validation(format!(
                    "检测到混音路由或侧链环路：轨道 `{track_id}` 上的设备 `{}` 不能将自身轨道设为侧链输入源",
                    device.id()
                )));
            }
        },
        SidechainSource::Bus { bus_id } => {
            if bus_id == master_id {
                return Err(DocError::Validation(format!(
                    "设备 `{}` 的侧链输入源不能引用主总线 `{MASTER_BUS_ID}`（主总线位于渲染拓扑末端）",
                    device.id()
                )));
            }
            if !bus_ids.contains(bus_id) {
                return Err(DocError::MissingReference {
                    kind: "bus",
                    id: bus_id.to_string(),
                });
            }
            if matches!(owner, SidechainOwner::Bus(owner_id) if owner_id == bus_id) {
                return Err(DocError::Validation(format!(
                    "检测到混音路由或侧链环路：总线 `{bus_id}` 上的设备 `{}` 不能将自身总线设为侧链输入源",
                    device.id()
                )));
            }
        },
    }
    Ok(())
}

fn build_routing_graph(project: &Project, master_id: &BusId) -> Result<RoutingGraph, DocError> {
    let track_count = project.tracks.len();
    let total = track_count + project.buses.len();
    let mut track_to_idx = BTreeMap::new();
    for (idx, track) in project.tracks.iter().enumerate() {
        track_to_idx.insert(track.id.as_str(), idx);
    }
    let mut bus_to_idx = BTreeMap::new();
    for (idx, bus) in project.buses.iter().enumerate() {
        bus_to_idx.insert(bus.id.as_str(), track_count + idx);
    }

    let mut adj = vec![Vec::<usize>::new(); total];
    let mut in_degree = vec![0_usize; total];
    let mut sidechain_edges = Vec::new();

    for (track_idx, track) in project.tracks.iter().enumerate() {
        let targets =
            std::iter::once(&track.output_bus).chain(track.sends.iter().map(|send| &send.target));
        for target in targets {
            if target != master_id
                && let Some(&dst_idx) = bus_to_idx.get(target.as_str())
            {
                adj[track_idx].push(dst_idx);
                in_degree[dst_idx] += 1;
            }
        }
        for device in &track.devices {
            if let Some(src_idx) = resolve_sidechain_idx(device, &track_to_idx, &bus_to_idx) {
                adj[src_idx].push(track_idx);
                in_degree[track_idx] += 1;
                sidechain_edges.push((src_idx, track_idx));
            }
        }
    }

    for (offset, bus) in project.buses.iter().enumerate() {
        let bus_idx = track_count + offset;
        let targets =
            std::iter::once(&bus.output_bus).chain(bus.sends.iter().map(|send| &send.target));
        for target in targets {
            if target == master_id {
                continue;
            }
            if let Some(&dst_idx) = bus_to_idx.get(target.as_str()) {
                if dst_idx == bus_idx {
                    return Err(DocError::Validation(format!(
                        "检测到总线路由环路：总线 `{}` 不能将输出或发送指向自身",
                        bus.id
                    )));
                }
                adj[bus_idx].push(dst_idx);
                in_degree[dst_idx] += 1;
            }
        }
        for device in &bus.devices {
            if let Some(src_idx) = resolve_sidechain_idx(device, &track_to_idx, &bus_to_idx) {
                adj[src_idx].push(bus_idx);
                in_degree[bus_idx] += 1;
                sidechain_edges.push((src_idx, bus_idx));
            }
        }
    }

    Ok(RoutingGraph {
        total,
        adj,
        in_degree,
        sidechain_edges,
    })
}

fn resolve_sidechain_idx(
    device: &DeviceSlot,
    track_to_idx: &BTreeMap<&str, usize>,
    bus_to_idx: &BTreeMap<&str, usize>,
) -> Option<usize> {
    match device.sidechain_source()? {
        SidechainSource::Track { track_id, .. } => track_to_idx.get(track_id.as_str()).copied(),
        SidechainSource::Bus { bus_id } => bus_to_idx.get(bus_id.as_str()).copied(),
    }
}

/// 使用 Kahn 拓扑排序统一校验轨道、自定义总线与侧链依赖是否构成有向无环图（DAG）。
fn validate_unified_routing_acyclic(project: &Project, master_id: &BusId) -> Result<(), DocError> {
    let mut graph = build_routing_graph(project, master_id)?;
    if graph.total == 0 {
        return Ok(());
    }

    let mut queue = VecDeque::new();
    for (idx, &deg) in graph.in_degree.iter().enumerate() {
        if deg == 0 {
            queue.push_back(idx);
        }
    }

    let mut visited = 0_usize;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        for &next in &graph.adj[node] {
            graph.in_degree[next] -= 1;
            if graph.in_degree[next] == 0 {
                queue.push_back(next);
            }
        }
    }

    if visited != graph.total {
        let involves_sidechain = graph
            .sidechain_edges
            .iter()
            .any(|&(src, dst)| graph.in_degree[src] > 0 && graph.in_degree[dst] > 0);
        let msg = if involves_sidechain {
            "检测到混音路由或侧链环路：轨道、自定义总线与侧链依赖必须构成有向无环图（DAG）"
        } else {
            "检测到总线路由环路：自定义总线之间的输出与发送必须构成有向无环图（DAG）"
        };
        return Err(DocError::Validation(msg.to_owned()));
    }
    Ok(())
}
