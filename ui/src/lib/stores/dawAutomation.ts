// 时间线自动化通道的统一命令总线封装、归属解析、目标枚举与分组映射工具。

import { dawApi } from '../api';
import type {
  AutomationLaneDto,
  AutomationTargetDto,
  DeviceSlotDto,
  GroupSocketDto,
  ProjectSnapshotDto,
  TrackDto,
} from '../bindings';
import type { AutomationCurveKind, AutomationValueKind } from '../math/automationMath';
import type { ExtraLaneRowSpec } from '../math/timelineLayout';
import { daw } from './daw.svelte';
import { isClapDevice } from './dawHelpers';

const MAX_GAIN_LINEAR = 4.0;

export interface AutomationTargetOption {
  key: string;
  label: string;
  target: Record<string, unknown>;
  defaultValue: number;
}
export interface AutomationLaneOwner { trackId: string | null; busId: string | null; isMaster: boolean; }
export interface TrackLaneMap {
  trackLaneIds: Map<string, string[]>;
  extraLaneRows: ExtraLaneRowSpec[];
  laneById: Map<string, AutomationLaneDto>;
}
export type AutomationInitialPoint = { tick: number; value: number; curve?: AutomationCurveKind };
export type AutomationPointPatch = { tick?: number; value?: number; curve?: AutomationCurveKind };
export type AutomationCommandOptions = { silent?: boolean; skipRefresh?: boolean; skipLog?: boolean };

/** 将快照中的曲线字符串归一化为受支持的插值类型。 */
export function normalizeCurve(curve: string): AutomationCurveKind {
  return curve === 'step' || curve === 'smooth' ? curve : 'linear';
}

/** 将快照中的数值语义字符串归一化为格式化类别。 */
export function normalizeValueKind(kind: string): AutomationValueKind {
  return kind === 'gain' || kind === 'pan' || kind === 'mute' ? kind : 'param';
}

/** 生成与 Rust `AutomationTarget::Display` 一致的规范目标键，用于去重校验。 */
export function automationTargetKey(target: AutomationTargetDto): string {
  switch (target.kind) {
    case 'track_gain': return `track:${target.track_id ?? ''}:gain`;
    case 'track_pan': return `track:${target.track_id ?? ''}:pan`;
    case 'track_mute': return `track:${target.track_id ?? ''}:mute`;
    case 'track_send_gain': return `track:${target.track_id ?? ''}:send:${target.target_bus_id ?? ''}`;
    case 'bus_gain': return `bus:${target.bus_id ?? ''}:gain`;
    case 'bus_pan': return `bus:${target.bus_id ?? ''}:pan`;
    case 'bus_mute': return `bus:${target.bus_id ?? ''}:mute`;
    case 'master_gain': return 'master:gain';
    case 'master_pan': return 'master:pan';
    case 'device_param': return `device:${target.device_id ?? ''}:${target.param_key ?? ''}`;
    default: return target.kind;
  }
}

/** 创建指定工程参数目标的自动化通道（`target` 需使用 Rust `#[serde(tag = "type")]` 结构）。 */
export function createAutomationLane(
  target: Record<string, unknown>,
  initialPoints?: AutomationInitialPoint[],
): Promise<{ lane_id: string } | null> {
  const args: Record<string, unknown> = { target };
  if (initialPoints && initialPoints.length > 0) {
    args.points = initialPoints.map((pt) => ({
      tick: Math.max(0, Math.round(pt.tick)),
      value: pt.value,
      ...(pt.curve ? { curve: pt.curve } : {}),
    }));
  }
  return daw.runCommand<{ lane_id: string }>('automation.lane_create', args);
}

/** 删除指定自动化通道及其全部控制点。 */
export function deleteAutomationLane(laneId: string): Promise<unknown> {
  return daw.runCommand('automation.lane_delete', { lane_id: laneId });
}

/** 切换指定自动化通道的启用/旁通状态。 */
export function setAutomationLaneEnabled(laneId: string, enabled: boolean): Promise<unknown> {
  return daw.runCommand('automation.lane_set_enabled', { lane_id: laneId, enabled });
}

/** 向自动化通道插入控制点；开启 `replaceAtTick` 时就地更新同刻已有控制点。 */
export function addAutomationPoint(
  laneId: string,
  tick: number,
  value: number,
  curve?: AutomationCurveKind,
  replaceAtTick?: boolean,
): Promise<{ point_id: string } | null> {
  return daw.runCommand<{ point_id: string }>('automation.point_add', {
    lane_id: laneId, tick: Math.max(0, Math.round(tick)), value, curve, replace_at_tick: replaceAtTick,
  });
}

