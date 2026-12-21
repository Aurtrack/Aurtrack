use aurtrack_core::NodeId;
use aurtrack_doc::{AutomationTarget, DeviceSlot, Project, Track};

use super::{CompiledDevice, CompiledTrack, PreparedSession};
use crate::automation::CompiledAutomationLane;

/// 将工程中所有已启用且非空的自动化通道编译并挂载到 `PreparedSession` 的对应目标。
///
/// 自动化通道刻意不参与 `DeviceSignature` 指纹计算，因此播放期间编辑自动化并触发
/// `SwapSession` 时，可无缝保留并迁移活跃 DSP 处理器实例。
pub(super) fn attach_project_automation(project: &Project, session: &mut PreparedSession) {
    if project.automation.is_empty() {
        return;
    }
    let tempo = project.tempo;
    let sample_rate = project.sample_rate;

    for lane in &project.automation {
        let Some(compiled) = CompiledAutomationLane::compile(lane, tempo, sample_rate) else {
            continue;
        };
        bind_compiled_lane(project, session, &lane.target, compiled);
    }

    // 统一按 `param_id` 升序排列设备自动化列表，确保每块事件推送顺序完全确定。
    for track in &mut session.tracks {
        for device in &mut track.devices {
            device
                .param_automation
                .sort_by_key(|(param_id, _)| *param_id);
        }
    }
    for bus in &mut session.buses {
        for device in &mut bus.devices {
            device
                .param_automation
                .sort_by_key(|(param_id, _)| *param_id);
        }
    }
    for device in &mut session.master_devices {
        device
            .param_automation
            .sort_by_key(|(param_id, _)| *param_id);
    }
}

/// 仅编译并挂载作用于单条轨道设备链的 `DeviceParam` 自动化通道（忽略混音台、总线与其他轨道）。
pub(super) fn attach_track_device_automation(
    project: &Project,
    doc_track: &Track,
    compiled_track: &mut CompiledTrack,
) {
    if project.automation.is_empty() || compiled_track.devices.is_empty() {
        return;
    }
    let tempo = project.tempo;
    let sample_rate = project.sample_rate;

    for lane in &project.automation {
        let AutomationTarget::DeviceParam {
            device_id,
            param_key,
        } = &lane.target
        else {
            continue;
        };
        let Some(slot) = doc_track.devices.iter().find(|s| s.id() == device_id) else {
            continue;
        };
        let Some(device) = compiled_track
            .devices
            .iter_mut()
            .find(|dev| dev.id == *device_id)
        else {
            continue;
        };
        let Some(compiled) = CompiledAutomationLane::compile(lane, tempo, sample_rate) else {
            continue;
        };
        insert_device_param_lane(slot, device, param_key, compiled);
    }

    for device in &mut compiled_track.devices {
        device
            .param_automation
            .sort_by_key(|(param_id, _)| *param_id);
    }
}

fn bind_compiled_lane(
    project: &Project,
    session: &mut PreparedSession,
    target: &AutomationTarget,
    compiled: CompiledAutomationLane,
) {
    match target {
        AutomationTarget::TrackGain { track_id } => {
            if let Some(track) = session.tracks.iter_mut().find(|t| t.id == *track_id) {
                track.gain_auto = Some(compiled);
            }
        },
        AutomationTarget::TrackPan { track_id } => {
            if let Some(track) = session.tracks.iter_mut().find(|t| t.id == *track_id) {
                track.pan_auto = Some(compiled);
            }
        },
        AutomationTarget::TrackMute { track_id } => {
            if let Some(track) = session.tracks.iter_mut().find(|t| t.id == *track_id) {
                track.mute_auto = Some(compiled);
            }
        },
        AutomationTarget::TrackSendGain {
            track_id,
            target_bus_id,
        } => bind_track_send_gain(project, session, track_id, target_bus_id, &compiled),
        AutomationTarget::BusGain { bus_id } => {
            if let Some(bus) = session.buses.iter_mut().find(|b| b.id == *bus_id) {
                bus.gain_auto = Some(compiled);
            }
        },
        AutomationTarget::BusPan { bus_id } => {
            if let Some(bus) = session.buses.iter_mut().find(|b| b.id == *bus_id) {
                bus.pan_auto = Some(compiled);
            }
        },
        AutomationTarget::BusMute { bus_id } => {
            if let Some(bus) = session.buses.iter_mut().find(|b| b.id == *bus_id) {
                bus.mute_auto = Some(compiled);
            }
        },
        AutomationTarget::BusSendGain {
            bus_id,
            target_bus_id,
        } => bind_bus_send_gain(project, session, bus_id, target_bus_id, &compiled),
        AutomationTarget::MasterGain => {
            session.master_gain_auto = Some(compiled);
        },
        AutomationTarget::MasterPan => {
            session.master_pan_auto = Some(compiled);
        },
        AutomationTarget::DeviceParam {
            device_id,
            param_key,
        } => bind_device_param(project, session, device_id, param_key, compiled),
        // 未来若扩展自动化目标变体，静默忽略未知目标以保持前向兼容。
        _ => {},
    }
}

