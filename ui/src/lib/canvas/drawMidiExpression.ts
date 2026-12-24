// M8.1 MIDI 表情控制器通道（弯音、调制轮 CC1、表情 CC11、延音 CC64、明亮度 CC74）纯坐标函数与 Canvas 绘制器。

import type { MidiExpressionKindInput } from '../api';
import type { MidiExpressionDto } from '../bindings';
import type { I18nKey } from '../i18n';
import { PPQ, tickToX, visibleTickRange } from '../math/timelineMath';

/** 钢琴卷帘底部表情通道标识（含默认力度柱状轨与 5 条 MIDI CC/弯音轨）。 */
export type MidiExpressionLaneId = 'velocity' | 'pitch_bend' | 'cc:1' | 'cc:11' | 'cc:64' | 'cc:74';

/** 单条 MIDI 表情通道元数据描述符。 */
export interface MidiExpressionLaneDescriptor {
  id: MidiExpressionLaneId;
  labelKey: I18nKey;
  kind: 'velocity' | 'pitch_bend' | 'cc';
  controller: number | null;
  bipolar: boolean;
  stepMode: boolean;
  accentColor: string;
}

/** 绘制表情通道所需的参数选项。 */
export interface DrawMidiExpressionLaneOptions {
  width: number;
  height: number;
  lane: MidiExpressionLaneId;
  events: readonly MidiExpressionDto[];
  clipDurationTick: number;
  pixelsPerTick: number;
  scrollX: number;
  barTicks?: number;
  beatTicks?: number;
  selectedEventId?: string | null;
  hoveredEventId?: string | null;
  dragOverride?: { eventId: string; tick: number; value: number } | null;
  playheadLocalTick?: number | null;
}

/** 表情泳道上下内边距（像素）。 */
export const EXPR_LANE_PAD_Y = 8;

const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';

/** 钢琴卷帘支持的全部 6 条底部通道描述符（力度 + 弯音 + 4 条常用 CC）。 */
export const MIDI_EXPRESSION_LANES: readonly MidiExpressionLaneDescriptor[] = [
  { id: 'velocity', labelKey: 'piano.expr.velocity', kind: 'velocity', controller: null, bipolar: false, stepMode: false, accentColor: '#2f5fd0' },
  { id: 'pitch_bend', labelKey: 'piano.expr.pitchBend', kind: 'pitch_bend', controller: null, bipolar: true, stepMode: false, accentColor: '#c2410c' },
  { id: 'cc:1', labelKey: 'piano.expr.modWheel', kind: 'cc', controller: 1, bipolar: false, stepMode: false, accentColor: '#2563eb' },
  { id: 'cc:11', labelKey: 'piano.expr.expression', kind: 'cc', controller: 11, bipolar: false, stepMode: false, accentColor: '#0f766e' },
  { id: 'cc:64', labelKey: 'piano.expr.sustain', kind: 'cc', controller: 64, bipolar: false, stepMode: true, accentColor: '#7c3aed' },
  { id: 'cc:74', labelKey: 'piano.expr.brightness', kind: 'cc', controller: 74, bipolar: false, stepMode: false, accentColor: '#b45309' },
] as const;

/** 按通道 ID 查找对应元数据描述符（保底返回力度通道）。 */
export function getExpressionLaneDescriptor(lane: MidiExpressionLaneId): MidiExpressionLaneDescriptor {
  return MIDI_EXPRESSION_LANES.find((item) => item.id === lane) ?? MIDI_EXPRESSION_LANES[0];
}

/** 将通道标识转换为后端 `midi_cc.add` 所需的 `kind` 载荷；力度轨返回 `null`。 */
export function laneToKindInput(lane: MidiExpressionLaneId): MidiExpressionKindInput | null {
  const desc = getExpressionLaneDescriptor(lane);
  if (desc.kind === 'pitch_bend') return { type: 'pitch_bend' };
  if (desc.kind === 'cc' && desc.controller !== null) return { type: 'cc', controller: desc.controller };
  return null;
}

