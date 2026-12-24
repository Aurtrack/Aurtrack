// M9 片段静音/循环/复制/并轨、轨道色标管理、排序、自动交叉淡变与音频适配小节命令封装。

import type { AssetDto, ClipDto, ProjectSnapshotDto } from '../bindings';
import type { I18nKey } from '../i18n';
import { tickToFrameWithTempoMap, timeSigAtTick, type TempoMapInput } from '../math/tempoMapMath';
import { PPQ } from '../math/timelineMath';
import { daw } from './daw.svelte';

const MIN_PLAYBACK_RATE = 0.25;
const MAX_PLAYBACK_RATE = 4.0;

/** 后端 `validate_optional_color` 兼容的纯 ASCII 语义色标 ID（仅含字母/数字/`-`/`_`，不含 `#`）。 */
export type TrackColorId = 'cobalt' | 'teal' | 'amber' | 'crimson' | 'violet' | 'emerald' | 'rose' | 'slate';

/** 瑞士制图蓝图语义色盘条目：映射后端语义色名至前端高对比度主色与柔和底色。 */
export interface TrackColorSwatch {
  readonly id: TrackColorId;
  readonly hex: string;
  readonly softBg: string;
  readonly labelKey: I18nKey;
}

/** 8 组面向轨道与总线的瑞士制图语义色盘。 */
export const TRACK_COLOR_PALETTE: readonly TrackColorSwatch[] = [
  { id: 'cobalt', hex: '#2563EB', softBg: 'rgba(37, 99, 235, 0.12)', labelKey: 'color.cobalt' },
  { id: 'teal', hex: '#0D9488', softBg: 'rgba(13, 148, 136, 0.12)', labelKey: 'color.teal' },
  { id: 'amber', hex: '#D97706', softBg: 'rgba(217, 119, 6, 0.12)', labelKey: 'color.amber' },
  { id: 'crimson', hex: '#DC2626', softBg: 'rgba(220, 38, 38, 0.12)', labelKey: 'color.crimson' },
  { id: 'violet', hex: '#7C3AED', softBg: 'rgba(124, 58, 237, 0.12)', labelKey: 'color.violet' },
  { id: 'emerald', hex: '#059669', softBg: 'rgba(5, 150, 105, 0.12)', labelKey: 'color.emerald' },
  { id: 'rose', hex: '#DB2777', softBg: 'rgba(219, 39, 119, 0.12)', labelKey: 'color.rose' },
  { id: 'slate', hex: '#475569', softBg: 'rgba(71, 85, 105, 0.12)', labelKey: 'color.slate' },
] as const;

const TRACK_COLOR_BY_ID: ReadonlyMap<string, TrackColorSwatch> = new Map(
  TRACK_COLOR_PALETTE.map((swatch) => [swatch.id, swatch]),
);

/** 根据后端存储的语义色标 ID 查找完整色盘条目；未匹配或为空时返回 `null`。 */
export function resolveTrackColorSwatch(color: string | null | undefined): TrackColorSwatch | null {
  if (!color) return null;
  const normalized = color.trim().toLowerCase();
  return normalized ? (TRACK_COLOR_BY_ID.get(normalized) ?? null) : null;
}

/** 将后端语义色标 ID 解析为前端渲染用 `#RRGGBB` 颜色值；无效或未设置时返回 `null`。 */
export function resolveTrackColorHex(color: string | null | undefined): string | null {
  return resolveTrackColorSwatch(color)?.hex ?? null;
}

/** M9 片段静音与循环播放属性补丁（`loop_length: null` 等价于发送 `clear_loop_length: true`）。 */
export interface ClipPlaybackPatch {
  muted?: boolean;
  loop_enabled?: boolean;
  loop_length?: number | null;
  clear_loop_length?: boolean;
}

/** `clip.duplicate` 命令成功返回载荷。 */
export interface ClipDuplicateResultDto {
  track_id: string;
  source_clip_id: string;
  clip_id: string;
  start: number;
  duration: number;
  name: string;
}

/** `clip.consolidate` 命令成功返回载荷（统一覆盖 MIDI 展平与音频离线并轨）。 */
export interface ClipConsolidateResultDto {
  track_id: string;
  kind: 'midi' | 'audio';
  clip_id: string;
  replaced_clip_ids: string[];
  start: number;
  duration: number;
  name: string;
  note_count?: number;
  cc_count?: number;
  asset_id?: string;
  frames?: number;
}