/** 更新单个自动化控制点的时间刻、数值或曲线形态（支持按 `gestureId` 合并撤销）。 */
export function updateAutomationPoint(
  laneId: string,
  pointId: string,
  patch: AutomationPointPatch,
  gestureId?: string | null,
  options?: AutomationCommandOptions,
): Promise<unknown> {
  const tick = patch.tick !== undefined ? Math.max(0, Math.round(patch.tick)) : undefined;
  return daw.runCommand(
    'automation.point_update',
    { lane_id: laneId, point_id: pointId, tick, value: patch.value, curve: patch.curve },
    { gestureId: gestureId ?? null, ...options },
  );
}

/** 从自动化通道中删除单个控制点。 */
export function deleteAutomationPoint(laneId: string, pointId: string): Promise<unknown> {
  return daw.runCommand('automation.point_delete', { lane_id: laneId, point_id: pointId });
}

/** 解析自动化通道所属的轨道、总线或主输出（`device_param` 通过扫描设备链归属解析）。 */
export function resolveLaneOwner(project: ProjectSnapshotDto, lane: AutomationLaneDto): AutomationLaneOwner {
  const t = lane.target;
  if (t.kind === 'track_gain' || t.kind === 'track_pan' || t.kind === 'track_mute' || t.kind === 'track_send_gain') {
    return { trackId: t.track_id, busId: null, isMaster: false };
  }
  if (t.kind === 'bus_gain' || t.kind === 'bus_pan' || t.kind === 'bus_mute') {
    return { trackId: null, busId: t.bus_id, isMaster: false };
  }
  if (t.kind === 'master_gain' || t.kind === 'master_pan') {
    return { trackId: null, busId: null, isMaster: true };
  }
  if (t.kind === 'device_param' && t.device_id) {
    const track = project.tracks.find((item) => item.devices.some((dev) => dev.id === t.device_id));
    if (track) return { trackId: track.id, busId: null, isMaster: false };
    const bus = project.buses.find((item) => item.devices.some((dev) => dev.id === t.device_id));
    if (bus) return { trackId: null, busId: bus.id, isMaster: false };
  }
  return { trackId: null, busId: null, isMaster: false };
}

/** 将工程全部自动化通道按所属轨道与底部附加（总线/主输出）行分组并建立 ID 索引。 */
export function buildTrackLaneMap(project: ProjectSnapshotDto): TrackLaneMap {
  const trackSet = new Set(project.tracks.map((track) => track.id));
  const trackLaneIds = new Map<string, string[]>();
  const extraLaneRows: ExtraLaneRowSpec[] = [];
  const laneById = new Map<string, AutomationLaneDto>();

  for (const lane of project.automation) {
    laneById.set(lane.id, lane);
    const owner = resolveLaneOwner(project, lane);
    if (owner.trackId && trackSet.has(owner.trackId)) {
      const list = trackLaneIds.get(owner.trackId);
      if (list) list.push(lane.id);
      else trackLaneIds.set(owner.trackId, [lane.id]);
    } else {
      extraLaneRows.push({ laneId: lane.id, busId: owner.isMaster ? null : owner.busId });
    }
  }
  return { trackLaneIds, extraLaneRows, laneById };
}

function resolveSocketDefault(socket: GroupSocketDto): number {
  let val = socket.default_value !== null && Number.isFinite(socket.default_value) ? socket.default_value : 0;
  if (socket.min !== null && Number.isFinite(socket.min) && val < socket.min) val = socket.min;
  if (socket.max !== null && Number.isFinite(socket.max) && val > socket.max) val = socket.max;
  return socket.socket_type === 'int' ? Math.round(val) : val;
}

