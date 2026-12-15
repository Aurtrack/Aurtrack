// 时间线自动化子泳道指针交互辅助：命中测试、拖拽防撞节流、手势提交、双击加点/切曲线与右键删点。

import type { AutomationLaneDto, AutomationPointDto } from '../bindings';
import { nextGestureId } from '../gesture';
import {
  hitTestAutomationPoint, laneYToValue, nextAutomationCurve, type AutomationPointLike,
} from '../math/automationMath';
import type { AutoLaneRowLayout } from '../math/timelineLayout';
import { snapTick, tickToX, xToTick } from '../math/timelineMath';
import { addAutomationPoint, deleteAutomationPoint, updateAutomationPoint } from '../stores/dawAutomation';
import { AUTO_LANE_PAD_Y, resolveRenderPoints, type AutomationPointOverride } from './drawAutomation';

const AUTO_DRAG_THROTTLE_MS = 40;
const AUTO_HIT_RADIUS_PX = 8;
const DRAG_THRESHOLD_PX = 3;

export interface AutomationViewportCtx {
  pxPerTick: number;
  scrollX: number;
  scrollY: number;
  rulerHeight: number;
  gridTicks: number;
}

export interface AutomationPointDrag {
  kind: 'auto-point';
  laneId: string;
  pointId: string;
  laneMin: number;
  laneMax: number;
  rowTop: number;
  rowHeight: number;
  startX: number;
  startY: number;
  moved: boolean;
  origTick: number;
  origValue: number;
  lastTick: number;
  lastValue: number;
  lastSentTick: number;
  lastSentValue: number;
  lastSentAt: number;
  gestureId: string;
}

/** 将数值严格钳制到自动化通道的 `[min, max]` 合法闭区间。 */
export function clampLaneValue(value: number, min: number, max: number): number {
  const low = Number.isFinite(min) ? min : 0;
  const high = Number.isFinite(max) ? max : 1;
  const lo = Math.min(low, high);
  const hi = Math.max(low, high);
  return Math.max(lo, Math.min(hi, Number.isFinite(value) ? value : lo));
}

/**
 * 为拖拽中的控制点解析非负且不与同通道其它控制点重叠的音乐刻，
 * 避免触发后端 `validate_automation` 的严格递增重复 `tick` 校验失败。
 */
export function resolveNonCollidingTick(
  points: readonly AutomationPointDto[],
  pointId: string,
  desiredTick: number,
  origTick: number,
): number {
  const base = Math.max(0, Math.round(Number.isFinite(desiredTick) ? desiredTick : 0));
  const occupied = new Set<number>();
  for (const pt of points) {
    if (pt.id !== pointId) occupied.add(Math.round(pt.tick));
  }
  if (!occupied.has(base)) return base;

  const preferred = base >= origTick ? 1 : -1;
  for (let offset = 1; offset <= occupied.size + 2; offset += 1) {
    const first = base + preferred * offset;
    if (first >= 0 && !occupied.has(first)) return first;
    const second = base - preferred * offset;
    if (second >= 0 && !occupied.has(second)) return second;
  }
  return base;
}

/** 在指定自动化子泳道行内执行控制点圆形命中测试。 */
export function hitTestAutomationRow(
  row: AutoLaneRowLayout, lane: AutomationLaneDto, x: number, y: number,
  vp: AutomationViewportCtx, override: AutomationPointOverride | null,
): AutomationPointLike | null {
  const laneTop = vp.rulerHeight + row.top - vp.scrollY;
  return hitTestAutomationPoint(
    resolveRenderPoints(lane, override), x, y, laneTop, row.height,
    { min: lane.min, max: lane.max },
    (tick) => tickToX(tick, vp.pxPerTick, vp.scrollX),
    AUTO_HIT_RADIUS_PX, AUTO_LANE_PAD_Y,
  );
}

/** 若指针命中控制点，则启动带唯一 `gestureId` 的控制点拖拽状态。 */
export function beginAutomationPointDrag(
  row: AutoLaneRowLayout, lane: AutomationLaneDto, x: number, y: number, vp: AutomationViewportCtx,
): AutomationPointDrag | null {
  const hit = hitTestAutomationRow(row, lane, x, y, vp, null);
  if (!hit) return null;
  return {
    kind: 'auto-point', laneId: lane.id, pointId: hit.id,
    laneMin: lane.min, laneMax: lane.max, rowTop: row.top, rowHeight: row.height,
    startX: x, startY: y, moved: false,
    origTick: hit.tick, origValue: hit.value,
    lastTick: hit.tick, lastValue: hit.value,
    lastSentTick: hit.tick, lastSentValue: hit.value, lastSentAt: 0,
    gestureId: nextGestureId('auto'),
  };
}

