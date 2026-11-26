// 电脑 QWERTY 键盘映射为实时 MIDI 钢琴试听，带按键重复抑制与输入框焦点保护。

export const MIN_KEYBOARD_OCTAVE = 1;
export const MAX_KEYBOARD_OCTAVE = 7;
export const DEFAULT_KEYBOARD_OCTAVE = 4;

/**
 * 使用物理键码 `KeyboardEvent.code` 映射半音偏移（0 = 当前八度的 C），
 * 下排 Z-M（白键）+ S/D/G/H/J（黑键）覆盖当前八度，上排 Q-U + 2/3/5/6/7 覆盖高八度。
 */
export const QWERTY_SEMITONE_MAP: Readonly<Record<string, number>> = {
  // 下排：当前八度 C..B
  KeyZ: 0,
  KeyS: 1,
  KeyX: 2,
  KeyD: 3,
  KeyC: 4,
  KeyV: 5,
  KeyG: 6,
  KeyB: 7,
  KeyH: 8,
  KeyN: 9,
  KeyJ: 10,
  KeyM: 11,
  // 上排：高八度 C..B
  KeyQ: 12,
  Digit2: 13,
  KeyW: 14,
  Digit3: 15,
  KeyE: 16,
  KeyR: 17,
  Digit5: 18,
  KeyT: 19,
  Digit6: 20,
  KeyY: 21,
  Digit7: 22,
  KeyU: 23,
};

/** 钳制八度范围至 `[1, 7]`，防止生成越界 MIDI 音高。 */
export function clampOctave(octave: number): number {
  if (!Number.isFinite(octave)) {
    return DEFAULT_KEYBOARD_OCTAVE;
  }
  return Math.max(MIN_KEYBOARD_OCTAVE, Math.min(MAX_KEYBOARD_OCTAVE, Math.round(octave)));
}

/** 将键盘物理键码与基础八度转换为 MIDI 音高（0..127）；非琴键返回 `null`。 */
export function codeToMidiPitch(code: string, baseOctave: number): number | null {
  const semitone = QWERTY_SEMITONE_MAP[code];
  if (semitone === undefined) {
    return null;
  }
  const safeOctave = clampOctave(baseOctave);
  // MIDI 规范中 C4 = 60，即 (octave + 1) * 12。
  const pitch = (safeOctave + 1) * 12 + semitone;
  if (pitch < 0 || pitch > 127) {
    return null;
  }
  return pitch;
}

/**
 * 判断事件目标是否为文本输入/选择类表单控件，防止打字时误触发走带快捷键或键盘琴声。
 */
export function isEditableElement(target: unknown): boolean {
  if (!target || typeof target !== 'object') {
    return false;
  }
  const el = target as { tagName?: string; isContentEditable?: boolean };
  if (el.isContentEditable) {
    return true;
  }
  const tag = (el.tagName ?? '').toUpperCase();
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
}

export interface KeyboardPianoCallbacks {
  onNoteOn: (pitch: number) => void;
  onNoteOff: (pitch: number) => void;
}

/**
 * 管理按键按下状态：自动屏蔽操作系统长按重复触发，并在切八度或失焦时干净释放全部挂起音符。
 */
export class KeyboardPianoController {
  private readonly activeCodeToPitch = new Map<string, number>();
  private readonly callbacks: KeyboardPianoCallbacks;

  constructor(callbacks: KeyboardPianoCallbacks) {
    this.callbacks = callbacks;
  }

  /** 处理物理键按下；若该键已在发声或非琴键则返回 `false`。 */
  handleKeyDown(code: string, baseOctave: number, repeat = false): boolean {
    if (repeat || this.activeCodeToPitch.has(code)) {
      return false;
    }
    const pitch = codeToMidiPitch(code, baseOctave);
    if (pitch === null) {
      return false;
    }
    this.activeCodeToPitch.set(code, pitch);
    this.callbacks.onNoteOn(pitch);
    return true;
  }

  /** 处理物理键抬起，按按下当时记录的精确音高释放（即使期间切换过八度也不粘滞）。 */
  handleKeyUp(code: string): boolean {
    const pitch = this.activeCodeToPitch.get(code);
    if (pitch === undefined) {
      return false;
    }
    this.activeCodeToPitch.delete(code);
    this.callbacks.onNoteOff(pitch);
    return true;
  }

  /** 释放当前全部按住的音符（用于失焦、切轨或关闭键盘弹奏开关）。 */
  releaseAll(): void {
    for (const pitch of this.activeCodeToPitch.values()) {
      this.callbacks.onNoteOff(pitch);
    }
    this.activeCodeToPitch.clear();
  }

  /** 返回当前发声中的音高列表（便于测试与界面高亮）。 */
  activePitches(): number[] {
    return [...this.activeCodeToPitch.values()];
  }
}
