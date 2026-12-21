// M7 音频片段非破坏性编辑、侧链防环拓扑筛选与速度/拍号事件统一命令封装。

import type { BusDto, DeviceSlotDto, ProjectSnapshotDto, TrackDto } from '../bindings';
import { daw } from './daw.svelte';
import { MASTER_BUS_ID } from './dawHelpers';

/** M7.1 音频片段非破坏性编辑补丁（反转、倍速、移调、保调开关）。 */
export interface AudioClipEditPatch {
  reversed?: boolean;
  playback_rate?: number;
  pitch_semitones?: number;
  preserve_pitch?: boolean;
}

/** 侧链选择器下拉候选项描述。 */
export interface SidechainOption {
  kind: 'track' | 'bus';
  id: string;
  label: string;
  preFader?: boolean;
}

/** 发送给后端 `device.set_sidechain` 命令的侧链输入源载荷（与 Rust `SidechainSource` 对齐）。 */
export type SidechainSourceInput =
  | { type: 'track'; track_id: string; pre_fader: boolean }
  | { type: 'bus'; bus_id: string };

/** 速度事件过渡曲线形态。 */
export type TempoCurveKind = 'step' | 'linear';

/** 更新音频片段的反转、播放倍速、移调半音数与保调时间拉伸开关（支持拖拽手势合并撤销）。 */
export function updateAudioClipEdit(
  trackId: string,
  clipId: string,
  patch: AudioClipEditPatch,
  gestureId?: string,
): Promise<unknown> {
  return daw.runCommand('clip.update', { track_id: trackId, clip_id: clipId, ...patch }, { gestureId });
}

function nodeKey(kind: 'track' | 'bus', id: string): string {
  return `${kind}:${id}`;
}

function addDeviceSidechainEdges(
  devices: readonly DeviceSlotDto[],
  consumerKey: string,
  addEdge: (producer: string, consumer: string) => void,
): void {
  for (const device of devices) {
    const src = device.sidechain_source;
    if (!src) continue;
    if (src.kind === 'track') {
      addEdge(nodeKey('track', src.id), consumerKey);
    } else if (src.kind === 'bus' && src.id !== MASTER_BUS_ID) {
      addEdge(nodeKey('bus', src.id), consumerKey);
    }
  }
}

/**
 * 计算指定归属通道（轨道、自定义总线或主总线）上设备可安全绑定的侧链输入源集合：
 * 沿 `output_bus_id`、`sends` 与现有 `sidechain_source` 构建全工程 `producer -> consumer` 路由图，
 * 从 `owner` 出发前向 BFS 收集自身及全部下游节点；任何不在下游集合中的轨道或自定义总线
 * 新增 `candidate -> owner` 侧链边均严格保证有向无环图（DAG）。
 */
export function reachableSidechainSources(
  ownerKind: 'track' | 'bus' | 'master',
  ownerId: string,
  project: ProjectSnapshotDto,
): { tracks: TrackDto[]; buses: BusDto[] } {
  const customBuses = project.buses.filter((bus) => bus.id !== MASTER_BUS_ID);
  if (ownerKind === 'master') {
    return { tracks: [...project.tracks], buses: customBuses };
  }

  const outgoing = new Map<string, string[]>();
  const addEdge = (producer: string, consumer: string) => {
    const list = outgoing.get(producer);
    if (list) list.push(consumer);
    else outgoing.set(producer, [consumer]);
  };

  for (const track of project.tracks) {
    const tKey = nodeKey('track', track.id);
    if (track.output_bus_id && track.output_bus_id !== MASTER_BUS_ID) {
      addEdge(tKey, nodeKey('bus', track.output_bus_id));
    }
    for (const send of track.sends) {
      if (send.target_bus_id !== MASTER_BUS_ID) {
        addEdge(tKey, nodeKey('bus', send.target_bus_id));
      }
    }
    addDeviceSidechainEdges(track.devices, tKey, addEdge);
  }

  for (const bus of customBuses) {
    const bKey = nodeKey('bus', bus.id);
    if (bus.output_bus_id && bus.output_bus_id !== MASTER_BUS_ID) {
      addEdge(bKey, nodeKey('bus', bus.output_bus_id));
    }
    for (const send of bus.sends) {
      if (send.target_bus_id !== MASTER_BUS_ID) {
        addEdge(bKey, nodeKey('bus', send.target_bus_id));
      }
    }
    addDeviceSidechainEdges(bus.devices, bKey, addEdge);
  }

  const startKey = nodeKey(ownerKind, ownerId);
  const downstream = new Set<string>([startKey]);
  const queue: string[] = [startKey];
  while (queue.length > 0) {
    const cur = queue.shift();
    if (!cur) continue;
    const nextList = outgoing.get(cur);
    if (!nextList) continue;
    for (const next of nextList) {
      if (!downstream.has(next)) {
        downstream.add(next);
        queue.push(next);
      }
    }
  }

  return {
    tracks: project.tracks.filter((track) => !downstream.has(nodeKey('track', track.id))),
    buses: customBuses.filter((bus) => !downstream.has(nodeKey('bus', bus.id))),
  };
}

/** 为指定设备槽绑定或清除外部侧链调制输入源（传入 `null` 清除）。 */
export function setDeviceSidechain(
  deviceId: string,
  source: SidechainSourceInput | null,
): Promise<unknown> {
  return daw.runCommand('device.set_sidechain', { device_id: deviceId, source });
}

/** 在指定音乐刻新建速度变更事件。 */
export function createTempoEvent(
  tick: number,
  bpm: number,
  curve: TempoCurveKind = 'step',
): Promise<unknown> {
  const safeTick = Number.isFinite(tick) ? Math.max(0, Math.round(tick)) : 0;
  return daw.runCommand('tempo.create', { tick: safeTick, bpm, curve });
}

/** 更新指定速度事件的时间刻、速度 BPM 或过渡曲线（支持手势合并撤销）。 */
export function updateTempoEvent(
  eventId: string,
  patch: { tick?: number; bpm?: number; curve?: TempoCurveKind },
  gestureId?: string,
): Promise<unknown> {
  const normalized: Record<string, unknown> = { event_id: eventId };
  if (patch.tick !== undefined) {
    normalized.tick = Number.isFinite(patch.tick) ? Math.max(0, Math.round(patch.tick)) : 0;
  }
  if (patch.bpm !== undefined) normalized.bpm = patch.bpm;
  if (patch.curve !== undefined) normalized.curve = patch.curve;
  return daw.runCommand('tempo.update', normalized, { gestureId });
}

/** 按 ID 删除指定的速度变更事件。 */
export function deleteTempoEvent(eventId: string): Promise<unknown> {
  return daw.runCommand('tempo.delete', { event_id: eventId });
}

/** 在指定音乐刻新增、原地更新或移除拍号变更事件。 */
export function setTimeSigEvent(
  tick: number,
  opts: { id?: string; numerator?: number; denominator?: number; remove?: boolean },
): Promise<unknown> {
  const safeTick = Number.isFinite(tick) ? Math.max(0, Math.round(tick)) : 0;
  return daw.runCommand('timesig.set', { tick: safeTick, ...opts });
}
