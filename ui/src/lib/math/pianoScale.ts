// 钢琴卷帘音阶/调式映射、调内音吸附、多音符剪贴板相对偏移与移调纯函数（零 DOM/Svelte 依赖）。

import type { NoteDto } from '../bindings';
import { MIDI_MAX, MIDI_MIN } from './pianoRollMath';

export type ScaleId =
  | 'off'
  | 'major'
  | 'minor'
  | 'pentatonic_major'
  | 'pentatonic_minor'
  | 'dorian'
  | 'harmonic_minor'
  | 'blues';

export interface ScaleDefinition {
  id: ScaleId;
  intervals: readonly number[];
}

export const NOTE_ROOT_NAMES = [
  'C',
  'C#',
  'D',
  'D#',
  'E',
  'F',
  'F#',
  'G',
  'G#',
  'A',
  'A#',
  'B',
] as const;

export const SCALE_DEFINITIONS: readonly ScaleDefinition[] = [
  { id: 'off', intervals: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11] },
  { id: 'major', intervals: [0, 2, 4, 5, 7, 9, 11] },
  { id: 'minor', intervals: [0, 2, 3, 5, 7, 8, 10] },
  { id: 'pentatonic_major', intervals: [0, 2, 4, 7, 9] },
  { id: 'pentatonic_minor', intervals: [0, 3, 5, 7, 10] },
  { id: 'dorian', intervals: [0, 2, 3, 5, 7, 9, 10] },
  { id: 'harmonic_minor', intervals: [0, 2, 3, 5, 7, 8, 11] },
  { id: 'blues', intervals: [0, 3, 5, 6, 7, 10] },
];

export interface ClipboardNoteItem {
  pitch: number;
  offsetTick: number;
  durationTick: number;
  velocity: number;
}

/** 将 MIDI 音高归一化为 0..11 的半音音级。 */
export function pitchClass(pitch: number): number {
  const rounded = Math.round(Number.isFinite(pitch) ? pitch : 60);
  return ((rounded % 12) + 12) % 12;
}

/** 构造指定根音（0..11）与调式的调内音级集合。 */
export function buildScalePitchClasses(root: number, scaleId: ScaleId): Set<number> {
  const def = SCALE_DEFINITIONS.find((item) => item.id === scaleId) ?? SCALE_DEFINITIONS[0];
  const r = pitchClass(root);
  const set = new Set<number>();
  for (const iv of def.intervals) {
    set.add((r + iv) % 12);
  }
  return set;
}

/** 判断音高是否属于指定调式（`off` 恒返回 true）。 */
export function isPitchInScale(pitch: number, root: number, scaleId: ScaleId): boolean {
  if (scaleId === 'off') return true;
  return buildScalePitchClasses(root, scaleId).has(pitchClass(pitch));
}

/** 判断音高是否为指定调式的主音（根音）。 */
export function isScaleRoot(pitch: number, root: number, scaleId: ScaleId): boolean {
  if (scaleId === 'off') return false;
  return pitchClass(pitch) === pitchClass(root);
}

/** 将任意 MIDI 音高吸附至最近的调内音高（距离相等时优先向下取整，严格钳制在 0..127）。 */
export function snapPitchToScale(pitch: number, root: number, scaleId: ScaleId): number {
  const clamped = Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(pitch)));
  if (scaleId === 'off') return clamped;
  const classes = buildScalePitchClasses(root, scaleId);
  if (classes.has(pitchClass(clamped))) return clamped;

  for (let delta = 1; delta <= 12; delta += 1) {
    const down = clamped - delta;
    if (down >= MIDI_MIN && classes.has(pitchClass(down))) return down;
    const up = clamped + delta;
    if (up <= MIDI_MAX && classes.has(pitchClass(up))) return up;
  }
  return clamped;
}

/** 将选中的音符快照打包为以最早起音为原点的剪贴板条目。 */
export function packNotesToClipboard(notes: readonly NoteDto[]): ClipboardNoteItem[] {
  if (notes.length === 0) return [];
  let minStart = Infinity;
  for (const n of notes) {
    if (n.start_tick < minStart) minStart = n.start_tick;
  }
  const origin = Number.isFinite(minStart) ? minStart : 0;
  return notes
    .map((n) => ({
      pitch: Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(n.pitch))),
      offsetTick: Math.max(0, Math.round(n.start_tick - origin)),
      durationTick: Math.max(1, Math.round(n.duration_tick)),
      velocity: Math.max(0.01, Math.min(1, Number.isFinite(n.velocity) ? n.velocity : 0.8)),
    }))
    .sort((a, b) => a.offsetTick - b.offsetTick || a.pitch - b.pitch);
}

/** 将剪贴板条目展开到目标起音（片段内相对刻）并安全裁剪在片段时长内。 */
export function expandClipboardNotes(
  items: readonly ClipboardNoteItem[],
  anchorRelTick: number,
  clipDurationTick: number,
): Array<{ pitch: number; start: number; duration: number; velocity: number }> {
  const maxDur = Math.max(1, Math.round(clipDurationTick));
  const anchor = Math.max(0, Math.round(Number.isFinite(anchorRelTick) ? anchorRelTick : 0));
  const out: Array<{ pitch: number; start: number; duration: number; velocity: number }> = [];
  for (const item of items) {
    const start = anchor + item.offsetTick;
    if (start >= maxDur) continue;
    const duration = Math.max(1, Math.min(item.durationTick, maxDur - start));
    out.push({
      pitch: Math.max(MIDI_MIN, Math.min(MIDI_MAX, item.pitch)),
      start,
      duration,
      velocity: item.velocity,
    });
  }
  return out;
}

/** 计算选中音符在片段内执行 `Ctrl+D` 就地重复的目标相对起音（取选区最晚结束刻）。 */
export function computeDuplicateAnchor(notes: readonly NoteDto[]): number {
  let maxEnd = 0;
  for (const n of notes) {
    const end = Math.round(n.start_tick + n.duration_tick);
    if (end > maxEnd) maxEnd = end;
  }
  return maxEnd;
}

/** 计算一组音符批量移调后的目标音高（严格钳制 0..127，跳过未变化的项）。 */
export function computeTransposedNotes(
  notes: readonly NoteDto[],
  semitones: number,
): Array<{ noteId: string; pitch: number }> {
  const delta = Math.round(semitones);
  if (delta === 0) return [];
  const updates: Array<{ noteId: string; pitch: number }> = [];
  for (const n of notes) {
    const nextPitch = Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(n.pitch + delta)));
    if (nextPitch !== n.pitch) {
      updates.push({ noteId: n.id, pitch: nextPitch });
    }
  }
  return updates;
}
