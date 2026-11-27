// 时间线数学与视口裁剪工具（纯函数，960 PPQ 音乐刻为唯一编排时间基准）。

import type { ClipDto } from '../bindings';

/** Aurtrack 引擎全局约定的每四分音符音乐刻数（PPQ）。 */
export const PPQ = 960;

/** 波形多级 Mipmap 每桶采样帧数（与 aurtrack-media DEFAULT_PEAK_BUCKETS 对齐）。 */
export const WAVEFORM_MIPMAP_LEVELS = [64, 256, 1024, 4096] as const;

export interface TickRange {
  startTick: number;
  endTick: number;
}

export interface TrackRange {
  startIndex: number;
  endIndex: number;
}

export interface ClipHitResult {
  clip: ClipDto;
  region: 'body' | 'resize-right';
}

/** 计算给定拍号下每拍的音乐刻数。 */
export function ticksPerBeat(timeSigDen: number): number {
  const safeDen = Number.isFinite(timeSigDen) && timeSigDen > 0 ? timeSigDen : 4;
  return Math.max(1, Math.round((PPQ * 4) / safeDen));
}

/** 计算给定拍号下每小节的音乐刻数。 */
export function ticksPerBar(timeSigNum: number, timeSigDen: number): number {
  const safeNum = Number.isFinite(timeSigNum) && timeSigNum > 0 ? timeSigNum : 4;
  return Math.max(1, Math.round(ticksPerBeat(timeSigDen) * safeNum));
}

/** 音乐刻 → 时间线画布 X 像素坐标。 */
export function tickToX(tick: number, pxPerTick: number, scrollX = 0): number {
  const safeTick = Number.isFinite(tick) ? tick : 0;
  const safeScale = Number.isFinite(pxPerTick) && pxPerTick > 0 ? pxPerTick : 0.05;
  const safeScroll = Number.isFinite(scrollX) ? scrollX : 0;
  return safeTick * safeScale - safeScroll;
}

/** 时间线画布 X 像素坐标 → 非负整音乐刻。 */
export function xToTick(x: number, pxPerTick: number, scrollX = 0): number {
  const safeX = Number.isFinite(x) ? x : 0;
  const safeScale = Number.isFinite(pxPerTick) && pxPerTick > 0 ? pxPerTick : 0.05;
  const safeScroll = Number.isFinite(scrollX) ? scrollX : 0;
  return Math.max(0, Math.round((safeX + safeScroll) / safeScale));
}

/** 按 1-based 小节:拍:刻 格式输出等宽时间显示（例如 `001:1:000`）。 */
export function formatBarBeatTick(tick: number, timeSigNum = 4, timeSigDen = 4): string {
  const clamped = Math.max(0, Math.round(Number.isFinite(tick) ? tick : 0));
  const barTicks = ticksPerBar(timeSigNum, timeSigDen);
  const beatTicks = ticksPerBeat(timeSigDen);
  const bar = Math.floor(clamped / barTicks) + 1;
  const remAfterBar = clamped % barTicks;
  const beat = Math.floor(remAfterBar / beatTicks) + 1;
  const subTick = remAfterBar % beatTicks;
  return `${String(bar).padStart(3, '0')}:${beat}:${String(subTick).padStart(3, '0')}`;
}

/** 将音乐刻换算为精确音频帧（与 aurtrack-core Tick::to_frame 保持同公式）。 */
export function tickToFrame(tick: number, tempoBpm: number, sampleRate: number): number {
  const safeTick = Number.isFinite(tick) ? tick : 0;
  const safeTempo = Number.isFinite(tempoBpm) && tempoBpm > 0 ? tempoBpm : 120;
  const safeRate = Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48_000;
  const framesPerTick = (60 * safeRate) / (safeTempo * PPQ);
  return Math.round(safeTick * framesPerTick);
}

/** 将精确音频帧反算为最近音乐刻（与 aurtrack-core Tick::from_frame 保持同公式）。 */
export function frameToTick(frame: number, tempoBpm: number, sampleRate: number): number {
  const safeFrame = Number.isFinite(frame) ? frame : 0;
  const safeTempo = Number.isFinite(tempoBpm) && tempoBpm > 0 ? tempoBpm : 120;
  const safeRate = Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48_000;
  const ticksPerFrame = (safeTempo * PPQ) / (60 * safeRate);
  return Math.max(0, Math.round(safeFrame * ticksPerFrame));
}

