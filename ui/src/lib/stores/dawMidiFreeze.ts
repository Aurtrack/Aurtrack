// 标准 MIDI 导入导出、轨道离线冻结/解冻与音频片段淡入淡出命令及曲线辅助函数。

import { dawApi } from '../api';
import { daw } from './daw.svelte';
import { findSelectedClip } from './dawHelpers';
import { recording } from './recording.svelte';

/** 与 Rust `aurtrack_doc::FadeCurve` 序列化 `snake_case` 契约严格对齐的曲线名。 */
export type FadeCurveName = 'linear' | 'equal_power' | 'exponential' | 'logarithmic';

export const FADE_CURVES: readonly FadeCurveName[] = [
  'linear',
  'equal_power',
  'exponential',
  'logarithmic',
];

export interface ClipFadePatch {
  fade_in_frames?: number;
  fade_out_frames?: number;
  fade_in_curve?: FadeCurveName | string;
  fade_out_curve?: FadeCurveName | string;
}

interface MidiImportResult {
  imported_tracks?: string[];
  created_clip_ids?: string[];
  total_notes?: number;
  track_count?: number;
}

interface MidiExportResult {
  output_path: string;
  track_count?: number;
  total_notes?: number;
  bytes_written?: number;
}

/** 将后端或表单传入的曲线名归一化为合法的 `FadeCurveName`（未知值回退为 `linear`）。 */
export function normalizeFadeCurve(raw: string | null | undefined): FadeCurveName {
  if (raw === 'equal_power' || raw === 'exponential' || raw === 'logarithmic') {
    return raw;
  }
  return 'linear';
}

/** 计算归一化进度 `t ∈ [0, 1]` 对应的淡变线性增益，公式与 Rust `FadeCurve::evaluate` 一致。 */
export function evaluateFadeCurve(curve: string | null | undefined, t: number): number {
  if (!Number.isFinite(t) || t <= 0) return 0;
  if (t >= 1) return 1;
  const kind = normalizeFadeCurve(curve);
  let gain = t;
  if (kind === 'equal_power') {
    gain = Math.sin(t * (Math.PI / 2));
  } else if (kind === 'exponential') {
    gain = t * t;
  } else if (kind === 'logarithmic') {
    const inv = 1 - t;
    gain = 1 - inv * inv;
  }
  return Math.max(0, Math.min(1, gain));
}

/** 将毫秒时长转换为工程采样率下的非负整帧数。 */
export function msToProjectFrames(ms: number, sampleRate: number): number {
  const safeMs = Number.isFinite(ms) && ms > 0 ? ms : 0;
  const safeRate = Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48_000;
  return Math.max(0, Math.round((safeMs * safeRate) / 1000));
}

/** 将工程采样率下的帧数转换为毫秒时长（保留 1 位小数，避免浮点数尾噪）。 */
export function projectFramesToMs(frames: number, sampleRate: number): number {
  const safeFrames = Number.isFinite(frames) && frames > 0 ? frames : 0;
  const safeRate = Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48_000;
  return Math.round(((safeFrames * 1000) / safeRate) * 10) / 10;
}

/** 打开系统文件对话框并导入标准 MIDI 文件（`.mid` / `.midi`），成功时弹出音轨与音符计数提示。 */
export async function importMidiFile(): Promise<boolean> {
  const path = await dawApi.pickMidiFile(false).catch(() => null);
  if (!path) return false;
  const res = await daw.runCommand<MidiImportResult>('midi.import', {
    path,
    apply_tempo: true,
  });
  if (!res) return false;
  const tracks = Array.isArray(res.imported_tracks)
    ? res.imported_tracks.length
    : (res.track_count ?? 0);
  const notes = res.total_notes ?? 0;
  daw.showToast(daw.t('midi.toastImported', { tracks, notes }), 'success');
  return true;
}

/** 打开保存对话框并将工程中全部非空 MIDI 轨道导出为标准 MIDI 文件（`.mid`）。 */
export async function exportMidiFile(): Promise<boolean> {
  const baseName = daw.project?.name?.trim() || 'aurtrack';
  const path = await dawApi.pickMidiFile(true, `${baseName}.mid`).catch(() => null);
  if (!path) return false;
  const res = await daw.runCommand<MidiExportResult>('midi.export', {
    output_path: path,
  });
  if (!res) return false;
  const tracks = res.track_count ?? 0;
  const notes = res.total_notes ?? 0;
  daw.showToast(daw.t('midi.toastExported', { tracks, notes }), 'success');
  return true;
}

/** 切换指定轨道的冻结（离线预渲染，附带 2.0 秒尾音）与解冻状态。 */
export async function toggleTrackFreeze(
  trackId: string,
  currentlyFrozen: boolean,
): Promise<boolean> {
  if (currentlyFrozen) {
    const res = await daw.runCommand('track.unfreeze', { track_id: trackId });
    if (!res) return false;
    daw.showToast(daw.t('freeze.toastUnfrozen'), 'success');
    return true;
  }
  daw.showToast(daw.t('freeze.toastFreezing'), 'info');
  const res = await daw.runCommand('track.freeze', {
    track_id: trackId,
    tail_seconds: 2.0,
  });
  if (!res) return false;
  if (recording.status.armed_track_id === trackId) {
    void recording.refreshStatus();
  }
  daw.showToast(daw.t('freeze.toastFrozen'), 'success');
  return true;
}

/** 更新音频片段的淡入/淡出帧数与曲线形态；自动补齐 `clip.update` 所需的所属 `track_id`。 */
export async function updateClipFades(
  clipId: string,
  patch: ClipFadePatch,
  trackId?: string,
  gestureId?: string,
): Promise<unknown> {
  const ownerTrackId = trackId ?? findSelectedClip(daw.project, clipId)?.track.id;
  if (!ownerTrackId) return null;
  const args: Record<string, unknown> = { track_id: ownerTrackId, clip_id: clipId };
  if (patch.fade_in_frames !== undefined) {
    args.fade_in_frames = Math.max(0, Math.round(patch.fade_in_frames));
  }
  if (patch.fade_out_frames !== undefined) {
    args.fade_out_frames = Math.max(0, Math.round(patch.fade_out_frames));
  }
  if (patch.fade_in_curve !== undefined) {
    args.fade_in_curve = patch.fade_in_curve;
  }
  if (patch.fade_out_curve !== undefined) {
    args.fade_out_curve = patch.fade_out_curve;
  }
  return daw.runCommand('clip.update', args, gestureId ? { gestureId } : undefined);
}