function appendNodeGroupTargets(
  out: AutomationTargetOption[],
  project: ProjectSnapshotDto,
  devices: readonly DeviceSlotDto[],
  groupInputs?: ReadonlyMap<string, readonly GroupSocketDto[]>,
  prefix = '',
): void {
  if (!groupInputs) return;
  for (const device of devices) {
    if (isClapDevice(device) || device.kind !== 'node_group' || !device.group_id) continue;
    const sockets = groupInputs.get(device.group_id);
    if (!sockets || sockets.length === 0) continue;
    const groupName = project.groups.find((g) => g.id === device.group_id)?.name ?? device.group_id;
    const devName = device.name.trim() || groupName;
    for (const socket of sockets) {
      if (socket.socket_type !== 'control' && socket.socket_type !== 'int') continue;
      const paramName = socket.name.trim() || socket.id;
      out.push({
        key: `device:${device.id}:${socket.id}`,
        label: prefix ? `${prefix} · ${devName} · ${paramName}` : `${devName} · ${paramName}`,
        target: { type: 'device_param', device_id: device.id, param_key: socket.id },
        defaultValue: resolveSocketDefault(socket),
      });
    }
  }
}

/** 列出指定轨道可建立自动化的参数目标（音量、声像、静音、发送增益与节点组控制/整数端口）。 */
export function listAutomatableTargetsForTrack(
  project: ProjectSnapshotDto,
  track: TrackDto,
  groupInputs?: ReadonlyMap<string, readonly GroupSocketDto[]>,
): AutomationTargetOption[] {
  const items: AutomationTargetOption[] = [
    { key: `track:${track.id}:gain`, label: daw.t('automation.trackGain'), target: { type: 'track_gain', track_id: track.id }, defaultValue: 1.0 },
    { key: `track:${track.id}:pan`, label: daw.t('automation.trackPan'), target: { type: 'track_pan', track_id: track.id }, defaultValue: 0.0 },
    { key: `track:${track.id}:mute`, label: daw.t('automation.trackMute'), target: { type: 'track_mute', track_id: track.id }, defaultValue: 0.0 },
  ];
  for (const send of track.sends) {
    const busName = project.buses.find((b) => b.id === send.target_bus_id)?.name.trim() || send.target_bus_id;
    const gain = Number.isFinite(send.gain) ? Math.max(0, Math.min(MAX_GAIN_LINEAR, send.gain)) : 0;
    items.push({
      key: `track:${track.id}:send:${send.target_bus_id}`,
      label: daw.t('automation.trackSend', { name: busName }),
      target: { type: 'track_send_gain', track_id: track.id, target_bus_id: send.target_bus_id },
      defaultValue: gain,
    });
  }
  appendNodeGroupTargets(items, project, track.devices, groupInputs);
  return items;
}

/** 列出主输出与全部自定义总线可建立自动化的参数目标。 */
export function listAutomatableTargetsForMasterAndBuses(
  project: ProjectSnapshotDto,
  groupInputs?: ReadonlyMap<string, readonly GroupSocketDto[]>,
): AutomationTargetOption[] {
  const items: AutomationTargetOption[] = [
    { key: 'master:gain', label: daw.t('automation.masterGain'), target: { type: 'master_gain' }, defaultValue: 1.0 },
    { key: 'master:pan', label: daw.t('automation.masterPan'), target: { type: 'master_pan' }, defaultValue: 0.0 },
  ];
  for (const bus of project.buses) {
    const name = bus.name.trim() || bus.id;
    items.push(
      { key: `bus:${bus.id}:gain`, label: daw.t('automation.busGain', { name }), target: { type: 'bus_gain', bus_id: bus.id }, defaultValue: 1.0 },
      { key: `bus:${bus.id}:pan`, label: daw.t('automation.busPan', { name }), target: { type: 'bus_pan', bus_id: bus.id }, defaultValue: 0.0 },
      { key: `bus:${bus.id}:mute`, label: daw.t('automation.busMute', { name }), target: { type: 'bus_mute', bus_id: bus.id }, defaultValue: 0.0 },
    );
    appendNodeGroupTargets(items, project, bus.devices, groupInputs, name);
  }
  return items;
}

/** 并行拉取指定节点组的公开输入端口列表，供自动化目标菜单筛选 `control`/`int` 端口。 */
export async function loadGroupInputs(
  groupIds: readonly string[],
): Promise<Map<string, readonly GroupSocketDto[]>> {
  const unique = [...new Set(groupIds.filter((id) => id.length > 0))];
  const map = new Map<string, readonly GroupSocketDto[]>();
  const details = await Promise.all(unique.map((id) => dawApi.getGroupGraph(id).catch(() => null)));
  for (let i = 0; i < unique.length; i += 1) {
    const detail = details[i];
    if (detail) map.set(unique[i], detail.inputs);
  }
  return map;
}