fn bind_track_send_gain(
    project: &Project,
    session: &mut PreparedSession,
    track_id: &aurtrack_core::TrackId,
    target_bus_id: &aurtrack_core::BusId,
    compiled: &CompiledAutomationLane,
) {
    let Some(doc_track) = project.tracks.iter().find(|t| t.id == *track_id) else {
        return;
    };
    let Some(compiled_track) = session.tracks.iter_mut().find(|t| t.id == *track_id) else {
        return;
    };
    for (send_idx, send) in doc_track.sends.iter().enumerate() {
        if send.target == *target_bus_id
            && let Some(slot) = compiled_track.send_gain_auto.get_mut(send_idx)
        {
            *slot = Some(compiled.clone());
        }
    }
}

fn bind_bus_send_gain(
    project: &Project,
    session: &mut PreparedSession,
    bus_id: &aurtrack_core::BusId,
    target_bus_id: &aurtrack_core::BusId,
    compiled: &CompiledAutomationLane,
) {
    let Some(doc_bus) = project.buses.iter().find(|b| b.id == *bus_id) else {
        return;
    };
    let Some(compiled_bus) = session.buses.iter_mut().find(|b| b.id == *bus_id) else {
        return;
    };
    for (send_idx, send) in doc_bus.sends.iter().enumerate() {
        if send.target == *target_bus_id
            && let Some(slot) = compiled_bus.send_gain_auto.get_mut(send_idx)
        {
            *slot = Some(compiled.clone());
        }
    }
}

fn bind_device_param(
    project: &Project,
    session: &mut PreparedSession,
    device_id: &NodeId,
    param_key: &str,
    compiled: CompiledAutomationLane,
) {
    let Some(slot) = find_device_slot(project, device_id) else {
        return;
    };
    let Some(device) = find_compiled_device_mut(session, device_id) else {
        return;
    };
    insert_device_param_lane(slot, device, param_key, compiled);
}

fn insert_device_param_lane(
    slot: &DeviceSlot,
    device: &mut CompiledDevice,
    param_key: &str,
    compiled: CompiledAutomationLane,
) {
    let param_id = match slot {
        DeviceSlot::NodeGroup { .. } => device
            .processor
            .parameters()
            .iter()
            .find(|desc| desc.key == param_key)
            .map(|desc| desc.id),
        DeviceSlot::ClapPlugin { .. } => param_key.parse::<u32>().ok(),
        _ => None,
    };
    let Some(param_id) = param_id else {
        return;
    };
    if let Some((_, existing)) = device
        .param_automation
        .iter_mut()
        .find(|(id, _)| *id == param_id)
    {
        *existing = compiled;
    } else {
        device.param_automation.push((param_id, compiled));
    }
}

fn find_device_slot<'a>(project: &'a Project, device_id: &NodeId) -> Option<&'a DeviceSlot> {
    project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .find(|slot| slot.id() == device_id)
}

fn find_compiled_device_mut<'a>(
    session: &'a mut PreparedSession,
    device_id: &NodeId,
) -> Option<&'a mut CompiledDevice> {
    for track in &mut session.tracks {
        if let Some(device) = track.devices.iter_mut().find(|dev| dev.id == *device_id) {
            return Some(device);
        }
    }
    for bus in &mut session.buses {
        if let Some(device) = bus.devices.iter_mut().find(|dev| dev.id == *device_id) {
            return Some(device);
        }
    }
    session
        .master_devices
        .iter_mut()
        .find(|dev| dev.id == *device_id)
}