/** 推进控制点拖拽：本地 60fps 立即更新预览，并以约 40ms 节流向后端推送同一手势更新。 */
export function stepAutomationPointDrag(
  drag: AutomationPointDrag, lane: AutomationLaneDto | undefined,
  x: number, y: number, shiftKey: boolean, vp: AutomationViewportCtx, now = performance.now(),
): AutomationPointDrag {
  let moved = drag.moved;
  if (!moved) {
    if (Math.hypot(x - drag.startX, y - drag.startY) < DRAG_THRESHOLD_PX) return drag;
    moved = true;
  }
  const rawTick = xToTick(x, vp.pxPerTick, vp.scrollX);
  const snapped = shiftKey ? rawTick : snapTick(rawTick, vp.gridTicks);
  const nextTick = lane
    ? resolveNonCollidingTick(lane.points, drag.pointId, snapped, drag.origTick)
    : Math.max(0, Math.round(snapped));
  const laneTop = vp.rulerHeight + drag.rowTop - vp.scrollY;
  const rawVal = laneYToValue(y, { min: drag.laneMin, max: drag.laneMax }, laneTop, drag.rowHeight, AUTO_LANE_PAD_Y);
  const nextValue = clampLaneValue(rawVal, drag.laneMin, drag.laneMax);

  let { lastSentTick, lastSentValue, lastSentAt } = drag;
  if ((nextTick !== lastSentTick || nextValue !== lastSentValue) && now - lastSentAt >= AUTO_DRAG_THROTTLE_MS) {
    lastSentTick = nextTick;
    lastSentValue = nextValue;
    lastSentAt = now;
    void updateAutomationPoint(
      drag.laneId, drag.pointId, { tick: nextTick, value: nextValue }, drag.gestureId,
      { silent: true, skipRefresh: true, skipLog: true },
    );
  }
  return { ...drag, moved, lastTick: nextTick, lastValue: nextValue, lastSentTick, lastSentValue, lastSentAt };
}

/** 结束控制点拖拽并以同一 `gestureId` 提交最终状态（整次拖拽合并为单条撤销记录）。 */
export async function commitAutomationPointDrag(drag: AutomationPointDrag): Promise<boolean> {
  if (!drag.moved || (drag.lastTick === drag.origTick && drag.lastValue === drag.origValue)) return false;
  await updateAutomationPoint(drag.laneId, drag.pointId, { tick: drag.lastTick, value: drag.lastValue }, drag.gestureId);
  return true;
}

/** 双击自动化子泳道：命中控制点时循环切换曲线类型，否则在吸附刻与纵坐标处插入新控制点。 */
export function handleAutomationDoubleClick(
  row: AutoLaneRowLayout, lane: AutomationLaneDto,
  x: number, y: number, shiftKey: boolean, vp: AutomationViewportCtx,
): void {
  const hit = hitTestAutomationRow(row, lane, x, y, vp, null);
  if (hit) {
    void updateAutomationPoint(lane.id, hit.id, { curve: nextAutomationCurve(hit.curve) });
    return;
  }
  const rawTick = xToTick(x, vp.pxPerTick, vp.scrollX);
  const tick = shiftKey ? rawTick : snapTick(rawTick, vp.gridTicks);
  const laneTop = vp.rulerHeight + row.top - vp.scrollY;
  const value = clampLaneValue(
    laneYToValue(y, { min: lane.min, max: lane.max }, laneTop, row.height, AUTO_LANE_PAD_Y),
    lane.min, lane.max,
  );
  void addAutomationPoint(lane.id, tick, value, 'linear', true);
}

/** 右键点击自动化子泳道：命中控制点时删除该控制点并返回 `true`。 */
export function handleAutomationContextMenu(
  row: AutoLaneRowLayout, lane: AutomationLaneDto, x: number, y: number, vp: AutomationViewportCtx,
): boolean {
  const hit = hitTestAutomationRow(row, lane, x, y, vp, null);
  if (!hit) return false;
  void deleteAutomationPoint(lane.id, hit.id);
  return true;
}
