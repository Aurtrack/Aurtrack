// M5 专业编曲与混音命令辅助：片段切割、段落标记增删改、音符量化/摇摆/人性化、批量移调与剪贴板粘贴。

import { dawApi } from '../api';
import type { NoteDto } from '../bindings';
import {
  type ClipboardNoteItem,
  computeDuplicateAnchor,
  computeTransposedNotes,
  expandClipboardNotes,
  packNotesToClipboard,
} from '../math/pianoScale';
import { daw } from './daw.svelte';
import { isMidiClip } from './dawHelpers';
import { telemetry } from './telemetry.svelte';

export type MarkerColorTag = 'accent' | 'teal' | 'amber' | 'rose' | 'violet';

export const MARKER_COLOR_TAGS: readonly MarkerColorTag[] = [
  'accent',
  'teal',
  'amber',
  'rose',
  'violet',
];

export interface QuantizeOptions {
  noteIds?: string[];
  gridTicks: number;
  strength?: number;
  swing?: number;
  quantizeEnd?: boolean;
  humanizeTick?: number;
  humanizeVelocity?: number;
}

let clipboardNotes: ClipboardNoteItem[] = [];

/** 读取当前钢琴窗音符剪贴板内容（只读快照）。 */
export function getClipboardNotes(): readonly ClipboardNoteItem[] {
  return clipboardNotes;
}

/** 将选中音符写入剪贴板，返回复制的音符数量。 */
export function copyNotesToClipboard(notes: readonly NoteDto[]): number {
  clipboardNotes = packNotesToClipboard(notes);
  if (clipboardNotes.length > 0) {
    daw.showToast(daw.t('piano.toastCopied', { count: clipboardNotes.length }), 'info');
  }
  return clipboardNotes.length;
}

/** 将指定片段在工程绝对 `splitTick` 处精确切割为左右两段，自动选中右侧新片段。 */
export async function splitClip(
  trackId: string,
  clipId: string,
  splitTick: number,
): Promise<boolean> {
  const tick = Math.round(splitTick);
  const res = await daw.runCommand<{ right_clip_id?: string }>('clip.split', {
    track_id: trackId,
    clip_id: clipId,
    split_tick: tick,
  });
  if (!res) return false;
  if (typeof res.right_clip_id === 'string') {
    daw.selectClip(trackId, res.right_clip_id);
  }
  daw.showToast(daw.t('timeline.toastClipSplit'), 'success');
  return true;
}

/** 在当前播放头位置切割选中片段（须严格落在片段起止区间内）。 */
export async function splitSelectedClipAtPlayhead(playheadTick: number): Promise<boolean> {
  const ctx = daw.selectedClipContext;
  if (!ctx) {
    daw.showToast(daw.t('timeline.toastSelectClipToSplit'), 'info');
    return false;
  }
  const tick = Math.round(playheadTick);
  const endTick = ctx.clip.start_tick + ctx.clip.duration_tick;
  if (tick <= ctx.clip.start_tick || tick >= endTick) {
    daw.showToast(daw.t('timeline.toastPlayheadOutsideClip'), 'info');
    return false;
  }
  return splitClip(ctx.track.id, ctx.clip.id, tick);
}

/** 在指定时间刻创建段落标记。 */
export async function createMarker(
  name: string,
  tick: number,
  color: MarkerColorTag = 'accent',
): Promise<boolean> {
  const trimmed = name.trim();
  if (!trimmed) return false;
  const res = await daw.runCommand('marker.create', {
    name: trimmed,
    tick: Math.max(0, Math.round(tick)),
    color,
  });
  return Boolean(res);
}

/** 更新段落标记名称、位置或语义色，支持手势合并单步撤销。 */
export async function updateMarker(
  markerId: string,
  patch: { name?: string; tick?: number; color?: MarkerColorTag },
  gestureId?: string,
): Promise<boolean> {
  const args: Record<string, unknown> = { marker_id: markerId };
  if (patch.name !== undefined) args.name = patch.name.trim();
  if (patch.tick !== undefined) args.tick = Math.max(0, Math.round(patch.tick));
  if (patch.color !== undefined) args.color = patch.color;
  const res = await daw.runCommand('marker.update', args, gestureId ? { gestureId } : undefined);
  return Boolean(res);
}