/** 筛选属于指定表情通道的事件并按 `(tick, id)` 稳定升序返回新数组。 */
export function filterExpressionEvents(events: readonly MidiExpressionDto[], lane: MidiExpressionLaneId): MidiExpressionDto[] {
  const desc = getExpressionLaneDescriptor(lane);
  if (desc.kind === 'velocity') return [];
  const list = events.filter((ev) =>
    desc.kind === 'pitch_bend' ? ev.kind === 'pitch_bend' : ev.kind === 'cc' && ev.controller === desc.controller,
  );
  list.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
  return list;
}

function laneMetrics(height: number): { pad: number; usable: number } {
  const safeH = Number.isFinite(height) && height > 0 ? height : 1;
  const pad = Math.min(EXPR_LANE_PAD_Y, Math.max(0, safeH * 0.15));
  return { pad, usable: Math.max(1, safeH - pad * 2) };
}

/** 将归一化表情值映射到泳道局部 Y 坐标（单极 `[0, 1]`，双极弯音 `[-1, 1]` 且 `0` 居中）。 */
export function valueToLaneY(value: number, height: number, bipolar: boolean): number {
  const { pad, usable } = laneMetrics(height);
  const safeVal = Number.isFinite(value) ? value : 0;
  const norm = bipolar ? (Math.max(-1, Math.min(1, safeVal)) + 1) * 0.5 : Math.max(0, Math.min(1, safeVal));
  return pad + (1 - norm) * usable;
}

/** 将泳道局部 Y 坐标逆映射为表情值；阶跃模式（CC 64 延音）按 50% 阈值离散为 `1` 或 `0`。 */
export function laneYToValue(y: number, height: number, bipolar: boolean, stepMode: boolean): number {
  const { pad, usable } = laneMetrics(height);
  const safeY = Number.isFinite(y) ? y : pad + usable * 0.5;
  const norm = Math.max(0, Math.min(1, 1 - (safeY - pad) / usable));
  if (stepMode) return norm >= 0.5 ? 1 : 0;
  return bipolar ? norm * 2 - 1 : norm;
}

/** 在表情泳道中执行圆半径命中检测，返回距离最近的控制点（重叠时优先靠后绘制者）。 */
export function hitTestExpressionEvent(
  events: readonly MidiExpressionDto[], mouseX: number, mouseY: number, width: number, height: number,
  pixelsPerTick: number, scrollX: number, bipolar: boolean, radiusPx = 8,
): MidiExpressionDto | null {
  if (events.length === 0 || pixelsPerTick <= 0 || width <= 0 || height <= 0) return null;
  let best: MidiExpressionDto | null = null;
  let bestDist = radiusPx;
  for (const ev of events) {
    const px = tickToX(ev.tick, pixelsPerTick, scrollX);
    if (px < -radiusPx || px > width + radiusPx) continue;
    const dist = Math.hypot(mouseX - px, mouseY - valueToLaneY(ev.value, height, bipolar));
    if (dist <= bestDist) { bestDist = dist; best = ev; }
  }
  return best;
}

interface PlottedPoint { ev: MidiExpressionDto; x: number; y: number; }

function hexToRgba(hex: string, alpha: number): string {
  const c = hex.replace('#', '');
  return `rgba(${Number.parseInt(c.slice(0, 2), 16) || 47}, ${Number.parseInt(c.slice(2, 4), 16) || 95}, ${Number.parseInt(c.slice(4, 6), 16) || 208}, ${alpha})`;
}

