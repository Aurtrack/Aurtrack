import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../../api';
import {
  UI_LAYOUT_DEBOUNCE_MS,
  clearTimer,
  flushSave,
  getUiLayoutStorageKey,
  loadUiLayoutFile,
  scheduleSave,
} from '../layoutPersistence';
import { serializeUiLayoutFile, type UiLayoutFile } from '../types';

function createMemoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() { return map.size; },
    clear() { map.clear(); },
    getItem(key: string) { return map.get(key) ?? null; },
    key(index: number) { return [...map.keys()][index] ?? null; },
    removeItem(key: string) { map.delete(key); },
    setItem(key: string, value: string) { map.set(key, value); },
  };
}

describe('nodes/layoutPersistence 视图布局防抖持久化与回退', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('localStorage', createMemoryStorage());
  });

  afterEach(() => {
    clearTimer();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it('未保存工程（projectDir = null）直接读写 localStorage 回退键且不调用 Tauri 边车 IPC', async () => {
    const loadSpy = vi.spyOn(dawApi, 'loadUiLayout');
    const saveSpy = vi.spyOn(dawApi, 'saveUiLayout');

    const sample: UiLayoutFile = {
      version: 1,
      groups: { g1: { nodes: { n1: { x: 100, y: 200 } }, camera: { tx: 10, ty: 20, zoom: 1.2 } } },
    };

    scheduleSave(null, sample);
    expect(localStorage.getItem(getUiLayoutStorageKey(null))).toBeNull();

    await vi.advanceTimersByTimeAsync(UI_LAYOUT_DEBOUNCE_MS);
    expect(saveSpy).not.toHaveBeenCalled();
    expect(localStorage.getItem('aurtrack.v1.uiLayout.__unsaved__')).toBe(serializeUiLayoutFile(sample));

    const loaded = await loadUiLayoutFile(null);
    expect(loadSpy).not.toHaveBeenCalled();
    expect(loaded).toEqual(sample);
  });

  it('已保存工程优先读取 Tauri ui_layout.json，并在防抖窗口内合并高频写入', async () => {
    const fromDisk: UiLayoutFile = {
      version: 1,
      groups: { gDisk: { nodes: { a: { x: 12, y: 34 } } } },
    };
    const loadSpy = vi.spyOn(dawApi, 'loadUiLayout').mockResolvedValue(serializeUiLayoutFile(fromDisk));
    const saveSpy = vi.spyOn(dawApi, 'saveUiLayout').mockResolvedValue(undefined);

    const loaded = await loadUiLayoutFile('D:/proj-a');
    expect(loadSpy).toHaveBeenCalledTimes(1);
    expect(loaded).toEqual(fromDisk);

    const draft1: UiLayoutFile = { version: 1, groups: { g1: { nodes: { a: { x: 1, y: 2 } } } } };
    const draft2: UiLayoutFile = { version: 1, groups: { g1: { nodes: { a: { x: 88, y: 99 } } } } };

    scheduleSave('D:/proj-a', draft1);
    await vi.advanceTimersByTimeAsync(150);
    scheduleSave('D:/proj-a', draft2);
    await vi.advanceTimersByTimeAsync(200);
    expect(saveSpy).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(100);
    expect(saveSpy).toHaveBeenCalledTimes(1);
    expect(saveSpy).toHaveBeenCalledWith(serializeUiLayoutFile(draft2));
    expect(localStorage.getItem(getUiLayoutStorageKey('D:/proj-a'))).toBe(serializeUiLayoutFile(draft2));
  });

  it('flushSave 立即落盘且静默吸收 IPC 错误，clearTimer 正确取消挂起写入', async () => {
    const saveSpy = vi.spyOn(dawApi, 'saveUiLayout').mockRejectedValue(new Error('disk full'));
    const file: UiLayoutFile = { version: 1, groups: { g1: { nodes: { x: { x: 5, y: 6 } } } } };

    scheduleSave('D:/proj-err', file);
    await expect(flushSave()).resolves.toBeUndefined();
    expect(saveSpy).toHaveBeenCalledTimes(1);

    scheduleSave('D:/proj-err', file);
    clearTimer();
    await vi.advanceTimersByTimeAsync(UI_LAYOUT_DEBOUNCE_MS * 2);
    expect(saveSpy).toHaveBeenCalledTimes(1);
  });

  it('Tauri loadUiLayout 返回 null 或抛错时安全回退到 localStorage 缓存', async () => {
    const cached: UiLayoutFile = { version: 1, groups: { gCache: { nodes: { k: { x: 50, y: 60 } } } } };
    localStorage.setItem(getUiLayoutStorageKey('D:/proj-fb'), serializeUiLayoutFile(cached));

    vi.spyOn(dawApi, 'loadUiLayout').mockResolvedValueOnce(null);
    expect(await loadUiLayoutFile('D:/proj-fb')).toEqual(cached);

    vi.spyOn(dawApi, 'loadUiLayout').mockRejectedValueOnce(new Error('ipc offline'));
    expect(await loadUiLayoutFile('D:/proj-fb')).toEqual(cached);
  });
});