/** 将音频帧格式化为 `MM:SS.mmm` 时间码，仅用于 UI 走带展示。 */
export function formatTimecode(frame: number, sampleRate: number): string {
  const safeFrame = Math.max(0, Number.isFinite(frame) ? frame : 0);
  const safeRate = Number.isFinite(sampleRate) && sampleRate > 0 ? sampleRate : 48_000;
  const totalMs = Math.floor((safeFrame / safeRate) * 1000);
  const minutes = Math.floor(totalMs / 60_000);
  const seconds = Math.floor((totalMs % 60_000) / 1000);
  const millis = totalMs % 1000;
  return `${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}.${String(millis).padStart(3, '0')}`;
}

/** 计算当前水平视口覆盖的音乐刻裁剪区间，避免渲染视口外大量图元。 */
export function visibleTickRange(
  scrollX: number,
  viewportWidth: number,
  pxPerTick: number,
  overscanPx = 48,
): TickRange {
  const safeWidth = Math.max(0, Number.isFinite(viewportWidth) ? viewportWidth : 0);
  const startTick = xToTick(-overscanPx, pxPerTick, scrollX);
  const endTick = xToTick(safeWidth + overscanPx, pxPerTick, scrollX);
  return { startTick, endTick: Math.max(startTick, endTick) };
}

/** 计算当前垂直视口可见轨道索引半开区间 `[startIndex, endIndex)`。 */
export function visibleTrackRange(
  scrollY: number,
  viewportHeight: number,
  rowHeight: number,
  totalTracks: number,
): TrackRange {
  if (totalTracks <= 0 || rowHeight <= 0 || viewportHeight <= 0) {
    return { startIndex: 0, endIndex: 0 };
  }
  const safeScroll = Math.max(0, Number.isFinite(scrollY) ? scrollY : 0);
  const startIndex = Math.max(0, Math.floor(safeScroll / rowHeight));
  const endIndex = Math.min(totalTracks, Math.ceil((safeScroll + viewportHeight) / rowHeight));
  return { startIndex, endIndex };
}

/** 按指定网格刻数对齐；`gridTicks <= 0` 时表示自由模式不吸附。 */
export function snapTick(tick: number, gridTicks: number): number {
  const clamped = Math.max(0, Number.isFinite(tick) ? tick : 0);
  if (!Number.isFinite(gridTicks) || gridTicks <= 0) {
    return Math.round(clamped);
  }
  return Math.max(0, Math.round(clamped / gridTicks) * gridTicks);
}

/**
 * 对单条轨道内的片段列表执行命中测试，区分片段主体拖拽与右边缘缩放热区。
 * 逆序遍历以优先命中视觉上层（较后绘制）的片段。
 */
export function hitTestClip(
  clips: readonly ClipDto[],
  pointerX: number,
  pxPerTick: number,
  scrollX: number,
  resizeHandlePx = 8,
): ClipHitResult | null {
  for (let i = clips.length - 1; i >= 0; i -= 1) {
    const clip = clips[i];
    const left = tickToX(clip.start_tick, pxPerTick, scrollX);
    const width = Math.max(6, clip.duration_tick * pxPerTick);
    const right = left + width;
    if (pointerX >= left && pointerX <= right) {
      const handleWidth = Math.min(resizeHandlePx, Math.max(3, width * 0.35));
      const region = pointerX >= right - handleWidth ? 'resize-right' : 'body';
      return { clip, region };
    }
  }
  return null;
}

/**
 * 根据每像素覆盖的音频帧数选择最优波形 Mipmap 层级索引（0..3 对应 [64, 256, 1024, 4096]）。
 * 优先选择不超过 `framesPerPixel` 的最粗层级，保证瞬态峰值不丢失且瓦片拉取轻量。
 */
export function pickMipmapLevel(framesPerPixel: number): number {
  const safeFpp = Number.isFinite(framesPerPixel) && framesPerPixel > 0 ? framesPerPixel : 1;
  let chosen = 0;
  for (let i = 0; i < WAVEFORM_MIPMAP_LEVELS.length; i += 1) {
    if (WAVEFORM_MIPMAP_LEVELS[i] <= safeFpp) {
      chosen = i;
    }
  }
  return chosen;
}

/** 线性增益 → dB（静音阈值为 -60 dB 便于推子直观显示）。 */
export function gainToDb(linear: number): number {
  if (!Number.isFinite(linear) || linear <= 0.0001) {
    return -Infinity;
  }
  return 20 * Math.log10(linear);
}

/** dB → 线性增益，限定在引擎允许的 `[0, 4.0]` 安全范围。 */
export function dbToGain(db: number): number {
  if (!Number.isFinite(db) || db <= -60) {
    return 0;
  }
  const linear = Math.pow(10, db / 20);
  return Math.max(0, Math.min(4, linear));
}

