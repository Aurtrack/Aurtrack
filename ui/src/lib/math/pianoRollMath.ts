// 钢琴卷帘坐标映射、音名格式化、音符命中测试与力度轨数学工具。

import type { NoteDto } from '../bindings';
import { PPQ, snapTick } from './timelineMath';

export const MIDI_MIN = 0;
export const MIDI_MAX = 127;
export const MIDI_COUNT = 128;

const NOTE_NAMES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'] as const;
const BLACK_KEY_PCS = new Set([1, 3, 6, 8, 10]);

export interface SnapOption {
  id: '1/4' | '1/8' | '1/16' | '1/32' | 'free';
  ticks: number;
}

/** 钢琴卷帘可选网格吸附档位（以 960 PPQ 精确整除）。 */
export const SNAP_OPTIONS: readonly SnapOption[] = [
  { id: '1/4', ticks: PPQ },
  { id: '1/8', ticks: PPQ / 2 },
  { id: '1/16', ticks: PPQ / 4 },
  { id: '1/32', ticks: PPQ / 8 },
  { id: 'free', ticks: 0 },
];

export interface PitchRange {
  minPitch: number;
  maxPitch: number;
}

export interface NoteHitResult {
  note: NoteDto;
  region: 'body' | 'resize-right';
}

/** 判断 MIDI 音高是否对应钢琴黑键。 */
export function isBlackKey(pitch: number): boolean {
  const normalized = ((Math.round(pitch) % 12) + 12) % 12;
  return BLACK_KEY_PCS.has(normalized);
}

/** 将 MIDI 音高（0..127）格式化为标准音名（C4 = 60，A4 = 69）。 */
export function midiToNoteName(pitch: number): string {
  const clamped = Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(pitch)));
  const pc = clamped % 12;
  const octave = Math.floor(clamped / 12) - 1;
  return `${NOTE_NAMES[pc]}${octave}`;
}

/**
 * MIDI 音高 → 卷帘画布 Y 像素坐标（高音在上，MIDI 127 位于顶部第 0 行）。
 */
export function pitchToY(pitch: number, rowHeight: number, scrollY = 0): number {
  const clamped = Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(pitch)));
  const rowIndex = MIDI_MAX - clamped;
  return rowIndex * rowHeight - scrollY;
}

/** 画布 Y 像素坐标 → 合法 MIDI 音高（0..127）。 */
export function yToPitch(y: number, rowHeight: number, scrollY = 0): number {
  const safeRow = Number.isFinite(rowHeight) && rowHeight > 0 ? rowHeight : 16;
  const rowIndex = Math.floor((y + scrollY) / safeRow);
  const pitch = MIDI_MAX - rowIndex;
  return Math.max(MIDI_MIN, Math.min(MIDI_MAX, pitch));
}

/** 计算当前垂直视口可见的 MIDI 音高闭区间 `[minPitch, maxPitch]`。 */
export function visiblePitchRange(
  scrollY: number,
  viewportHeight: number,
  rowHeight: number,
): PitchRange {
  const safeRow = Number.isFinite(rowHeight) && rowHeight > 0 ? rowHeight : 16;
  const topRow = Math.max(0, Math.floor(scrollY / safeRow));
  const bottomRow = Math.min(MIDI_MAX, Math.ceil((scrollY + viewportHeight) / safeRow));
  return {
    minPitch: Math.max(MIDI_MIN, MIDI_MAX - bottomRow),
    maxPitch: Math.min(MIDI_MAX, MIDI_MAX - topRow),
  };
}

/** 对齐音符起止音乐刻（支持自由模式）。 */
export function snapNoteTick(tick: number, snapTicks: number): number {
  return snapTick(tick, snapTicks);
}

/**
 * 对片段内音符执行命中测试，区分音符主体拖拽与右边缘时值调节。
 */
export function hitTestNote(
  notes: readonly NoteDto[],
  pointerX: number,
  pointerY: number,
  pxPerTick: number,
  rowHeight: number,
  scrollX: number,
  scrollY: number,
  resizeHandlePx = 7,
): NoteHitResult | null {
  for (let i = notes.length - 1; i >= 0; i -= 1) {
    const note = notes[i];
    const left = note.start_tick * pxPerTick - scrollX;
    const width = Math.max(6, note.duration_tick * pxPerTick);
    const top = pitchToY(note.pitch, rowHeight, scrollY);
    const bottom = top + rowHeight;
    if (pointerX >= left && pointerX <= left + width && pointerY >= top && pointerY <= bottom) {
      const handle = Math.min(resizeHandlePx, Math.max(3, width * 0.35));
      const region = pointerX >= left + width - handle ? 'resize-right' : 'body';
      return { note, region };
    }
  }
  return null;
}

/** 力度值（0..1）→ 力度轨像素 Y 坐标（1.0 在顶部，0.0 在底部）。 */
export function velocityToY(velocity: number, laneHeight: number, padding = 4): number {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(velocity) ? velocity : 0.8));
  const usable = Math.max(1, laneHeight - padding * 2);
  return padding + (1 - clamped) * usable;
}

/** 力度轨像素 Y 坐标 → 合法力度值（`0.05..1.0`，避免误拖出完全无声的 0 力度音符）。 */
export function yToVelocity(y: number, laneHeight: number, padding = 4): number {
  const usable = Math.max(1, laneHeight - padding * 2);
  const ratio = 1 - (y - padding) / usable;
  return Math.max(0.05, Math.min(1, Number.isFinite(ratio) ? ratio : 0.8));
}
