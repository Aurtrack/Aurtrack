use aurtrack_core::Latency;

use super::{BusTarget, CompiledBus, CompiledSend, CompiledTrack};
use crate::pdc::PdcDelayLine;

/// 未装配延迟线的轨道发送编译中间态。
pub(super) struct RawSend {
    pub(super) target: BusTarget,
    pub(super) gain: f32,
    pub(super) pre_fader: bool,
}

/// 未装配延迟线的轨道编译中间态。
pub(super) struct RawTrack {
    pub(super) track: CompiledTrack,
    pub(super) raw_sends: Vec<RawSend>,
    pub(super) chain_latency: u32,
}

/// 未装配延迟线的自定义总线编译中间态。
pub(super) struct RawBus {
    pub(super) bus: CompiledBus,
    pub(super) chain_latency: u32,
}

/// 计算全图 PDC 延迟补偿计划并在控制线程一次性预分配全部延迟线。
///
/// 保证在每个自定义总线输入汇聚点及主总线输入汇聚点，全部并行路径严格同相到达。
pub(super) fn resolve_global_pdc(
    raw_tracks: Vec<RawTrack>,
    raw_buses: Vec<RawBus>,
) -> (Vec<CompiledTrack>, Vec<CompiledBus>, Latency) {
    let mut bus_in_latency = vec![0_u32; raw_buses.len()];
    let mut master_direct_max = 0_u32;

    for raw in &raw_tracks {
        record_target_latency(
            raw.track.output_bus,
            raw.chain_latency,
            &mut bus_in_latency,
            &mut master_direct_max,
        );
        for send in &raw.raw_sends {
            record_target_latency(
                send.target,
                raw.chain_latency,
                &mut bus_in_latency,
                &mut master_direct_max,
            );
        }
    }

    let mut total_pdc = master_direct_max;
    let mut bus_out_latency = vec![0_u32; raw_buses.len()];
    for (idx, raw_bus) in raw_buses.iter().enumerate() {
        let out_lat = bus_in_latency[idx].saturating_add(raw_bus.chain_latency);
        bus_out_latency[idx] = out_lat;
        total_pdc = total_pdc.max(out_lat);
    }

    let buses = raw_buses
        .into_iter()
        .enumerate()
        .map(|(idx, mut raw_bus)| {
            let comp = total_pdc.saturating_sub(bus_out_latency[idx]) as usize;
            raw_bus.bus.output_pdc = PdcDelayLine::new(comp);
            raw_bus.bus
        })
        .collect();

    let tracks = raw_tracks
        .into_iter()
        .map(|mut raw| {
            let out_target_lat =
                target_in_latency(raw.track.output_bus, &bus_in_latency, total_pdc);
            let out_comp = out_target_lat.saturating_sub(raw.chain_latency) as usize;
            raw.track.output_pdc = PdcDelayLine::new(out_comp);

            for send in raw.raw_sends {
                let send_target_lat = target_in_latency(send.target, &bus_in_latency, total_pdc);
                let send_comp = send_target_lat.saturating_sub(raw.chain_latency) as usize;
                raw.track.sends.push(CompiledSend {
                    target: send.target,
                    gain: send.gain,
                    pre_fader: send.pre_fader,
                    pdc: PdcDelayLine::new(send_comp),
                });
            }
            raw.track
        })
        .collect();

    (tracks, buses, Latency(total_pdc))
}

fn record_target_latency(
    target: BusTarget,
    latency: u32,
    bus_in_latency: &mut [u32],
    master_direct_max: &mut u32,
) {
    match target {
        BusTarget::Master => {
            *master_direct_max = (*master_direct_max).max(latency);
        },
        BusTarget::Bus(idx) => {
            if let Some(slot) = bus_in_latency.get_mut(idx) {
                *slot = (*slot).max(latency);
            }
        },
    }
}

fn target_in_latency(target: BusTarget, bus_in_latency: &[u32], total_pdc: u32) -> u32 {
    match target {
        BusTarget::Master => total_pdc,
        BusTarget::Bus(idx) => bus_in_latency.get(idx).copied().unwrap_or(0),
    }
}
