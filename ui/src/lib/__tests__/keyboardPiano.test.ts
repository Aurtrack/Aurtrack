import { describe, expect, it, vi } from 'vitest';
import {
  KeyboardPianoController,
  MAX_KEYBOARD_OCTAVE,
  MIN_KEYBOARD_OCTAVE,
  clampOctave,
  codeToMidiPitch,
  isEditableElement,
} from '../math/keyboardPiano';

describe('keyboardPiano', () => {
  it('正确映射上下两排白键与黑键到标准 MIDI 音高', () => {
    // 默认第 4 八度：Z = C4 (60)，S = C#4 (61)，M = B4 (71)，Q = C5 (72)，Digit2 = C#5 (73)，U = B5 (83)
    expect(codeToMidiPitch('KeyZ', 4)).toBe(60);
    expect(codeToMidiPitch('KeyS', 4)).toBe(61);
    expect(codeToMidiPitch('KeyM', 4)).toBe(71);
    expect(codeToMidiPitch('KeyQ', 4)).toBe(72);
    expect(codeToMidiPitch('Digit2', 4)).toBe(73);
    expect(codeToMidiPitch('KeyU', 4)).toBe(83);
    expect(codeToMidiPitch('KeyA', 4)).toBeNull();
  });

  it('八度钳制在合法安全区间内', () => {
    expect(clampOctave(-3)).toBe(MIN_KEYBOARD_OCTAVE);
    expect(clampOctave(99)).toBe(MAX_KEYBOARD_OCTAVE);
    expect(clampOctave(Number.NaN)).toBe(4);
  });

  it('抑制长按重复触发，并在切八度后仍按原按下音高干净释音', () => {
    const onNoteOn = vi.fn();
    const onNoteOff = vi.fn();
    const ctrl = new KeyboardPianoController({ onNoteOn, onNoteOff });

    expect(ctrl.handleKeyDown('KeyZ', 4, false)).toBe(true);
    // 操作系统长按 repeat 或重复按下同一键均被屏蔽。
    expect(ctrl.handleKeyDown('KeyZ', 4, true)).toBe(false);
    expect(ctrl.handleKeyDown('KeyZ', 4, false)).toBe(false);
    expect(onNoteOn).toHaveBeenCalledTimes(1);
    expect(onNoteOn).toHaveBeenCalledWith(60);

    // 即使抬起前八度已变为 5，也必须释放原先触发的 60，杜绝粘键。
    expect(ctrl.handleKeyUp('KeyZ')).toBe(true);
    expect(onNoteOff).toHaveBeenCalledWith(60);
    expect(ctrl.activePitches()).toEqual([]);
  });

  it('releaseAll 一次释放全部挂起音符', () => {
    const onNoteOn = vi.fn();
    const onNoteOff = vi.fn();
    const ctrl = new KeyboardPianoController({ onNoteOn, onNoteOff });

    ctrl.handleKeyDown('KeyZ', 4, false);
    ctrl.handleKeyDown('KeyC', 4, false);
    ctrl.handleKeyDown('KeyB', 4, false);
    expect(ctrl.activePitches()).toEqual([60, 64, 67]);

    ctrl.releaseAll();
    expect(onNoteOff).toHaveBeenCalledTimes(3);
    expect(ctrl.activePitches()).toEqual([]);
  });

  it('输入焦点守卫准确识别文本输入与可编辑节点', () => {
    expect(isEditableElement({ tagName: 'INPUT' })).toBe(true);
    expect(isEditableElement({ tagName: 'textarea' })).toBe(true);
    expect(isEditableElement({ tagName: 'SELECT' })).toBe(true);
    expect(isEditableElement({ tagName: 'DIV', isContentEditable: true })).toBe(true);
    expect(isEditableElement({ tagName: 'CANVAS' })).toBe(false);
    expect(isEditableElement(null)).toBe(false);
  });
});
