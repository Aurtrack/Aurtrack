// 自动化子泳道纯几何计算：拖拽覆盖点合并、参考线列表与视口裁剪包络折线顶点生成。

import type { AutomationLaneDto } from '../bindings';
import {
  evaluateAutomationAtTick,
  sampleAutomationSegment,
  valueToLaneY,
  type AutomationPointLike,
  type AutomationValueKind,
  type AutomationValueRange,
} from '../math/automationMath';
import { tickToX } from '../math/timelineMath';
import { normalizeCurve } from '../stores/dawAutomation';

/** 自动化子泳道上下内边距（像素），确保悬停光晕贴近极值时不被裁切。 */
export const AUTO_LANE_PAD_Y = 8;

export type AutomationPointOverride = { laneId: string; pointId: string; tick: number; value: number };
export type AutomationRefLine = { value: number; tag?: string };
export type CanvasPoint = { x: number; y: number };

/** 合并本地拖拽预览覆盖值并按 `(tick, id)` 排序，供绘制与命中测试共享一致点序列。 */
export function resolveRenderPoints(
  lane: AutomationLaneDto,
  override: AutomationPointOverride | null,
): AutomationPointLike[] {
  let overridden = false;
  const points: AutomationPointLike[] = lane.points.map((pt) => {
    const active = override !== null && override.laneId === lane.id && override.pointId === pt.id;
    if (active) overridden = true;
    return {
      id: pt.id,
      tick: active ? override.tick : pt.tick,
      value: active ? override.value : pt.value,
      curve: normalizeCurve(pt.curve),
    };
  });
  if (overridden) points.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
  return points;
}

/** 按参数语义生成 1–2 条水平参考线（声像中线、增益 0 dB、静音阈值或参数中点）。 */
export function resolveReferenceLines(
  range: AutomationValueRange,
  kind: AutomationValueKind,
): AutomationRefLine[] {
  const low = Math.min(range.min, range.max);
  const high = Math.max(range.min, range.max);
  const span = high - low;
  if (span <= 0) return [];
  if (kind === 'pan' && low < 0 && high > 0) return [{ value: 0, tag: 'C' }];
  if (kind === 'gain' && low < 1 && high > 1) return [{ value: 1, tag: '0 dB' }];
  if (kind === 'mute') return [{ value: 0.5 }];
  const mid = low + span * 0.5;
  const refs: AutomationRefLine[] = [{ value: mid }];
  if (low < 0 && high > 0 && Math.abs(mid) > span * 0.1) refs.push({ value: 0 });
  return refs;
}

/**
 * 构建覆盖 `x = 0..width` 的连续包络折线顶点（首点前与末点后水平延伸）。
 * 跨视口边界的超长平滑段按屏幕等距重采样，常规段复用 `sampleAutomationSegment`。
 */
export function buildEnvelopeVertices(
  points: readonly AutomationPointLike[],
  range: AutomationValueRange,
  width: number,
  laneTop: number,
  laneHeight: number,
  pxPerTick: number,
  scrollX: number,
): CanvasPoint[] {
  if (points.length === 0) return [];
  const scale = pxPerTick > 0 ? pxPerTick : 0.05;
  const leftTick = scrollX / scale;
  const rightTick = (width + scrollX) / scale;
  const toY = (v: number): number => valueToLaneY(v, range, laneTop, laneHeight, AUTO_LANE_PAD_Y);
  const verts: CanvasPoint[] = [
    { x: 0, y: toY(evaluateAutomationAtTick(points, leftTick) ?? points[0].value) },
  ];

  for (let i = 0; i < points.length - 1; i += 1) {
    const a = points[i];
    const b = points[i + 1];
    if (b.tick <= leftTick) continue;
    if (a.tick >= rightTick) break;
    if (i === 0 && a.tick > leftTick) verts.push({ x: tickToX(a.tick, scale, scrollX), y: toY(a.value) });
    if (a.curve === 'smooth' && (a.tick < leftTick || b.tick > rightTick)) {
      const s0 = Math.max(a.tick, leftTick);
      const s1 = Math.min(b.tick, rightTick);
      for (let k = 1; k <= 18; k += 1) {
        const t = s0 + ((s1 - s0) * k) / 18;
        verts.push({ x: tickToX(t, scale, scrollX), y: toY(evaluateAutomationAtTick(points, t) ?? a.value) });
      }
    } else {
      const steps = Math.max(8, Math.min(28, Math.ceil((Math.abs(b.tick - a.tick) * scale) / 8)));
      for (const sample of sampleAutomationSegment(a, b, steps)) {
        if (sample.tick > leftTick && sample.tick <= rightTick) {
          verts.push({ x: tickToX(sample.tick, scale, scrollX), y: toY(sample.value) });
        }
      }
    }
  }
  const last = points[points.length - 1];
  verts.push({ x: width, y: toY(evaluateAutomationAtTick(points, rightTick) ?? last.value) });
  return verts;
}
