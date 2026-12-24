use aurtrack_core::{BusId, Gain, Pan, TrackId};
use aurtrack_doc::{
    Bus, BusSend, DeviceSlot, MASTER_BUS_ID, MixerChannel, Project, SidechainSource, Track,
    master_bus_id,
};
use serde_json::{Value, json};

use crate::args::{
    BusCreateArgs, BusDeleteArgs, BusSendSetArgs, BusUpdateArgs, TrackCreateArgs, TrackDeleteArgs,
    TrackSendSetArgs, TrackUnfreezeArgs, TrackUpdateArgs,
};
use crate::error::CommandError;

use super::automation::{
    prune_automation_for_bus, prune_automation_for_bus_send, prune_automation_for_track,
    prune_automation_for_track_send,
};
use super::{apply_mixer_patch, ensure_non_empty_name, parse_args};

/// 处理 `track.create`：新建一条 MIDI 或音频轨道。
pub(crate) fn handle_track_create(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackCreateArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "轨道名称")?;

    let id = match args.id {
        Some(explicit) => TrackId::new(explicit.as_str())?,
        None => TrackId::generate(),
    };
    let mut track = Track::new(id.clone(), args.name, args.kind);
    if let Some(bus_id) = args.output_bus {
        track.output_bus = BusId::new(bus_id.as_str())?;
    }
    if let Some(color) = args.color {
        track.color = Some(color.trim().to_owned());
    }
    if let Some(patch) = &args.mixer {
        apply_mixer_patch(&mut track.mixer, patch);
    }

    let response = json!({
        "track_id": id,
        "name": track.name,
        "kind": track.kind,
        "color": track.color,
        "output_bus": track.output_bus,
        "mixer": track.mixer,
    });
    project.tracks.push(track);
    Ok(response)
}

/// 处理 `track.delete`：按 ID 移除指定轨道。
pub(crate) fn handle_track_delete(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackDeleteArgs = parse_args(raw)?;
    let Some(pos) = project
        .tracks
        .iter()
        .position(|track| track.id == args.track_id)
    else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    let removed = project.tracks.remove(pos);
    prune_automation_for_track(&mut project.automation, &args.track_id, &removed.devices);
    clear_sidechain_for_track(project, &args.track_id);
    Ok(json!({
        "track_id": args.track_id,
        "deleted": true,
    }))
}

/// 处理 `track.update`：更新轨道名称、语义色标签、输出总线与混音通道参数。
pub(crate) fn handle_track_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackUpdateArgs = parse_args(raw)?;
    if args.clear_color == Some(true) && args.color.is_some() {
        return Err(CommandError::InvalidArgs(
            "请勿同时传入 color 与 clear_color: true".to_owned(),
        ));
    }
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };

    if let Some(name) = args.name {
        ensure_non_empty_name(&name, "轨道名称")?;
        track.name = name;
    }
    if let Some(output_bus) = args.output_bus {
        track.output_bus = BusId::new(output_bus.as_str())?;
    }
    if let Some(gain) = args.gain {
        track.mixer.gain = gain;
    }
    if let Some(pan) = args.pan {
        track.mixer.pan = pan;
    }
    if let Some(muted) = args.muted {
        track.mixer.muted = muted;
    }
    if let Some(solo) = args.solo {
        track.mixer.solo = solo;
    }
    if args.clear_color == Some(true) {
        track.color = None;
    } else if let Some(color) = args.color {
        track.color = Some(color.trim().to_owned());
    }

    Ok(json!({
        "track_id": track.id,
        "name": track.name,
        "color": track.color,
        "output_bus": track.output_bus,
        "mixer": track.mixer,
    }))
}

/// 处理 `track.send_set`：新增、更新或移除轨道指向指定总线的发送路由。
pub(crate) fn handle_track_send_set(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackSendSetArgs = parse_args(raw)?;
    let target_bus = BusId::new(args.target_bus.as_str())?;
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };

    if args.remove {
        let Some(pos) = track
            .sends
            .iter()
            .position(|send| send.target == target_bus)
        else {
            return Err(CommandError::NotFound(format!(
                "轨道 `{}` 未配置指向总线 `{target_bus}` 的发送路由",
                args.track_id
            )));
        };
        track.sends.remove(pos);
        prune_automation_for_track_send(&mut project.automation, &args.track_id, &target_bus);
        return Ok(json!({
            "track_id": args.track_id,
            "target_bus": target_bus,
            "removed": true,
        }));
    }

    let send = if let Some(existing) = track
        .sends
        .iter_mut()
        .find(|send| send.target == target_bus)
    {
        if let Some(gain) = args.gain {
            existing.gain = gain;
        }
        if let Some(pre_fader) = args.pre_fader {
            existing.pre_fader = pre_fader;
        }
        existing.clone()
    } else {
        let created = BusSend::new(target_bus.clone(), args.gain.unwrap_or(Gain::UNITY))
            .with_pre_fader(args.pre_fader.unwrap_or(false));
        track.sends.push(created.clone());
        created
    };

    Ok(json!({
        "track_id": args.track_id,
        "target_bus": target_bus,
        "send": send,
        "removed": false,
    }))
}

