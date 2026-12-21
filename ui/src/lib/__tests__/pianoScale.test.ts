import { describe, expect, it } from 'vitest';
import type { NoteDto } from '../bindings';
import {
  buildScalePitchClasses,
  computeDuplicateAnchor,
  computeTransposedNotes,
  expandClipboardNotes,
  isPitchInScale,
  isScaleRoot,
  packNotesToClipboard,
  snapPitchToScale,
} from '../math/pianoScale';

const sampleNotes: NoteDto[] = [
  { id: 'n2', pitch: 64, start_tick: 480, duration_tick: 480, velocity: 0.75 },
  { id: 'n1', pitch: 60, start_tick: 240, duration_tick: 240, velocity: 0.9 },
];

describe('pianoScale 纯数学与剪贴板工具', () => {
  it('正确计算大调、自然小调与五声音阶成员及主音', () => {
    const cMajor = buildScalePitchClasses(0, 'major');
    expect([...cMajor].sort((a, b) => a - b)).toEqual([0, 2, 4, 5, 7, 9, 11]);
    expect(isPitchInScale(60, 0, 'major')).toBe(true);
    expect(isPitchInScale(61, 0, 'major')).toBe(false);
    expect(isScaleRoot(72, 0, 'major')).toBe(true);
    expect(isScaleRoot(74, 0, 'major')).toBe(false);

    // D 自然小调含 Bb (10)，不含 B (11)
    expect(isPitchInScale(70, 2, 'minor')).toBe(true);
    expect(isPitchInScale(71, 2, 'minor')).toBe(false);
    expect(isPitchInScale(61, 0, 'off')).toBe(true);
    expect(isScaleRoot(60, 0, 'off')).toBe(false);
  });

  it('吸附调内音高并在边界安全钳制', () => {
    // C 大调下 C#(61) 距 C(60) 与 D(62) 等距，优先向下吸附至 C(60)
    expect(snapPitchToScale(61, 0, 'major')).toBe(60);
    expect(snapPitchToScale(60, 0, 'major')).toBe(60);
    expect(snapPitchToScale(140, 0, 'major')).toBe(127);
    expect(snapPitchToScale(-5, 0, 'major')).toBe(0);
  });

  it('打包剪贴板、按播放头展开并裁剪超界时值', () => {
    const packed = packNotesToClipboard(sampleNotes);
    expect(packed).toHaveLength(2);
    expect(packed[0]).toMatchObject({ pitch: 60, offsetTick: 0, durationTick: 240 });
    expect(packed[1]).toMatchObject({ pitch: 64, offsetTick: 240, durationTick: 480 });

    const anchor = computeDuplicateAnchor(sampleNotes);
    expect(anchor).toBe(960);

    // 粘贴到 960，片段总长 1440：第二音符从 1200 开始，时值被裁剪为 240
    const expanded = expandClipboardNotes(packed, anchor, 1440);
    expect(expanded).toEqual([
      { pitch: 60, start: 960, duration: 240, velocity: 0.9 },
      { pitch: 64, start: 1200, duration: 240, velocity: 0.75 },
    ]);
  });

  it('批量半音与八度移调安全钳制在 0..127', () => {
    const upOctave = computeTransposedNotes(sampleNotes, 12);
    expect(upOctave).toEqual([
      { noteId: 'n2', pitch: 76 },
      { noteId: 'n1', pitch: 72 },
    ]);
    const clamped = computeTransposedNotes(
      [{ id: 'top', pitch: 126, start_tick: 0, duration_tick: 240, velocity: 0.8 }],
      12,
    );
    expect(clamped).toEqual([{ noteId: 'top', pitch: 127 }]);
    expect(computeTransposedNotes(sampleNotes, 0)).toEqual([]);
  });
});
