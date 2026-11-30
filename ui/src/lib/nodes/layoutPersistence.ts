// 节点图纯视图布局（ui_layout.json）持久化调度器：
// 已保存工程优先读写 Tauri 边车文件 `ui_layout.json`，未保存工程与浏览器预览自动回退到 localStorage，
// 任何读写异常均静默降级，绝不中断编辑或产生未捕获 Promise 拒绝。

import { dawApi } from '../api';
import {
  createEmptyUiLayoutFile,
  parseUiLayoutFile,
  serializeUiLayoutFile,
  type UiLayoutFile,
} from './types';

/** 拖拽节点或平移缩放相机后的布局防抖保存间隔（毫秒）。 */
export const UI_LAYOUT_DEBOUNCE_MS = 300;

const STORAGE_PREFIX = 'aurtrack.v1.uiLayout.';
const UNSAVED_KEY = '__unsaved__';

interface PendingSaveEntry {
  projectDir: string | null;
  layoutFile: UiLayoutFile;
}

let saveTimer: ReturnType<typeof setTimeout> | null = null;
let pendingSave: PendingSaveEntry | null = null;

/** 计算指定工程目录对应的 localStorage 回退键名。 */
export function getUiLayoutStorageKey(projectDir: string | null): string {
  const normalized = projectDir && projectDir.trim().length > 0 ? projectDir : UNSAVED_KEY;
  return `${STORAGE_PREFIX}${normalized}`;
}

function readLocalLayout(projectDir: string | null): UiLayoutFile | null {
  if (typeof localStorage === 'undefined') return null;
  try {
    const raw = localStorage.getItem(getUiLayoutStorageKey(projectDir));
    if (!raw) return null;
    return parseUiLayoutFile(raw);
  } catch {
    return null;
  }
}

function writeLocalLayout(projectDir: string | null, serialized: string): void {
  if (typeof localStorage === 'undefined') return;
  try {
    localStorage.setItem(getUiLayoutStorageKey(projectDir), serialized);
  } catch {
    // 浏览器隐私模式或配额受限时静默忽略。
  }
}

async function persistNow(entry: PendingSaveEntry): Promise<void> {
  let serialized: string;
  try {
    serialized = serializeUiLayoutFile(entry.layoutFile);
  } catch {
    return;
  }

  // 同步镜像至 localStorage，确保未保存工程与浏览器预览模式均可恢复布局。
  writeLocalLayout(entry.projectDir, serialized);

  if (entry.projectDir) {
    try {
      await dawApi.saveUiLayout(serialized);
    } catch {
      // 布局边车文件写入失败不影响主工程文档与音频播放，绝不抛出未捕获异常。
    }
  }
}

/**
 * 加载节点图视图布局：
 * - `projectDir` 非空时优先读取 Tauri 工程目录下的 `ui_layout.json`；
 * - 若不存在、未保存工程或处于浏览器预览模式，则回退读取 `localStorage`；
 * - 全部缺失或损坏时返回空 v1 布局。
 */
export async function loadUiLayoutFile(projectDir: string | null): Promise<UiLayoutFile> {
  if (projectDir) {
    try {
      const raw = await dawApi.loadUiLayout();
      if (raw !== null && raw.trim().length > 0) {
        return parseUiLayoutFile(raw);
      }
    } catch {
      // IPC 读取失败时回退至本地缓存。
    }
  }

  return readLocalLayout(projectDir) ?? createEmptyUiLayoutFile();
}

/**
 * 预约 300ms 防抖保存当前视图布局（仅存节点坐标与相机状态，不污染命令撤销栈）。
 */
export function scheduleSave(projectDir: string | null, layoutFile: UiLayoutFile): void {
  pendingSave = { projectDir, layoutFile };
  if (saveTimer !== null) {
    clearTimeout(saveTimer);
  }
  saveTimer = setTimeout(() => {
    saveTimer = null;
    const next = pendingSave;
    pendingSave = null;
    if (next) {
      void persistNow(next);
    }
  }, UI_LAYOUT_DEBOUNCE_MS);
}

/** 立即冲刷尚未落盘的防抖保存任务（如切换工程前调用），绝不抛出异常。 */
export async function flushSave(): Promise<void> {
  if (saveTimer !== null) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  const next = pendingSave;
  pendingSave = null;
  if (next) {
    await persistNow(next);
  }
}

/** 取消尚未触发的防抖保存定时器并丢弃挂起快照。 */
export function clearTimer(): void {
  if (saveTimer !== null) {
    clearTimeout(saveTimer);
    saveTimer = null;
  }
  pendingSave = null;
}