/** `track.duplicate` 命令成功返回载荷。 */
export interface TrackDuplicateResultDto {
  source_track_id: string;
  track_id: string;
  index: number;
  name: string;
  clip_count: number;
  device_count: number;
}

/** `track.reorder` 命令成功返回载荷。 */
export interface TrackReorderResultDto {
  track_id: string;
  from_index: number;
  to_index: number;
}

/** 音频片段适配目标小节数的纯计算结果计划。 */
export interface FitToBarsPlan {
  duration: number;
  playback_rate: number;
  preserve_pitch: true;
  clamped: boolean;
}

/** 更新片段静音、循环开关与循环周期长度（自动避免同时传 `loop_length` 与 `clear_loop_length: true`）。 */
export function updateClipPlayback(
  trackId: string,
  clipId: string,
  patch: ClipPlaybackPatch,
  gestureId?: string,
): Promise<Record<string, unknown> | null> {
  const args: Record<string, unknown> = { track_id: trackId, clip_id: clipId };
  if (patch.muted !== undefined) args.muted = Boolean(patch.muted);
  if (patch.loop_enabled !== undefined) args.loop_enabled = Boolean(patch.loop_enabled);
  if (patch.clear_loop_length === true || patch.loop_length === null) {
    args.clear_loop_length = true;
  } else if (typeof patch.loop_length === 'number' && Number.isFinite(patch.loop_length)) {
    args.loop_length = Math.max(1, Math.round(patch.loop_length));
  }
  return daw.runCommand<Record<string, unknown>>('clip.update', args, { gestureId });
}

/** 一键翻转指定片段的静音开关。 */
export function toggleClipMute(trackId: string, clipId: string, currentlyMuted: boolean): Promise<Record<string, unknown> | null> {
  return updateClipPlayback(trackId, clipId, { muted: !currentlyMuted });
}

/** 深拷贝指定片段至目标起始刻（默认紧随原片段末尾）并选中新片段。 */
export async function duplicateClip(
  trackId: string,
  clipId: string,
  opts?: { target_start?: number; targetStart?: number; name?: string },
): Promise<ClipDuplicateResultDto | null> {
  const args: Record<string, unknown> = { track_id: trackId, clip_id: clipId };
  const rawStart = opts?.target_start ?? opts?.targetStart;
  if (typeof rawStart === 'number' && Number.isFinite(rawStart)) args.target_start = Math.max(0, Math.round(rawStart));
  const trimmedName = opts?.name?.trim();
  if (trimmedName) args.name = trimmedName;
  const res = await daw.runCommand<ClipDuplicateResultDto>('clip.duplicate', args);
  if (res?.clip_id) daw.selectClip(trackId, res.clip_id);
  return res;
}

/** 将同一轨道上的一个或多个片段并轨合并为单个新片段，并选中新生成的并轨片段。 */
export async function consolidateClips(
  trackId: string,
  clipIds: readonly string[],
  name?: string,
): Promise<ClipConsolidateResultDto | null> {
  const uniqueIds: string[] = [];
  const seen = new Set<string>();
  for (const id of clipIds) {
    const trimmed = id.trim();
    if (trimmed && !seen.has(trimmed)) { seen.add(trimmed); uniqueIds.push(trimmed); }
  }
  if (uniqueIds.length === 0) return null;
  const args: Record<string, unknown> = { track_id: trackId, clip_ids: uniqueIds };
  const trimmedName = name?.trim();
  if (trimmedName) args.name = trimmedName;
  const res = await daw.runCommand<ClipConsolidateResultDto>('clip.consolidate', args);
  if (res?.clip_id) daw.selectClip(trackId, res.clip_id);
  return res;
}

/** 设置或清除指定轨道的语义色标签（传 `null` 或空白字符串时发送 `clear_color: true`）。 */
export function setTrackColor(trackId: string, color: string | null): Promise<Record<string, unknown> | null> {
  const trimmed = color?.trim() ?? '';
  return daw.runCommand<Record<string, unknown>>(
    'track.update',
    trimmed ? { track_id: trackId, color: trimmed } : { track_id: trackId, clear_color: true },
  );
}

/** 设置或清除指定自定义混音总线的语义色标签（传 `null` 或空白字符串时发送 `clear_color: true`）。 */
export function setBusColor(busId: string, color: string | null): Promise<Record<string, unknown> | null> {
  const trimmed = color?.trim() ?? '';
  return daw.runCommand<Record<string, unknown>>(
    'bus.update',
    trimmed ? { bus_id: busId, color: trimmed } : { bus_id: busId, clear_color: true },
  );
}

