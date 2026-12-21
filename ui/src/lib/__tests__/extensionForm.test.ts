import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  buildDefaultExtensionParams,
  sanitizeExtensionParams,
} from '../../components/ExtensionParamForm.svelte';
import type { ExtensionParamSpec } from '../api';
import { attachGlobalShortcuts } from '../shortcuts';

const SAMPLE_SPECS: ExtensionParamSpec[] = [
  {
    key: 'velocity',
    label: '演奏力度',
    description: '0.1..=1.0',
    kind: { type: 'number', min: 0.1, max: 1.0, step: 0.05, default: 0.78 },
  },
  {
    key: 'beats',
    label: '每和弦拍数',
    description: '1..=8',
    kind: { type: 'integer', min: 1, max: 8, default: 4 },
  },
  {
    key: 'include_reverb',
    label: '包含混响',
    description: '',
    kind: { type: 'boolean', default: true },
  },
  {
    key: 'prefix',
    label: '前缀',
    description: '',
    kind: { type: 'string', default: 'Master' },
  },
  {
    key: 'style',
    label: '风格',
    description: '',
    kind: { type: 'enum', options: ['clean', 'warm', 'punchy'], default: 'clean' },
  },
];

describe('ExtensionParamForm 参数默认与校验纯函数', () => {
  it('按五种参数规范生成强类型默认值，并在枚举默认越界时回退到首项', () => {
    expect(buildDefaultExtensionParams(SAMPLE_SPECS)).toEqual({
      velocity: 0.78,
      beats: 4,
      include_reverb: true,
      prefix: 'Master',
      style: 'clean',
    });

    const badEnum: ExtensionParamSpec[] = [
      {
        key: 'mode',
        label: '模式',
        description: '',
        kind: { type: 'enum', options: ['major', 'minor'], default: 'unknown' },
      },
    ];
    expect(buildDefaultExtensionParams(badEnum)).toEqual({ mode: 'major' });
  });

  it('sanitizeExtensionParams 对浮点/整数钳制、非法数值回退、整数取整与枚举白名单校验生效', () => {
    const cleaned = sanitizeExtensionParams(SAMPLE_SPECS, {
      velocity: 2.5,
      beats: 3.6,
      include_reverb: false,
      prefix: 'Stem',
      style: 'invalid-style',
    });
    expect(cleaned).toEqual({
      velocity: 1.0,
      beats: 4,
      include_reverb: false,
      prefix: 'Stem',
      style: 'clean',
    });

    const nanFallback = sanitizeExtensionParams(SAMPLE_SPECS, {
      velocity: Number.NaN,
      beats: -5,
      include_reverb: 1,
      prefix: 42,
      style: 'warm',
    });
    expect(nanFallback).toEqual({
      velocity: 0.78,
      beats: 1,
      include_reverb: true,
      prefix: '42',
      style: 'warm',
    });
  });
});

describe('shortcuts Ctrl/Cmd+K 命令面板全局热键', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('即使焦点位于文本输入框也响应 Ctrl/Cmd+K，同时忽略 repeat 与 Alt 组合', () => {
    const listeners = new Map<string, (ev: KeyboardEvent) => void>();
    vi.stubGlobal('window', {
      addEventListener: (type: string, fn: (ev: KeyboardEvent) => void) => {
        listeners.set(type, fn);
      },
      removeEventListener: (type: string) => {
        listeners.delete(type);
      },
    });

    const togglePalette = vi.fn();
    const saveProject = vi.fn();
    const detach = attachGlobalShortcuts({
      isKeyboardPianoEnabled: () => false,
      getPianoOctave: () => 4,
      setPianoOctave: vi.fn(),
      togglePlayback: vi.fn(),
      undo: vi.fn(),
      redo: vi.fn(),
      saveProject,
      toggleLoop: vi.fn(),
      deleteSelection: vi.fn(),
      auditionSelectedTrack: vi.fn(),
      togglePalette,
    });

    const onKeyDown = listeners.get('keydown');
    expect(onKeyDown).toBeTypeOf('function');

    const mkEvent = (patch: Partial<KeyboardEvent>): KeyboardEvent =>
      ({
        defaultPrevented: false,
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        shiftKey: false,
        repeat: false,
        key: '',
        code: '',
        target: { tagName: 'INPUT' },
        preventDefault: vi.fn(),
        ...patch,
      }) as unknown as KeyboardEvent;

    // 输入框焦点内按下 Ctrl+K 仍触发命令面板切换。
    const evCtrlK = mkEvent({ ctrlKey: true, key: 'k' });
    onKeyDown?.(evCtrlK);
    expect(togglePalette).toHaveBeenCalledTimes(1);
    expect(evCtrlK.preventDefault).toHaveBeenCalledTimes(1);

    // macOS Cmd+K 同样生效。
    onKeyDown?.(mkEvent({ metaKey: true, key: 'K' }));
    expect(togglePalette).toHaveBeenCalledTimes(2);

    // 长按重复不反复开关面板；Alt 组合不拦截。
    onKeyDown?.(mkEvent({ ctrlKey: true, key: 'k', repeat: true }));
    onKeyDown?.(mkEvent({ ctrlKey: true, altKey: true, key: 'k' }));
    expect(togglePalette).toHaveBeenCalledTimes(2);

    // 普通快捷键（如 Ctrl+S）在输入框焦点内仍受保护。
    onKeyDown?.(mkEvent({ ctrlKey: true, key: 's' }));
    expect(saveProject).not.toHaveBeenCalled();

    detach();
    expect(listeners.size).toBe(0);
  });
});