/// 处理 `track.unfreeze`：清除轨道冻结状态（保留 `project.assets` 中的预渲染素材以便撤销恢复）。
pub(crate) fn handle_track_unfreeze(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: TrackUnfreezeArgs = parse_args(raw)?;
    let Some(track) = project.find_track_mut(&args.track_id) else {
        return Err(CommandError::NotFound(format!(
            "轨道 `{}` 不存在",
            args.track_id
        )));
    };
    let Some(previous) = track.freeze.take() else {
        return Err(CommandError::ValidationFailed(
            "轨道当前未处于冻结状态".to_owned(),
        ));
    };

    Ok(json!({
        "track_id": track.id,
        "unfrozen": true,
        "frozen": false,
        "retained_asset_id": previous.asset_id,
    }))
}

/// 处理 `bus.create`：新建一条自定义辅助或子混音总线。
pub(crate) fn handle_bus_create(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: BusCreateArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "总线名称")?;

    let id = match args.id {
        Some(explicit) => BusId::new(explicit.as_str())?,
        None => BusId::generate(),
    };
    if id == master_bus_id() {
        return Err(CommandError::ValidationFailed(format!(
            "总线标识 `{MASTER_BUS_ID}` 为主总线保留标识，不可重复创建"
        )));
    }

    let mut bus = Bus::new(id.clone(), args.name);
    if let Some(color) = args.color {
        bus.color = Some(color.trim().to_owned());
    }
    if let Some(patch) = &args.mixer {
        apply_mixer_patch(&mut bus.mixer, patch);
    }

    let response = json!({
        "bus_id": id,
        "name": bus.name,
        "color": bus.color,
        "output_bus": bus.output_bus,
        "mixer": bus.mixer,
    });
    project.buses.push(bus);
    Ok(response)
}

/// 处理 `bus.delete`：删除自定义混音总线，可选将引用轨道及其他引用总线重置到主总线。
pub(crate) fn handle_bus_delete(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: BusDeleteArgs = parse_args(raw)?;
    if args.bus_id == master_bus_id() {
        return Err(CommandError::ValidationFailed(format!(
            "禁止删除主总线 `{MASTER_BUS_ID}`"
        )));
    }
    let Some(pos) = project.buses.iter().position(|bus| bus.id == args.bus_id) else {
        return Err(CommandError::NotFound(format!(
            "总线 `{}` 不存在",
            args.bus_id
        )));
    };
    let removed = project.buses.remove(pos);
    prune_automation_for_bus(&mut project.automation, &args.bus_id, &removed.devices);
    clear_sidechain_for_bus(project, &args.bus_id);

    if args.reassign_to_master {
        let master = master_bus_id();
        for track in &mut project.tracks {
            if track.output_bus == args.bus_id {
                track.output_bus = master.clone();
            }
            track.sends.retain(|send| send.target != args.bus_id);
        }
        for bus in &mut project.buses {
            if bus.output_bus == args.bus_id {
                bus.output_bus = master.clone();
            }
            bus.sends.retain(|send| send.target != args.bus_id);
        }
    }

    Ok(json!({
        "bus_id": args.bus_id,
        "deleted": true,
        "reassigned_to_master": args.reassign_to_master,
    }))
}

/// 处理 `bus.update`：更新自定义总线或主总线（`"bus-master"`）参数、语义色标签及输出路由。
pub(crate) fn handle_bus_update(project: &mut Project, raw: Value) -> Result<Value, CommandError> {
    let args: BusUpdateArgs = parse_args(raw)?;
    if args.clear_color == Some(true) && args.color.is_some() {
        return Err(CommandError::InvalidArgs(
            "请勿同时传入 color 与 clear_color: true".to_owned(),
        ));
    }
    if args.bus_id == master_bus_id() {
        if args.name.is_some() {
            return Err(CommandError::ValidationFailed(format!(
                "主总线 `{MASTER_BUS_ID}` 名称固定，不可修改"
            )));
        }
        if args.output_bus.is_some() {
            return Err(CommandError::InvalidArgs(
                "主总线不能设置外部输出总线".to_owned(),
            ));
        }
        if args.color.is_some() || args.clear_color == Some(true) {
            return Err(CommandError::InvalidArgs(
                "主总线不支持设置或清除标签色".to_owned(),
            ));
        }
        apply_direct_mixer_fields(
            &mut project.master,
            args.gain,
            args.pan,
            args.muted,
            args.solo,
        );
        return Ok(json!({
            "bus_id": MASTER_BUS_ID,
            "is_master": true,
            "mixer": project.master,
        }));
    }

    let Some(bus) = project.find_bus_mut(&args.bus_id) else {
        return Err(CommandError::NotFound(format!(
            "总线 `{}` 不存在",
            args.bus_id
        )));
    };
    if let Some(name) = args.name {
        ensure_non_empty_name(&name, "总线名称")?;
        bus.name = name;
    }
    if let Some(output_bus) = args.output_bus {
        bus.output_bus = BusId::new(output_bus.as_str())?;
    }
    if args.clear_color == Some(true) {
        bus.color = None;
    } else if let Some(color) = args.color {
        bus.color = Some(color.trim().to_owned());
    }
    apply_direct_mixer_fields(&mut bus.mixer, args.gain, args.pan, args.muted, args.solo);

    Ok(json!({
        "bus_id": bus.id,
        "name": bus.name,
        "color": bus.color,
        "output_bus": bus.output_bus,
        "mixer": bus.mixer,
    }))
}

