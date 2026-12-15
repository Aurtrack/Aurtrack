// 自动化曲线求值、泳道 Y 轴坐标映射、控制点命中测试与折线采样工具（纯函数）。

import { formatDb, formatPan } from './timelineMath';

/** 自动化控制点之后的插值曲线类型。 */
export type AutomationCurveKind = 'linear' | 'step' | 'smooth';

/** 自动化求值与命中测试所需的最小控制点结构。 */
export type AutomationPointLike = {
  id: string;
  tick: number;
  value: number;
  curve: AutomationCurveKind;
};

/** 自动化泳道的逻辑数值范围。 */
export type AutomationValueRange = {
  min: number;
  max: number;
};

/** 自动化数值格式化语义类别。 */
export type AutomationValueKind = 'gain' | 'pan' | 'mute' | 'param';

/** 自动化折线采样输出点。 */
export type AutomationSample = {
  tick: number;
  value: number;
};

const DEFAULT_LANE_PAD_Y = 6;
const DEFAULT_POINT_HIT_RADIUS = 7;
const DEFAULT_SMOOTH_STEPS = 16;

function normalizeRange(range: AutomationValueRange): { low: number; high: number; span: number } {
  const min = Number.isFinite(range.min) ? range.min : 0;
  const max = Number.isFinite(range.max) ? range.max : 1;
  const low = Math.min(min, max);
  const high = Math.max(min, max);
  return { low, high, span: high - low };
}

function laneVerticalBounds(
  laneTop: number,
  laneHeight: number,
  padY: number,
): { topY: number; bottomY: number; usable: number } {
  const safeTop = Number.isFinite(laneTop) ? laneTop : 0;
  const safeHeight = Number.isFinite(laneHeight) && laneHeight > 0 ? laneHeight : 0;
  const safePad = Number.isFinite(padY) && padY > 0 ? Math.min(padY, safeHeight * 0.5) : 0;
  const topY = safeTop + safePad;
  const bottomY = safeTop + safeHeight - safePad;
  return { topY, bottomY, usable: Math.max(0, bottomY - topY) };
}

function interpolateSegment(a: AutomationPointLike, b: AutomationPointLike, tick: number): number {
  if (a.curve === 'step' || b.tick <= a.tick) {
    return a.value;
  }
  const t = (tick - a.tick) / (b.tick - a.tick);
  switch (a.curve) {
    case 'linear':
      return a.value + (b.value - a.value) * t;
    case 'smooth': {
      // 使用精确多项式 smoothstep，避免跨平台 libm cos 漂移并与引擎端保持一致。
      const s = t * t * (3 - 2 * t);
      return a.value + (b.value - a.value) * s;
    }
  }
}

/**
 * 在按 `tick` 升序排列的控制点序列中求指定音乐刻处的自动化数值。
 * 空序列或 `NaN` 返回 `null`；首点之前钳制到首点值，末点之后钳制到末点值。
 */