/** 深拷贝指定轨道（含设备链、路由、色标及可选片段）并选中新轨道。 */
export async function duplicateTrack(trackId: string, includeClips = true, name?: string): Promise<TrackDuplicateResultDto | null> {
  const args: Record<string, unknown> = { track_id: trackId, include_clips: Boolean(includeClips) };
  const trimmedName = name?.trim();
  if (trimmedName) args.name = trimmedName;
  const res = await daw.runCommand<TrackDuplicateResultDto>('track.duplicate', args);
  if (res?.track_id) daw.selectTrack(res.track_id);
  return res;
}

/** 将指定轨道移动至工程轨道列表的新下标位置。 */
export function reorderTrack(trackId: string, toIndex: number): Promise<TrackReorderResultDto | null> {
  const safeIndex = Number.isFinite(toIndex) ? Math.max(0, Math.round(toIndex)) : 0;
  return daw.runCommand<TrackReorderResultDto>('track.reorder', { track_id: trackId, to_index: safeIndex });
}

/** 切换工程全局重叠音频片段自动交叉淡变开关。 */
export function setProjectAutoCrossfade(enabled: boolean): Promise<Record<string, unknown> | null> {
  return daw.runCommand<Record<string, unknown>>('project.update', { auto_crossfade: Boolean(enabled) });
}

/** 纯函数计算音频片段适配指定小节数的目标时长刻与保调播放倍速（结合 TempoMap 精确积分并钳制至 `[0.25, 4.0]`）。 */
export function computeFitToBarsPlan(
  project: ProjectSnapshotDto,
  clip: ClipDto,
  asset: AssetDto,
  bars: number,
): FitToBarsPlan | null {
  if (clip.kind !== 'audio' || !Number.isFinite(bars) || bars <= 0) return null;
  if (!Number.isFinite(asset.frames) || asset.frames <= 0) return null;
  if (!Number.isFinite(asset.sample_rate) || asset.sample_rate <= 0) return null;
  if (!Number.isFinite(project.sample_rate) || project.sample_rate <= 0) return null;

  const tempoInput: TempoMapInput = {
    baseBpm: project.tempo_bpm, baseNum: project.time_sig_num, baseDen: project.time_sig_den,
    sampleRate: project.sample_rate, tempoEvents: project.tempo_events, timeSigEvents: project.time_sig_events,
  };
  const { numerator, denominator } = timeSigAtTick(tempoInput, clip.start_tick);
  const targetDuration = Math.max(1, Math.round(bars * ((PPQ * 4 * numerator) / denominator)));
  const startFrame = tickToFrameWithTempoMap(tempoInput, clip.start_tick);
  const endFrame = tickToFrameWithTempoMap(tempoInput, clip.start_tick + targetDuration);
  const targetFrames = Math.max(1, endFrame - startFrame);

  const rawRemaining = Math.max(1, asset.frames - Math.max(0, clip.source_offset_frames ?? 0));
  const remainingFrames =
    asset.sample_rate !== project.sample_rate
      ? Math.max(1, rawRemaining * (project.sample_rate / asset.sample_rate))
      : rawRemaining;

  const rawRate = remainingFrames / targetFrames;
  const clamped = rawRate < MIN_PLAYBACK_RATE || rawRate > MAX_PLAYBACK_RATE;
  const bounded = Math.max(MIN_PLAYBACK_RATE, Math.min(MAX_PLAYBACK_RATE, rawRate));
  return { duration: targetDuration, playback_rate: Math.round(bounded * 10_000) / 10_000, preserve_pitch: true, clamped };
}

/** 将指定音频片段一键适配至目标小节数（自动开启保调拉伸并更新片段时长与倍速）。 */
export async function fitAudioClipToBars(trackId: string, clip: ClipDto, bars: number): Promise<FitToBarsPlan | null> {
  const project = daw.project;
  if (!project || !clip.asset_id) return null;
  const asset = project.assets.find((item) => item.id === clip.asset_id);
  if (!asset) return null;
  const plan = computeFitToBarsPlan(project, clip, asset, bars);
  if (!plan) return null;
  const res = await daw.runCommand('clip.update', {
    track_id: trackId,
    clip_id: clip.id,
    duration: plan.duration,
    playback_rate: plan.playback_rate,
    preserve_pitch: plan.preserve_pitch,
  });
  return res ? plan : null;
}
