// M8 MIDI 表情控制器、音频瞬态切分、内置工程模板与崩溃自动恢复统一命令封装。

import {
  dawApi,
  type MidiExpressionKindInput,
  type ProjectTemplateDto,
  type SliceTransientsArgs,
  type SliceTransientsResultDto,
} from '../api';
import type { DesktopBootstrapDto } from '../bindings';
import { daw } from './daw.svelte';

/** `midi_cc.add` 与 `midi_cc.update` 命令成功返回载荷。 */
export interface MidiExpressionCommandResult {
  event_id: string;
  track_id: string;
  clip_id: string;
  tick: number;
  kind: MidiExpressionKindInput;
  value: number;
}

/** `midi_cc.delete` 命令成功返回载荷。 */
export interface DeleteMidiExpressionResult {
  track_id: string;
  clip_id: string;
  deleted_ids: string[];
  remaining_count: number;
}

/** `project.create_from_template` 命令成功返回载荷。 */
export interface CreateFromTemplateResultDto {
  template_id: string;
  name: string;
  track_count: number;
  bus_count: number;
  tempo_bpm: number;
}

function clampTick(tick: number): number {
  return Number.isFinite(tick) ? Math.max(0, Math.round(tick)) : 0;
}

function clampFinite(value: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback;
  return Math.max(min, Math.min(max, value));
}

/** 向指定 MIDI 片段添加一条 CC 控制器（0..=127，值域 `[0, 1]`）或弯音（值域 `[-1, 1]`）表情事件。 */
export function addMidiExpression(
  trackId: string,
  clipId: string,
  tick: number,
  kind: MidiExpressionKindInput,
  value: number,
  id?: string,
): Promise<MidiExpressionCommandResult | null> {
  const normalizedKind: MidiExpressionKindInput =
    kind.type === 'cc'
      ? { type: 'cc', controller: Math.max(0, Math.min(127, Math.round(kind.controller))) }
      : { type: 'pitch_bend' };
  const clampedValue =
    normalizedKind.type === 'pitch_bend'
      ? clampFinite(value, -1, 1, 0)
      : clampFinite(value, 0, 1, 0);
  const args: Record<string, unknown> = {
    track_id: trackId,
    clip_id: clipId,
    tick: clampTick(tick),
    kind: normalizedKind,
    value: clampedValue,
  };
  if (id && id.trim()) args.id = id.trim();
  return daw.runCommand<MidiExpressionCommandResult>('midi_cc.add', args);
}

/** 更新指定 MIDI 表情事件的时间刻或数值（支持拖拽手势合并撤销）。 */
export function updateMidiExpression(
  trackId: string,
  clipId: string,
  eventId: string,
  patch: { tick?: number; value?: number },
  gestureId?: string,
): Promise<MidiExpressionCommandResult | null> {
  const args: Record<string, unknown> = {
    track_id: trackId,
    clip_id: clipId,
    event_id: eventId,
  };
  if (patch.tick !== undefined) args.tick = clampTick(patch.tick);
  if (patch.value !== undefined && Number.isFinite(patch.value)) args.value = patch.value;
  return daw.runCommand<MidiExpressionCommandResult>('midi_cc.update', args, { gestureId });
}

/** 按单个 ID 或批量 ID 数组删除 MIDI 片段中的表情事件。 */
export function deleteMidiExpression(
  trackId: string,
  clipId: string,
  eventIds: string | readonly string[],
): Promise<DeleteMidiExpressionResult | null> {
  const list = typeof eventIds === 'string' ? [eventIds] : [...eventIds];
  if (list.length === 0) return Promise.resolve(null);
  const args: Record<string, unknown> = { track_id: trackId, clip_id: clipId };
  if (list.length === 1) args.event_id = list[0];
  else args.event_ids = list;
  return daw.runCommand<DeleteMidiExpressionResult>('midi_cc.delete', args);
}

/** 对指定音频片段执行瞬态检测，按模式原地切分音频片段或提取透明鼓组 MIDI 律动轨。 */
export function sliceAudioTransients(
  args: SliceTransientsArgs,
): Promise<SliceTransientsResultDto | null> {
  const payload: Record<string, unknown> = {
    track_id: args.track_id,
    clip_id: args.clip_id,
  };
  if (args.sensitivity !== undefined) {
    payload.sensitivity = clampFinite(args.sensitivity, 0, 1, 0.55);
  }
  if (args.min_gap_ms !== undefined) {
    payload.min_gap_ms = clampFinite(args.min_gap_ms, 20, 500, 80);
  }
  if (args.mode !== undefined) {
    payload.mode = args.mode;
  }
  return daw.runCommand<SliceTransientsResultDto>('clip.slice_transients', payload);
}

/** 查询全部可用内置工程模板目录（纯只读查询，异常向上抛出以便模板选择器展示错误）。 */
export async function listProjectTemplates(): Promise<ProjectTemplateDto[]> {
  const res = await dawApi.executeCommand<{ templates: ProjectTemplateDto[] }>(
    'project.templates',
    {},
  );
  return Array.isArray(res.data?.templates) ? res.data.templates : [];
}

/** 从指定内置工程模板创建并载入新工程，清空过时的波形瓦片与渲染报告缓存。 */
export async function createProjectFromTemplate(
  templateId: string,
  name?: string,
): Promise<CreateFromTemplateResultDto | null> {
  const trimmed = name?.trim();
  const args: Record<string, unknown> = { template_id: templateId };
  if (trimmed) args.name = trimmed;
  const res = await daw.runCommand<CreateFromTemplateResultDto>(
    'project.create_from_template',
    args,
  );
  if (res) {
    daw.waveformTiles = {};
    daw.renderReport = null;
    daw.stemsReport = null;
  }
  return res;
}

/** 恢复启动时探测到的崩溃自动保存快照并同步更新主状态仓库。 */
export async function recoverAutosaveProject(): Promise<DesktopBootstrapDto | null> {
  try {
    const boot = await dawApi.recoverAutosave();
    daw.applyExternalBootstrap(boot);
    daw.pushCommandLog('recovery.recover', true, boot.project.name);
    daw.showToast(daw.t('recovery.toastRecovered', { name: boot.project.name }), 'success');
    return boot;
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    daw.pushCommandLog('recovery.recover', false, msg);
    daw.showToast(msg, 'error');
    return null;
  }
}

/** 放弃并删除崩溃自动保存快照，并刷新主状态仓库引导快照。 */
export async function discardAutosaveSnapshot(): Promise<boolean> {
  try {
    await dawApi.discardAutosave();
    if (daw.bootstrap) {
      daw.bootstrap = { ...daw.bootstrap, recovery_snapshot: null };
    }
    daw.pushCommandLog('recovery.discard', true, 'discarded');
    daw.showToast(daw.t('recovery.toastDiscarded'), 'info');
    await daw.refreshBootstrap(true);
    return true;
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    daw.pushCommandLog('recovery.discard', false, msg);
    daw.showToast(msg, 'error');
    return false;
  }
}