export function evaluateAutomationAtTick(
  points: readonly AutomationPointLike[],
  tick: number,
): number | null {
  if (points.length === 0 || Number.isNaN(tick)) {
    return null;
  }
  const first = points[0];
  if (tick <= first.tick) {
    return first.value;
  }
  const last = points[points.length - 1];
  if (tick >= last.tick) {
    return last.value;
  }

  // 不变量：points[lo].tick <= tick < points[hi].tick（重复 tick 时取最右侧点以实现右连续跳变）。
  let lo = 0;
  let hi = points.length - 1;
  while (hi - lo > 1) {
    const mid = lo + ((hi - lo) >> 1);
    if (points[mid].tick <= tick) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  return interpolateSegment(points[lo], points[hi], tick);
}

/** 将自动化逻辑数值映射为泳道内画布 Y 像素坐标（高值在上、低值在下，越界值钳制在泳道范围内）。 */
export function valueToLaneY(
  value: number,
  range: AutomationValueRange,
  laneTop: number,
  laneHeight: number,
  padY = DEFAULT_LANE_PAD_Y,
): number {
  const { low, high, span } = normalizeRange(range);
  const { topY, bottomY, usable } = laneVerticalBounds(laneTop, laneHeight, padY);
  if (span <= 0 || usable <= 0) {
    return topY + usable * 0.5;
  }
  const safeValue = Number.isFinite(value) ? value : low;
  const clamped = Math.max(low, Math.min(high, safeValue));
  const norm = (clamped - low) / span;
  return bottomY - norm * usable;
}

/** 将泳道内画布 Y 像素坐标反算为自动化逻辑数值，并严格钳制到 `[range.min, range.max]`。 */
export function laneYToValue(
  y: number,
  range: AutomationValueRange,
  laneTop: number,
  laneHeight: number,
  padY = DEFAULT_LANE_PAD_Y,
): number {
  const { low, high, span } = normalizeRange(range);
  if (span <= 0) {
    return low;
  }
  const { topY, bottomY, usable } = laneVerticalBounds(laneTop, laneHeight, padY);
  if (usable <= 0 || !Number.isFinite(y)) {
    return low;
  }
  const clampedY = Math.max(topY, Math.min(bottomY, y));
  const norm = (bottomY - clampedY) / usable;
  return Math.max(low, Math.min(high, low + norm * span));
}

/** 按 `linear -> smooth -> step -> linear` 顺序循环切换曲线类型。 */
export function nextAutomationCurve(curve: AutomationCurveKind): AutomationCurveKind {
  switch (curve) {
    case 'linear':
      return 'smooth';
    case 'smooth':
      return 'step';
    case 'step':
      return 'linear';
  }
}

/**
 * 对自动化控制点执行圆形邻域命中测试。
 * 命中多个点时返回距离最近者；距离完全相同时优先返回索引靠后（较后绘制）的控制点。
 */
export function hitTestAutomationPoint(
  points: readonly AutomationPointLike[],
  screenX: number,
  screenY: number,
  laneTop: number,
  laneHeight: number,
  range: AutomationValueRange,
  tickToScreenX: (tick: number) => number,
  radius = DEFAULT_POINT_HIT_RADIUS,
  padY = DEFAULT_LANE_PAD_Y,
): AutomationPointLike | null {
  if (
    points.length === 0 ||
    !Number.isFinite(screenX) ||
    !Number.isFinite(screenY) ||
    !Number.isFinite(radius) ||
    radius < 0
  ) {
    return null;
  }
  const radiusSq = radius * radius;
  let best: AutomationPointLike | null = null;
  let bestDistSq = radiusSq;

  for (let i = points.length - 1; i >= 0; i -= 1) {
    const point = points[i];
    const px = tickToScreenX(point.tick);
    const py = valueToLaneY(point.value, range, laneTop, laneHeight, padY);
    const dx = screenX - px;
    const dy = screenY - py;
    const distSq = dx * dx + dy * dy;
    if (distSq <= radiusSq && (best === null || distSq < bestDistSq)) {
      best = point;
      bestDistSq = distSq;
    }
  }
  return best;
}

/** 按参数语义将自动化数值格式化为界面可读文本。 */
export function formatAutomationValue(
  value: number,
  kind: AutomationValueKind,
  unit?: string,
): string {
  switch (kind) {
    case 'gain':
      return formatDb(value);
    case 'pan':
      return formatPan(value);
    case 'mute':
      return Number.isFinite(value) && value >= 0.5 ? 'ON' : 'OFF';
    case 'param': {
      const safe = Number.isFinite(value) ? value : 0;
      const normalized = Math.abs(safe) < 0.005 ? 0 : safe;
      const text = normalized.toFixed(2);
      const trimmedUnit = unit?.trim() ?? '';
      return trimmedUnit.length > 0 ? `${text} ${trimmedUnit}` : text;
    }
  }
}

/**
 * 将相邻两个控制点之间的曲线段采样为供 HTML5 Canvas 绘制的折线顶点序列。
 * 线性段仅返回首尾两点；阶梯段在数值变化时插入拐点；平滑段按 `steps` 均匀细分。
 */
export function sampleAutomationSegment(
  a: AutomationPointLike,
  b: AutomationPointLike,
  steps = DEFAULT_SMOOTH_STEPS,
): AutomationSample[] {
  if (b.tick <= a.tick || a.curve === 'linear') {
    return [
      { tick: a.tick, value: a.value },
      { tick: b.tick, value: b.value },
    ];
  }
  if (a.curve === 'step') {
    if (a.value === b.value) {
      return [
        { tick: a.tick, value: a.value },
        { tick: b.tick, value: b.value },
      ];
    }
    return [
      { tick: a.tick, value: a.value },
      { tick: b.tick, value: a.value },
      { tick: b.tick, value: b.value },
    ];
  }

  const count = Number.isFinite(steps) ? Math.max(1, Math.floor(steps)) : DEFAULT_SMOOTH_STEPS;
  const samples: AutomationSample[] = [];
  const tickSpan = b.tick - a.tick;
  const valueSpan = b.value - a.value;
  for (let i = 0; i <= count; i += 1) {
    if (i === 0) {
      samples.push({ tick: a.tick, value: a.value });
    } else if (i === count) {
      samples.push({ tick: b.tick, value: b.value });
    } else {
      const t = i / count;
      const s = t * t * (3 - 2 * t);
      samples.push({
        tick: a.tick + tickSpan * t,
        value: a.value + valueSpan * s,
      });
    }
  }
  return samples;
}
