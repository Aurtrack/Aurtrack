// DAW 状态仓库的纯辅助函数：类型判断、选择一致性校正与瓦片键格式化。

import type {
  ClipDto,
  DeviceSlotDto,
  ProjectSnapshotDto,
  TrackDto,
  WaveformTileDto,
} from '../bindings';

export const MASTER_BUS_ID = 'bus-master';

export interface CommandLogEntry {
  id: number;
  time: string;
  cmd: string;
  ok: boolean;
  detail: string;
}

export function formatLogTime(): string {
  const now = new Date();
  const h = String(now.getHours()).padStart(2, '0');
  const m = String(now.getMinutes()).padStart(2, '0');
  const s = String(now.getSeconds()).padStart(2, '0');
  return `${h}:${m}:${s}`;
}

export function summarizeCommandArgs(args: Record<string, unknown>): string {
  const entries = Object.entries(args).filter(([, v]) => v !== undefined);
  if (entries.length === 0) return '';
  return entries
    .slice(0, 4)
    .map(([k, v]) => `${k}=${typeof v === 'object' ? JSON.stringify(v) : String(v)}`)
    .join(' ');
}

export function insertWaveformTileCache(
  current: Record<string, WaveformTileDto>,
  key: string,
  tile: WaveformTileDto,
  maxEntries = 96,
): Record<string, WaveformTileDto> {
  const keys = Object.keys(current);
  if (keys.length < maxEntries) {
    return { ...current, [key]: tile };
  }
  const trimmed: Record<string, WaveformTileDto> = {};
  for (const keep of keys.slice(keys.length - maxEntries + 16)) {
    trimmed[keep] = current[keep];
  }
  trimmed[key] = tile;
  return trimmed;
}

/** 判断轨道是否为 MIDI 轨道（兼容不同大小写格式）。 */
export function isMidiTrack(track: TrackDto | null | undefined): boolean {
  return (track?.kind ?? '').toLowerCase() === 'midi';
}

/** 判断轨道是否为音频轨道。 */
export function isAudioTrack(track: TrackDto | null | undefined): boolean {
  return (track?.kind ?? '').toLowerCase() === 'audio';
}

/** 判断片段是否为 MIDI 片段。 */
export function isMidiClip(clip: ClipDto | null | undefined): boolean {
  return (clip?.kind ?? '').toLowerCase() === 'midi';
}

/** 判断设备槽是否为第三方 CLAP 插件槽位。 */
export function isClapDevice(slot: DeviceSlotDto): boolean {
  return slot.plugin_id !== null || slot.kind.toLowerCase().includes('clap');
}

/** 根据工程快照修正轨道/片段/总线选中态，避免删除对象后遗留悬空 ID。 */
export function reconcileSelection(
  project: ProjectSnapshotDto,
  selectedTrackId: string | null,
  selectedClipId: string | null,
  selectedBusId: string | null,
): {
  trackId: string | null;
  clipId: string | null;
  busId: string | null;
} {
  let trackId = selectedTrackId;
  let clipId = selectedClipId;
  let busId = selectedBusId;

  if (busId && !project.buses.some((bus) => bus.id === busId)) {
    busId = null;
  }

  if (!trackId || !project.tracks.some((track) => track.id === trackId)) {
    trackId = project.tracks[0]?.id ?? null;
  }

  if (clipId) {
    const owner = project.tracks.find((track) => track.clips.some((clip) => clip.id === clipId));
    if (!owner) {
      clipId = null;
    } else {
      trackId = owner.id;
    }
  }

  if (!clipId && trackId) {
    const track = project.tracks.find((item) => item.id === trackId);
    clipId = track?.clips[0]?.id ?? null;
  }

  return { trackId, clipId, busId };
}

/** 生成波形瓦片缓存键。 */
export function waveformTileKey(
  assetId: string,
  levelIndex: number,
  startBin: number,
  count: number,
): string {
  return `${assetId}:${levelIndex}:${startBin}:${count}`;
}

/** 计算工程内目标轨道与片段的对象引用。 */
export function findSelectedClip(
  project: ProjectSnapshotDto | null,
  clipId: string | null,
): { track: TrackDto; clip: ClipDto } | null {
  if (!project || !clipId) return null;
  for (const track of project.tracks) {
    const clip = track.clips.find((item) => item.id === clipId);
    if (clip) return { track, clip };
  }
  return null;
}