/** 在 2D Canvas 上绘制瑞士制图蓝图风格的 MIDI 表情控制器通道。 */
export function drawMidiExpressionLane(ctx: CanvasRenderingContext2D, opts: DrawMidiExpressionLaneOptions): void {
  const { width, height, lane, clipDurationTick, pixelsPerTick, scrollX } = opts;
  if (width <= 0 || height <= 0 || pixelsPerTick <= 0) return;

  const desc = getExpressionLaneDescriptor(lane);
  const barTicks = Math.max(1, opts.barTicks ?? PPQ * 4);
  const beatTicks = Math.max(1, opts.beatTicks ?? PPQ);
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = '#f7f7f4'; ctx.fillRect(0, 0, width, height);

  // 垂直小节/拍网格与片段结尾阴影
  const { startTick, endTick } = visibleTickRange(scrollX, width, pixelsPerTick, 16);
  const step = beatTicks * pixelsPerTick >= 10 ? beatTicks : barTicks;
  ctx.lineWidth = 1;
  for (let t = Math.floor(startTick / step) * step; t <= endTick; t += step) {
    const x = Math.round(tickToX(t, pixelsPerTick, scrollX)) + 0.5;
    ctx.strokeStyle = t % barTicks === 0 ? '#c8d0dc' : '#e4e8ee';
    ctx.beginPath(); ctx.moveTo(x, 0); ctx.lineTo(x, height); ctx.stroke();
  }
  const clipEndX = tickToX(clipDurationTick, pixelsPerTick, scrollX);
  if (clipEndX < width) {
    ctx.fillStyle = 'rgba(141, 152, 168, 0.14)';
    ctx.fillRect(Math.max(0, clipEndX), 0, width - Math.max(0, clipEndX), height);
  }

  // 水平参考线（双极 0 中线 / 延音 50% 阈值线 / 连续 CC 中线）
  const refY = Math.round(valueToLaneY(desc.bipolar ? 0 : 0.5, height, desc.bipolar)) + 0.5;
  ctx.save();
  ctx.strokeStyle = desc.bipolar ? 'rgba(100, 116, 139, 0.55)' : 'rgba(148, 163, 184, 0.45)';
  ctx.setLineDash([3, 3]); ctx.beginPath(); ctx.moveTo(0, refY); ctx.lineTo(width, refY); ctx.stroke();
  ctx.setLineDash([]); ctx.font = `600 8px ${MONO_FONT}`; ctx.fillStyle = '#64748b'; ctx.textAlign = 'right'; ctx.textBaseline = 'middle';
  const labels: [string, number][] = desc.bipolar
    ? [['+1', 1], ['0', 0], ['-1', -1]]
    : desc.stepMode ? [['ON', 1], ['50%', 0.5], ['OFF', 0]] : [['127', 1], ['0', 0]];
  for (const [tag, v] of labels) {
    const ly = valueToLaneY(v, height, desc.bipolar);
    ctx.fillText(tag, width - 4, (v === 0 && desc.bipolar) || v === 0.5 ? refY - 5 : ly);
  }
  ctx.restore();

  // 合并拖拽覆盖并绘制曲线与节点
  const list = filterExpressionEvents(opts.events, lane).map((ev) =>
    opts.dragOverride?.eventId === ev.id ? { ...ev, tick: opts.dragOverride.tick, value: opts.dragOverride.value } : ev,
  );
  if (opts.dragOverride) list.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));

  if (list.length > 0) {
    const pts: PlottedPoint[] = list.map((ev) => ({
      ev, x: tickToX(ev.tick, pixelsPerTick, scrollX), y: valueToLaneY(ev.value, height, desc.bipolar),
    }));
    const tailX = tickToX(Math.max(clipDurationTick, list[list.length - 1].tick), pixelsPerTick, scrollX);
    if (desc.stepMode) drawSustainCurve(ctx, pts, tailX, height, desc.accentColor);
    else drawFilledPolyline(ctx, pts, tailX, height, desc.bipolar, desc.accentColor);
    drawNodes(ctx, pts, desc.stepMode, desc.accentColor, opts.selectedEventId ?? null, opts.hoveredEventId ?? null);
  }

  if (opts.playheadLocalTick != null) {
    const px = Math.round(tickToX(opts.playheadLocalTick, pixelsPerTick, scrollX)) + 0.5;
    if (px >= -2 && px <= width + 2) {
      ctx.strokeStyle = '#1e3f8f'; ctx.lineWidth = 1.5;
      ctx.beginPath(); ctx.moveTo(px, 0); ctx.lineTo(px, height); ctx.stroke();
    }
  }
}

