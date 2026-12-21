use aurtrack_core::Latency;

use super::dag::TapKey;
use super::{BusTarget, CompiledBus, CompiledDevice, CompiledSend, CompiledTrack, ExecStep};
use crate::pdc::PdcDelayLine;

/// 未装配延迟线的轨道或总线发送编译中间态。
pub(super) struct RawSend {
    pub(super) target: BusTarget,
    pub(super) gain: f32,
    pub(super) pre_fader: bool,
}

/// 未装配延迟线的轨道编译中间态（保持 `project.tracks` 顺序）。
pub(super) struct RawTrack {
    pub(super) track: CompiledTrack,
    pub(super) raw_sends: Vec<RawSend>,
    pub(super) chain_latency: u32,
}

/// 未装配延迟线的自定义总线编译中间态（保持 `project.buses` 顺序）。
pub(super) struct RawBus {
    pub(super) bus: CompiledBus,
    pub(super) raw_sends: Vec<RawSend>,
    pub(super) chain_latency: u32,
}

/// 计算统一轨道/总线/侧链 DAG 与主总线设备链的全图 PDC 延迟补偿计划，并在控制线程预分配延迟线。
///
/// 数学不变量：设全局主总线前最大路径延迟为 `M`，则对任意总线 `i` 其目标入点时刻为
/// `T_in(i) = M - bus_total_path[i]`，出点时刻为 `T_out(i) = M - downstream_to_master[i]`；
/// 所有进入总线 `i` 或主总线的并行输出/发送路径均在同一时刻严格同相汇聚，最终总延迟为
/// `M + master_chain_latency`。
/// 当侧链源抽头时刻早于消费设备的信号抵达时刻时，为该设备装配 `sidechain_pdc` 延迟对齐。
pub(super) fn resolve_global_pdc(
    raw_tracks: Vec<RawTrack>,
    raw_buses: Vec<RawBus>,
    master_devices: &mut [CompiledDevice],
    exec_order: &[ExecStep],
    tap_keys: &[TapKey],
) -> (Vec<CompiledTrack>, Vec<CompiledBus>, Latency) {
    let bus_count = raw_buses.len();
    let mut downstream_to_master = vec![0_u32; bus_count];
    let mut bus_total_path = vec![0_u32; bus_count];

    // 按统一 DAG 逆拓扑序遍历总线：下游目标总线总延迟先就绪，上游总线直接取所有出边下游最大延迟。
    for &step in exec_order.iter().rev() {
        let ExecStep::Bus(idx) = step else {
            continue;
        };
        let mut downstream = target_total_path(raw_buses[idx].bus.output_bus, &bus_total_path);
        for send in &raw_buses[idx].raw_sends {
            downstream = downstream.max(target_total_path(send.target, &bus_total_path));
        }
        downstream_to_master[idx] = downstream;
        bus_total_path[idx] = raw_buses[idx].chain_latency.saturating_add(downstream);
    }

    let mut max_pre_master = 0_u32;
    for &total in &bus_total_path {
        max_pre_master = max_pre_master.max(total);
    }
    for raw in &raw_tracks {
        let out_total = raw
            .chain_latency
            .saturating_add(target_total_path(raw.track.output_bus, &bus_total_path));
        max_pre_master = max_pre_master.max(out_total);
        for send in &raw.raw_sends {
            let send_total = raw
                .chain_latency
                .saturating_add(target_total_path(send.target, &bus_total_path));
            max_pre_master = max_pre_master.max(send_total);
        }
    }

    let tap_times: Vec<u32> = tap_keys
        .iter()
        .map(|&key| match key {
            TapKey::TrackPre(t) | TapKey::TrackPost(t) => {
                raw_tracks.get(t).map_or(0, |raw| raw.chain_latency)
            },
            TapKey::BusPost(b) => {
                max_pre_master.saturating_sub(downstream_to_master.get(b).copied().unwrap_or(0))
            },
        })
        .collect();

    let mut buses: Vec<CompiledBus> = raw_buses
        .into_iter()
        .enumerate()
        .map(|(idx, mut raw_bus)| {
            let out_target = target_total_path(raw_bus.bus.output_bus, &bus_total_path);
            let out_comp = downstream_to_master[idx].saturating_sub(out_target) as usize;
            raw_bus.bus.output_pdc = PdcDelayLine::new(out_comp);

            for send in raw_bus.raw_sends {
                let send_target = target_total_path(send.target, &bus_total_path);
                let send_comp = downstream_to_master[idx].saturating_sub(send_target) as usize;
                raw_bus.bus.sends.push(CompiledSend {
                    target: send.target,
                    gain: send.gain,
                    pre_fader: send.pre_fader,
                    pdc: PdcDelayLine::new(send_comp),
                });
            }
            let bus_in_time = max_pre_master.saturating_sub(bus_total_path[idx]);
            assign_sidechain_pdc(&mut raw_bus.bus.devices, bus_in_time, &tap_times);
            raw_bus.bus
        })
        .collect();

    let tracks: Vec<CompiledTrack> = raw_tracks
        .into_iter()
        .map(|mut raw| {
            let out_path = raw
                .chain_latency
                .saturating_add(target_total_path(raw.track.output_bus, &bus_total_path));
            let out_comp = max_pre_master.saturating_sub(out_path) as usize;
            raw.track.output_pdc = PdcDelayLine::new(out_comp);

            for send in raw.raw_sends {
                let send_path = raw
                    .chain_latency
                    .saturating_add(target_total_path(send.target, &bus_total_path));
                let send_comp = max_pre_master.saturating_sub(send_path) as usize;
                raw.track.sends.push(CompiledSend {
                    target: send.target,
                    gain: send.gain,
                    pre_fader: send.pre_fader,
                    pdc: PdcDelayLine::new(send_comp),
                });
            }
            assign_sidechain_pdc(&mut raw.track.devices, 0, &tap_times);
            raw.track
        })
        .collect();

    assign_sidechain_pdc(master_devices, max_pre_master, &tap_times);
    let master_chain_latency = master_devices.iter().fold(0_u32, |acc, dev| {
        if dev.bypassed {
            acc
        } else {
            acc.saturating_add(dev.latency.frames())
        }
    });

    // 确保所有总线维持 `project_index` 与其下标对齐。
    for (idx, bus) in buses.iter_mut().enumerate() {
        bus.project_index = idx;
    }

    let total_latency = max_pre_master.saturating_add(master_chain_latency);
    (tracks, buses, Latency(total_latency))
}

fn assign_sidechain_pdc(devices: &mut [CompiledDevice], chain_entry_time: u32, tap_times: &[u32]) {
    let mut arrival = chain_entry_time;
    for dev in devices {
        if let Some(tap_idx) = dev.sidechain_tap_idx {
            let src_time = tap_times.get(tap_idx).copied().unwrap_or(0);
            let comp = arrival.saturating_sub(src_time) as usize;
            dev.sidechain_pdc = PdcDelayLine::new(comp);
        }
        if !dev.bypassed {
            arrival = arrival.saturating_add(dev.latency.frames());
        }
    }
}

fn target_total_path(target: BusTarget, bus_total_path: &[u32]) -> u32 {
    match target {
        BusTarget::Master => 0,
        BusTarget::Bus(idx) => bus_total_path.get(idx).copied().unwrap_or(0),
    }
}
