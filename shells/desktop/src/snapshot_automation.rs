//! 时间线自动化通道的纯函数快照映射层：将 `Project.automation` 转换为有限数值的 Specta DTO。

use aurtrack_core::{BusId, Gain};
use aurtrack_doc::{
    AutomationCurve, AutomationLane, AutomationPoint, AutomationTarget, DeviceSlot, Project,
    automation_target_bounds,
};

use crate::dto::{AutomationLaneDto, AutomationPointDto, AutomationTargetDto};
use crate::snapshot::{find_device_slot, parameter_unit_to_str};

/// 将工程中的全部时间线自动化通道映射为前端只读快照 DTO（保证 `min`/`max` 始终有限且 `min < max`）。
pub fn automation_lanes_to_dto(project: &Project) -> Vec<AutomationLaneDto> {
    project
        .automation
        .iter()
        .map(|l| lane_to_dto(project, l))
        .collect()
}

fn lane_to_dto(project: &Project, lane: &AutomationLane) -> AutomationLaneDto {
    let (value_kind, label, unit) = describe_target(project, &lane.target);
    let (min, max) = resolve_display_bounds(project, lane, value_kind);
    let points = lane.points.iter().map(point_to_dto).collect();
    AutomationLaneDto {
        id: lane.id.as_str().to_owned(),
        target: target_to_dto(&lane.target),
        label,
        value_kind: value_kind.to_owned(),
        min,
        max,
        unit: unit.to_owned(),
        enabled: lane.enabled,
        points,
    }
}

fn point_to_dto(point: &AutomationPoint) -> AutomationPointDto {
    let curve = match point.curve {
        AutomationCurve::Step => "step",
        AutomationCurve::Smooth => "smooth",
        AutomationCurve::Linear | _ => "linear",
    };
    AutomationPointDto {
        id: point.id.as_str().to_owned(),
        tick: point.tick.as_i64() as f64,
        value: point.value,
        curve: curve.to_owned(),
    }
}

fn target_to_dto(target: &AutomationTarget) -> AutomationTargetDto {
    use AutomationTarget as T;
    let (s, n) = (Some, None);
    let (kind, ids) = match target {
        T::TrackGain { track_id: t } => ("track_gain", [s(t.as_str()), n, n, n, n]),
        T::TrackPan { track_id: t } => ("track_pan", [s(t.as_str()), n, n, n, n]),
        T::TrackMute { track_id: t } => ("track_mute", [s(t.as_str()), n, n, n, n]),
        T::TrackSendGain {
            track_id: t,
            target_bus_id: b,
        } => ("track_send_gain", [s(t.as_str()), n, s(b.as_str()), n, n]),
        T::BusGain { bus_id: b } => ("bus_gain", [n, s(b.as_str()), n, n, n]),
        T::BusPan { bus_id: b } => ("bus_pan", [n, s(b.as_str()), n, n, n]),
        T::BusMute { bus_id: b } => ("bus_mute", [n, s(b.as_str()), n, n, n]),
        T::BusSendGain {
            bus_id: b,
            target_bus_id: tb,
        } => ("bus_send_gain", [n, s(b.as_str()), s(tb.as_str()), n, n]),
        T::MasterGain => ("master_gain", [n, n, n, n, n]),
        T::MasterPan => ("master_pan", [n, n, n, n, n]),
        T::DeviceParam {
            device_id: d,
            param_key: k,
        } => ("device_param", [n, n, n, s(d.as_str()), s(k.as_str())]),
        _ => ("unknown", [n, n, n, n, n]),
    };
    let [track_id, bus_id, target_bus_id, device_id, param_key] = ids.map(|v| v.map(str::to_owned));
    AutomationTargetDto {
        kind: kind.to_owned(),
        track_id,
        bus_id,
        target_bus_id,
        device_id,
        param_key,
    }
}

fn non_empty_or<'a>(v: &'a str, fb: &'a str) -> &'a str {
    if v.trim().is_empty() { fb } else { v }
}

fn bus_name<'a>(p: &'a Project, id: &'a BusId) -> &'a str {
    p.find_bus(id)
        .map_or(id.as_str(), |b| non_empty_or(&b.name, id.as_str()))
}