/** 删除指定段落标记。 */
export async function deleteMarker(markerId: string): Promise<boolean> {
  const res = await daw.runCommand('marker.delete', { marker_id: markerId });
  return Boolean(res);
}

/** 对选中音符或全片段执行网格量化、摇摆与确定性人性化（单步撤销）。 */
export async function quantizeClipNotes(
  trackId: string,
  clipId: string,
  opts: QuantizeOptions,
): Promise<number> {
  const args: Record<string, unknown> = {
    track_id: trackId,
    clip_id: clipId,
    grid_ticks: Math.max(1, Math.round(opts.gridTicks)),
    strength: opts.strength ?? 1.0,
    swing: opts.swing ?? 0.0,
    quantize_end: opts.quantizeEnd ?? false,
    humanize_tick: Math.max(0, Math.round(opts.humanizeTick ?? 0)),
    humanize_velocity: opts.humanizeVelocity ?? 0.0,
  };
  if (opts.noteIds && opts.noteIds.length > 0) {
    args.note_ids = opts.noteIds;
  }
  const res = await daw.runCommand<{ quantized_count?: number }>('note.quantize', args);
  if (!res) return 0;
  const count = res.quantized_count ?? 0;
  daw.showToast(daw.t('piano.toastQuantized', { count }), 'success');
  return count;
}

/** 通过 `transaction.batch` 单步撤销对多条音符执行半音或八度移调。 */
export async function transposeClipNotes(
  trackId: string,
  clipId: string,
  notes: readonly NoteDto[],
  semitones: number,
): Promise<boolean> {
  const updates = computeTransposedNotes(notes, semitones);
  if (updates.length === 0) return false;
  const commands = updates.map((item) => ({
    cmd: 'note.update',
    args: {
      track_id: trackId,
      clip_id: clipId,
      note_id: item.noteId,
      pitch: item.pitch,
    },
  }));
  const res = await daw.runCommand('transaction.batch', {
    label: `移调 ${semitones > 0 ? `+${semitones}` : semitones} 半音`,
    commands,
  });
  return Boolean(res);
}

/** 将剪贴板中的音符粘贴到当前片段的指定相对起音处（单步撤销）。 */
export async function pasteClipboardIntoClip(
  trackId: string,
  clipId: string,
  clipDurationTick: number,
  anchorRelTick: number,
): Promise<boolean> {
  if (clipboardNotes.length === 0) return false;
  const expanded = expandClipboardNotes(clipboardNotes, anchorRelTick, clipDurationTick);
  if (expanded.length === 0) return false;
  const res = await daw.runCommand<{ note_ids?: string[] }>('note.add', {
    track_id: trackId,
    clip_id: clipId,
    notes: expanded,
  });
  if (!res) return false;
  if (Array.isArray(res.note_ids)) {
    daw.selectedNoteIds = res.note_ids;
  }
  return true;
}

/** 在当前 MIDI 片段内紧随选中音符末尾重复粘贴一份（`Ctrl+D`，单步撤销）。 */
export async function duplicateSelectedNotes(): Promise<boolean> {
  const ctx = daw.selectedClipContext;
  if (!ctx || !isMidiClip(ctx.clip)) return false;
  const selectedSet = new Set(daw.selectedNoteIds);
  const picked = ctx.clip.notes.filter((n) => selectedSet.has(n.id));
  if (picked.length === 0) return false;
  const packed = packNotesToClipboard(picked);
  const anchor = computeDuplicateAnchor(picked);
  const expanded = expandClipboardNotes(packed, anchor, ctx.clip.duration_tick);
  if (expanded.length === 0) return false;
  const res = await daw.runCommand<{ note_ids?: string[] }>('note.add', {
    track_id: ctx.track.id,
    clip_id: ctx.clip.id,
    notes: expanded,
  });
  if (!res) return false;
  if (Array.isArray(res.note_ids)) {
    daw.selectedNoteIds = res.note_ids;
  }
  return true;
}

/** 重置后端与前端的主总线实时综合响度（Integrated LUFS）与频谱峰值保持帽。 */
export async function resetLoudnessMeter(): Promise<void> {
  telemetry.resetLoudnessLocal();
  await dawApi.resetLoudnessMeter().catch(() => {});
}
