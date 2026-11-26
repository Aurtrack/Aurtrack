import { describe, expect, it } from 'vitest';
import type { NoteDto } from '../bindings';
import {
  MIDI_MAX,
  MIDI_MIN,
  SNAP_OPTIONS,
  hitTestNote,
  isBlackKey,
  midiToNoteName,
  pitchToY,
  snapNoteTick,
  velocityToY,
  visiblePitchRange,
  yToPitch,
  yToVelocity,
} from '../math/pianoRollMath';

function makeNote(id: string, pitch: number, start: number, duration: number): NoteDto {
  return { id, pitch, start_tick: start, duration_tick: duration, velocity: 0.8 };
}

describe('pianoRollMath', () => {
  it('MIDI 音高与 Y 坐标双向映射准确并钳制边界', () => {
    const rowH = 16;
    const scrollY = 320;
    const y60 = pitchToY(60, rowH, scrollY);
    expect(yToPitch(y60 + 2, rowH, scrollY)).toBe(60);
    expect(yToPitch(-9999, rowH, 0)).toBe(MIDI_MAX);
    expect(yToPitch(99999, rowH, 0)).toBe(MIDI_MIN);
  });

  it('音名格式化与黑键判断覆盖完整八度', () => {
    expect(midiToNoteName(60)).toBe('C4');
    expect(midiToNoteName(69)).toBe('A4');
    expect(midiToNoteName(54)).toBe('F#3');
    expect(midiToNoteName(0)).toBe('C-1');
    expect(midiToNoteName(127)).toBe('G9');

    // C4..B4 黑键应精确为 C#, D#, F#, G#, A#
    const blacks = Array.from({ length: 12 }, (_, i) => isBlackKey(60 + i));
    expect(blacks).toEqual([
      false, true, false, true, false, false, true, false, true, false, true, false,
    ]);
  });

  it('垂直视口音高裁剪范围正确', () => {
    const range = visiblePitchRange(16 * 10, 16 * 12, 16);
    expect(range.maxPitch).toBe(117);
    expect(range.minPitch).toBe(105);
  });

  it('音符命中测试区分主体拖拽与右边缘时值调节', () => {
    const notes = [makeNote('n1', 60, 0, 960)];
    const rowH = 16;
    const pxPerTick = 0.1; // 宽 96px
    const y = pitchToY(60, rowH, 0) + 4;

    const bodyHit = hitTestNote(notes, 30, y, pxPerTick, rowH, 0, 0);
    expect(bodyHit?.note.id).toBe('n1');
    expect(bodyHit?.region).toBe('body');

    const resizeHit = hitTestNote(notes, 94, y, pxPerTick, rowH, 0, 0);
    expect(resizeHit?.region).toBe('resize-right');

    expect(hitTestNote(notes, 30, y + rowH * 2, pxPerTick, rowH, 0, 0)).toBeNull();
  });

  it('网格吸附与力度轨 Y 映射正确', () => {
    expect(SNAP_OPTIONS.map((o) => o.id)).toEqual(['1/4', '1/8', '1/16', '1/32', 'free']);
    expect(snapNoteTick(250, 240)).toBe(240);
    expect(snapNoteTick(250, 0)).toBe(250);

    const laneH = 60;
    const yHigh = velocityToY(1, laneH, 6);
    const yLow = velocityToY(0.2, laneH, 6);
    expect(yHigh).toBeLessThan(yLow);
    expect(yToVelocity(yHigh, laneH, 6)).toBeCloseTo(1, 3);
    expect(yToVelocity(yLow, laneH, 6)).toBeCloseTo(0.2, 3);
    expect(yToVelocity(999, laneH, 6)).toBeGreaterThanOrEqual(0.05);
  });
});