fn describe_target(p: &Project, t: &AutomationTarget) -> (&'static str, String, &'static str) {
    use AutomationTarget as T;
    match t {
        T::TrackGain { .. } => ("gain", "音量".to_owned(), ""),
        T::TrackPan { .. } => ("pan", "声像".to_owned(), ""),
        T::TrackMute { .. } => ("mute", "静音".to_owned(), ""),
        T::TrackSendGain {
            target_bus_id: b, ..
        } => ("gain", format!("发送 → {}", bus_name(p, b)), ""),
        T::BusGain { bus_id } => ("gain", format!("{} · 音量", bus_name(p, bus_id)), ""),
        T::BusPan { bus_id } => ("pan", format!("{} · 声像", bus_name(p, bus_id)), ""),
        T::BusMute { bus_id } => ("mute", format!("{} · 静音", bus_name(p, bus_id)), ""),
        T::BusSendGain {
            bus_id,
            target_bus_id,
        } => (
            "gain",
            format!(
                "{} · 发送 → {}",
                bus_name(p, bus_id),
                bus_name(p, target_bus_id)
            ),
            "",
        ),
        T::MasterGain => ("gain", "主输出音量".to_owned(), ""),
        T::MasterPan => ("pan", "主输出声像".to_owned(), ""),
        T::DeviceParam {
            device_id: d,
            param_key: k,
        } => match find_device_slot(p, d) {
            Some(DeviceSlot::NodeGroup { group_id: gid, .. }) => match p.groups.get(gid) {
                Some(group) => {
                    let sock = group.interface.find_input(k);
                    let dev = non_empty_or(&group.name, gid.as_str());
                    let param = sock.map_or(k.as_str(), |item| non_empty_or(&item.name, k));
                    let unit = sock.map_or("", |item| parameter_unit_to_str(item.unit));
                    ("param", format!("{dev} · {param}"), unit)
                },
                None => ("param", format!("{} · {k}", gid.as_str()), ""),
            },
            Some(DeviceSlot::ClapPlugin { name, .. }) => (
                "param",
                format!("{} · #{k}", non_empty_or(name, "CLAP")),
                "",
            ),
            _ => ("param", format!("{} · {k}", d.as_str()), ""),
        },
        _ => ("param", t.to_string(), ""),
    }
}

fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

fn expand_upper(min: f64, extreme: f64) -> f64 {
    let edge = extreme.max(min);
    let span = edge - min;
    let raw = if span <= 1.0 {
        min + 1.0
    } else {
        edge + span * 0.1
    };
    finite_or(if span.is_finite() { raw } else { edge }, f64::MAX)
}

fn resolve_display_bounds(project: &Project, lane: &AutomationLane, kind: &str) -> (f64, f64) {
    let fallback = match kind {
        "gain" => (0.0, f64::from(Gain::MAX_LINEAR)),
        "pan" => (-1.0, 1.0),
        "mute" => (0.0, 1.0),
        _ => (f64::NEG_INFINITY, f64::INFINITY),
    };
    let (rmin, rmax) = automation_target_bounds(project, &lane.target).unwrap_or(fallback);
    let mut vals = lane
        .points
        .iter()
        .map(|p| p.value)
        .filter(|v| v.is_finite());
    let pts = vals
        .next()
        .map(|v0| vals.fold((v0, v0), |(a, b), v| (a.min(v), b.max(v))));
    let (lo, hi) = match (rmin.is_finite(), rmax.is_finite(), pts) {
        (true, true, _) => (rmin, rmax),
        (true, false, _) => (rmin, expand_upper(rmin, pts.map_or(rmin, |r| r.1))),
        (false, true, _) => (-expand_upper(-rmax, -pts.map_or(rmax, |r| r.0)), rmax),
        (false, false, Some((a, b))) if a < 0.0 || b > 1.0 => {
            let pad = if b > a {
                (b - a) * 0.1
            } else {
                (a.abs() * 0.25).max(1.0)
            };
            (finite_or(a - pad, a), finite_or(b + pad, b))
        },
        (false, false, _) => (0.0, 1.0),
    };
    ensure_strict_finite_span(lo, hi)
}

fn ensure_strict_finite_span(min: f64, max: f64) -> (f64, f64) {
    if !(min.is_finite() && max.is_finite()) {
        return (0.0, 1.0);
    }
    if min < max {
        return (min, max);
    }
    let center = min.min(max);
    let pad = (center.abs() * 0.5).max(0.5);
    let (lo, hi) = (center - pad, center + pad);
    if lo.is_finite() && hi.is_finite() && lo < hi {
        (lo, hi)
    } else if center != 0.0 {
        (center.min(center * 0.5), center.max(center * 0.5))
    } else {
        (0.0, 1.0)
    }
}
