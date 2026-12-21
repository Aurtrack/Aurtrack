// 全局无冲突快捷键与电脑键盘弹奏路由器。

import {
  KeyboardPianoController,
  clampOctave,
  isEditableElement,
} from './math/keyboardPiano';

export interface ShortcutHost {
  isKeyboardPianoEnabled: () => boolean;
  getPianoOctave: () => number;
  setPianoOctave: (octave: number) => void;
  togglePlayback: () => void | Promise<unknown>;
  undo: () => void | Promise<unknown>;
  redo: () => void | Promise<unknown>;
  saveProject: () => void | Promise<unknown>;
  toggleLoop: () => void | Promise<unknown>;
  deleteSelection: () => void | Promise<unknown>;
  auditionSelectedTrack: (pitch: number, on: boolean) => void | Promise<unknown>;
  togglePalette?: () => void | Promise<unknown>;
}

/** 快捷键回调接口兼容别名。 */
export type ShortcutHandlers = ShortcutHost;

/**
 * 挂载窗口级键盘事件监听，返回清理函数。
 * 所有快捷键均自动避开文本框与下拉框输入焦点，并防止电脑键盘弹奏与快捷键冲突。
 */
export function attachGlobalShortcuts(host: ShortcutHost): () => void {
  const piano = new KeyboardPianoController({
    onNoteOn: (pitch) => {
      void host.auditionSelectedTrack(pitch, true);
    },
    onNoteOff: (pitch) => {
      void host.auditionSelectedTrack(pitch, false);
    },
  });

  const onKeyDown = (event: KeyboardEvent): void => {
    if (event.defaultPrevented) {
      return;
    }

    const mod = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();

    // Ctrl/Cmd+K 命令面板快捷键优先于输入框焦点保护，确保随时可呼出或关闭。
    if (mod && !event.altKey && key === 'k' && host.togglePalette) {
      event.preventDefault();
      if (!event.repeat) {
        void host.togglePalette();
      }
      return;
    }

    if (isEditableElement(event.target)) {
      return;
    }

    if (mod && key === 'z' && !event.shiftKey) {
      event.preventDefault();
      void host.undo();
      return;
    }
    if ((mod && key === 'z' && event.shiftKey) || (mod && key === 'y')) {
      event.preventDefault();
      void host.redo();
      return;
    }
    if (mod && key === 's') {
      event.preventDefault();
      void host.saveProject();
      return;
    }

    // 存在修饰键时不再进入单键快捷键或键盘弹奏，避免拦截系统组合键。
    if (mod || event.altKey) {
      return;
    }

    if (event.code === 'Space') {
      event.preventDefault();
      if (!event.repeat) {
        void host.togglePlayback();
      }
      return;
    }

    if (event.code === 'Delete' || event.code === 'Backspace') {
      event.preventDefault();
      if (!event.repeat) {
        void host.deleteSelection();
      }
      return;
    }

    if (event.code === 'KeyL' && !event.repeat) {
      event.preventDefault();
      void host.toggleLoop();
      return;
    }

    if (!host.isKeyboardPianoEnabled()) {
      return;
    }

    if (event.code === 'BracketLeft' && !event.repeat) {
      event.preventDefault();
      piano.releaseAll();
      host.setPianoOctave(clampOctave(host.getPianoOctave() - 1));
      return;
    }
    if (event.code === 'BracketRight' && !event.repeat) {
      event.preventDefault();
      piano.releaseAll();
      host.setPianoOctave(clampOctave(host.getPianoOctave() + 1));
      return;
    }

    if (piano.handleKeyDown(event.code, host.getPianoOctave(), event.repeat)) {
      event.preventDefault();
    }
  };

  const onKeyUp = (event: KeyboardEvent): void => {
    if (piano.handleKeyUp(event.code)) {
      event.preventDefault();
    }
  };

  const onBlur = (): void => {
    piano.releaseAll();
  };

  window.addEventListener('keydown', onKeyDown);
  window.addEventListener('keyup', onKeyUp);
  window.addEventListener('blur', onBlur);

  return () => {
    piano.releaseAll();
    window.removeEventListener('keydown', onKeyDown);
    window.removeEventListener('keyup', onKeyUp);
    window.removeEventListener('blur', onBlur);
  };
}