/// 处理 `bus.send_set`：新增、更新或移除自定义混音总线指向另一总线的发送路由。
pub(crate) fn handle_bus_send_set(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: BusSendSetArgs = parse_args(raw)?;
    let bus_id = BusId::new(args.bus_id.as_str())?;
    let target_bus_id = BusId::new(args.target_bus_id.as_str())?;
    if bus_id.as_str() == MASTER_BUS_ID {
        return Err(CommandError::InvalidArgs(
            "主总线不能配置对外发送路由".to_owned(),
        ));
    }
    if bus_id == target_bus_id {
        return Err(CommandError::ValidationFailed(format!(
            "总线 `{bus_id}` 不能配置指向自身的发送路由"
        )));
    }
    if project.find_bus(&bus_id).is_none() {
        return Err(CommandError::NotFound(format!("总线 `{bus_id}` 不存在")));
    }
    if target_bus_id.as_str() != MASTER_BUS_ID && project.find_bus(&target_bus_id).is_none() {
        return Err(CommandError::NotFound(format!(
            "目标总线 `{target_bus_id}` 不存在"
        )));
    }

    let Some(bus) = project.find_bus_mut(&bus_id) else {
        return Err(CommandError::NotFound(format!("总线 `{bus_id}` 不存在")));
    };

    if args.remove {
        let Some(pos) = bus
            .sends
            .iter()
            .position(|send| send.target == target_bus_id)
        else {
            return Err(CommandError::NotFound(format!(
                "总线 `{bus_id}` 未配置指向总线 `{target_bus_id}` 的发送路由"
            )));
        };
        bus.sends.remove(pos);
        prune_automation_for_bus_send(&mut project.automation, &bus_id, &target_bus_id);
        return Ok(json!({
            "bus_id": bus_id,
            "target_bus_id": target_bus_id,
            "removed": true,
        }));
    }

    let send = if let Some(existing) = bus
        .sends
        .iter_mut()
        .find(|send| send.target == target_bus_id)
    {
        if let Some(gain) = args.gain {
            existing.gain = gain;
        }
        if let Some(pre_fader) = args.pre_fader {
            existing.pre_fader = pre_fader;
        }
        existing.clone()
    } else {
        let created = BusSend::new(target_bus_id.clone(), args.gain.unwrap_or(Gain::UNITY))
            .with_pre_fader(args.pre_fader.unwrap_or(false));
        bus.sends.push(created.clone());
        created
    };

    Ok(json!({
        "bus_id": bus_id,
        "target_bus_id": target_bus_id,
        "send": send,
        "removed": false,
    }))
}

fn apply_direct_mixer_fields(
    channel: &mut MixerChannel,
    gain: Option<Gain>,
    pan: Option<Pan>,
    muted: Option<bool>,
    solo: Option<bool>,
) {
    if let Some(value) = gain {
        channel.gain = value;
    }
    if let Some(value) = pan {
        channel.pan = value;
    }
    if let Some(value) = muted {
        channel.muted = value;
    }
    if let Some(value) = solo {
        channel.solo = value;
    }
}

/// 级联清除所有剩余轨道、总线与主总线设备上指向已删除轨道的侧链引用。
fn clear_sidechain_for_track(project: &mut Project, deleted_track_id: &TrackId) {
    clear_matching_sidechains(project, |source| {
        matches!(
            source,
            SidechainSource::Track { track_id, .. } if track_id == deleted_track_id
        )
    });
}

/// 级联清除所有轨道、剩余总线与主总线设备上指向已删除总线的侧链引用。
fn clear_sidechain_for_bus(project: &mut Project, deleted_bus_id: &BusId) {
    clear_matching_sidechains(project, |source| {
        matches!(
            source,
            SidechainSource::Bus { bus_id } if bus_id == deleted_bus_id
        )
    });
}

fn clear_matching_sidechains(project: &mut Project, predicate: impl Fn(&SidechainSource) -> bool) {
    let all_devices = project
        .tracks
        .iter_mut()
        .flat_map(|track| track.devices.iter_mut())
        .chain(
            project
                .buses
                .iter_mut()
                .flat_map(|bus| bus.devices.iter_mut()),
        )
        .chain(project.master_devices.iter_mut());
    for slot in all_devices {
        match slot {
            DeviceSlot::NodeGroup {
                sidechain_source, ..
            }
            | DeviceSlot::ClapPlugin {
                sidechain_source, ..
            } if sidechain_source.as_ref().is_some_and(&predicate) => {
                *sidechain_source = None;
            },
            _ => {},
        }
    }
}