function drawSustainCurve(ctx: CanvasRenderingContext2D, pts: readonly PlottedPoint[], tailX: number, height: number, accent: string): void {
  const baseY = valueToLaneY(0, height, false);
  ctx.fillStyle = hexToRgba(accent, 0.18);
  for (let i = 0; i < pts.length; i += 1) {
    if (pts[i].ev.value < 0.5) continue;
    const x1 = i + 1 < pts.length ? pts[i + 1].x : tailX;
    if (x1 > pts[i].x) ctx.fillRect(pts[i].x, pts[i].y, x1 - pts[i].x, Math.max(1, baseY - pts[i].y));
  }
  ctx.strokeStyle = accent; ctx.lineWidth = 1.75;
  ctx.beginPath(); ctx.moveTo(pts[0].x, pts[0].y);
  for (let i = 1; i < pts.length; i += 1) { ctx.lineTo(pts[i].x, pts[i - 1].y); ctx.lineTo(pts[i].x, pts[i].y); }
  const last = pts[pts.length - 1];
  if (tailX > last.x) ctx.lineTo(tailX, last.y);
  ctx.stroke();
}

function drawFilledPolyline(
  ctx: CanvasRenderingContext2D, pts: readonly PlottedPoint[], tailX: number, height: number, bipolar: boolean, accent: string,
): void {
  const baselineY = valueToLaneY(0, height, bipolar);
  const last = pts[pts.length - 1];
  const endX = Math.max(tailX, last.x);
  ctx.beginPath(); ctx.moveTo(pts[0].x, baselineY);
  for (const pt of pts) ctx.lineTo(pt.x, pt.y);
  if (endX > last.x) ctx.lineTo(endX, last.y);
  ctx.lineTo(endX, baselineY); ctx.closePath();
  if (!bipolar && typeof ctx.createLinearGradient === 'function') {
    const grad = ctx.createLinearGradient(0, valueToLaneY(1, height, false), 0, baselineY);
    grad.addColorStop(0, hexToRgba(accent, 0.24)); grad.addColorStop(1, hexToRgba(accent, 0.03));
    ctx.fillStyle = grad;
  } else {
    ctx.fillStyle = hexToRgba(accent, 0.18);
  }
  ctx.fill();

  ctx.strokeStyle = accent; ctx.lineWidth = 1.75; ctx.lineJoin = 'round';
  ctx.beginPath(); ctx.moveTo(pts[0].x, pts[0].y);
  for (let i = 1; i < pts.length; i += 1) ctx.lineTo(pts[i].x, pts[i].y);
  if (endX > last.x) ctx.lineTo(endX, last.y);
  ctx.stroke();
}

function drawNodes(
  ctx: CanvasRenderingContext2D, pts: readonly PlottedPoint[], diamond: boolean, accent: string, selectedId: string | null, hoveredId: string | null,
): void {
  for (const pt of pts) {
    const selected = pt.ev.id === selectedId;
    const active = selected || pt.ev.id === hoveredId;
    const r = active ? 5 : 3.5;
    if (active) {
      ctx.beginPath(); ctx.arc(pt.x, pt.y, r + 3.5, 0, Math.PI * 2);
      ctx.fillStyle = hexToRgba(accent, 0.26); ctx.fill();
    }
    ctx.beginPath();
    if (diamond) {
      ctx.moveTo(pt.x, pt.y - r); ctx.lineTo(pt.x + r, pt.y); ctx.lineTo(pt.x, pt.y + r); ctx.lineTo(pt.x - r, pt.y); ctx.closePath();
    } else {
      ctx.arc(pt.x, pt.y, r, 0, Math.PI * 2);
    }
    ctx.fillStyle = selected ? '#ffffff' : accent; ctx.fill();
    ctx.strokeStyle = selected ? accent : '#ffffff'; ctx.lineWidth = selected ? 2 : 1.2; ctx.stroke();
  }
}