/** 格式化线性增益为等宽 dB 文本（如 `+0.0 dB`、`-∞ dB`）。 */
export function formatDb(linear: number): string {
  const db = gainToDb(linear);
  if (!Number.isFinite(db) || db <= -60) {
    return '-∞ dB';
  }
  const sign = db >= 0.05 ? '+' : '';
  return `${sign}${db.toFixed(1)} dB`;
}

/** 格式化立体声声像（`-1.0..1.0`）为 `L50` / `C` / `R50`。 */
export function formatPan(pan: number, centerLabel = 'C'): string {
  if (!Number.isFinite(pan) || Math.abs(pan) < 0.015) {
    return centerLabel;
  }
  const pct = Math.min(100, Math.round(Math.abs(pan) * 100));
  return pan < 0 ? `L${pct}` : `R${pct}`;
}

/** 格式化紧凑等宽蓝图走带时间（如 `001:01.000`）。 */
export function formatCompactBbt(tick: number, timeSigNum = 4, timeSigDen = 4): string {
  const clamped = Math.max(0, Math.round(Number.isFinite(tick) ? tick : 0));
  const barTicks = ticksPerBar(timeSigNum, timeSigDen);
  const beatTicks = ticksPerBeat(timeSigDen);
  const bar = Math.floor(clamped / barTicks) + 1;
  const remAfterBar = clamped % barTicks;
  const beat = Math.floor(remAfterBar / beatTicks) + 1;
  const subTick = remAfterBar % beatTicks;
  return `${String(bar).padStart(3, '0')}:${String(beat).padStart(2, '0')}.${String(subTick).padStart(3, '0')}`;
}

export type LoopEdgeHit = 'loop-start' | 'loop-end';

/**
 * 命中测试时间线标尺上的循环起点/终点手柄。
 * 仅在循环启用且指针位于标尺高度附近时生效，便于拖拽调整循环区间。
 */
export function hitTestLoopEdge(args: {
  pointerX: number;
  pointerY: number;
  rulerHeight: number;
  loopEnabled: boolean;
  loopStartTick: number;
  loopEndTick: number;
  pxPerTick: number;
  scrollX: number;
  tolerancePx?: number;
}): LoopEdgeHit | null {
  const {
    pointerX,
    pointerY,
    rulerHeight,
    loopEnabled,
    loopStartTick,
    loopEndTick,
    pxPerTick,
    scrollX,
    tolerancePx = 7,
  } = args;
  if (!loopEnabled || pointerY < 0 || pointerY > rulerHeight + 6) {
    return null;
  }
  const startX = tickToX(loopStartTick, pxPerTick, scrollX);
  const endX = tickToX(loopEndTick, pxPerTick, scrollX);
  const distStart = Math.abs(pointerX - startX);
  const distEnd = Math.abs(pointerX - endX);
  if (distStart <= tolerancePx && distStart <= distEnd) {
    return 'loop-start';
  }
  if (distEnd <= tolerancePx) {
    return 'loop-end';
  }
  return null;
}

/**
 * 判断点击是否命中标尺区域或顶部播放头指示线附近，用于启动播放头拖拽擦洗（scrubbing）。
 */
export function isPlayheadScrubHit(args: {
  pointerX: number;
  pointerY: number;
  rulerHeight: number;
  playheadTick: number;
  pxPerTick: number;
  scrollX: number;
  tolerancePx?: number;
}): boolean {
  const {
    pointerX,
    pointerY,
    rulerHeight,
    playheadTick,
    pxPerTick,
    scrollX,
    tolerancePx = 8,
  } = args;
  if (pointerY <= rulerHeight) {
    return true;
  }
  // 在标尺下方 24px 缓冲带内点住播放头竖线也允许直接拖动，提高操作容错率。
  if (pointerY <= rulerHeight + 24) {
    const playheadX = tickToX(playheadTick, pxPerTick, scrollX);
    return Math.abs(pointerX - playheadX) <= tolerancePx;
  }
  return false;
}

/** 将进度条归一化比例 `[0, 1]` 映射为合法音乐刻 `[0, totalTicks]`。 */
export function progressRatioToTick(ratio: number, totalTicks: number): number {
  const safeTotal = Number.isFinite(totalTicks) && totalTicks > 0 ? totalTicks : 0;
  if (!Number.isFinite(ratio) || safeTotal <= 0) return 0;
  const clamped = Math.max(0, Math.min(1, ratio));
  return Math.round(clamped * safeTotal);
}

/** 将当前音乐刻映射为进度条归一化比例 `[0, 1]`。 */
export function tickToProgressRatio(tick: number, totalTicks: number): number {
  const safeTotal = Number.isFinite(totalTicks) && totalTicks > 0 ? totalTicks : 0;
  if (!Number.isFinite(tick) || safeTotal <= 0) return 0;
  return Math.max(0, Math.min(1, tick / safeTotal));
}
