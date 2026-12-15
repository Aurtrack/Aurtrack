// 时间线自动化子泳道蓝图 Canvas 绘制器：参考线、连续包络曲线、半透明填充、控制点手柄与数值气泡。

import type { AutomationLaneDto } from '../bindings';
import {
  formatAutomationValue, valueToLaneY,
  type AutomationPointLike, type AutomationValueKind, type AutomationValueRange,
} from '../math/automationMath';
import { tickToX } from '../math/timelineMath';
import { normalizeValueKind } from '../stores/dawAutomation';
import {
  AUTO_LANE_PAD_Y, buildEnvelopeVertices, resolveReferenceLines, resolveRenderPoints,
  type AutomationPointOverride,
} from './automationGeometry';

export { AUTO_LANE_PAD_Y, resolveRenderPoints, type AutomationPointOverride };

const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';
const SANS_FONT = '"Bahnschrift", "Segoe UI", "Microsoft YaHei", sans-serif';

export type AutomationPointRef = { laneId: string; pointId: string };
export type AutomationLaneTone = 'midi' | 'audio' | 'bus' | 'master';

export interface DrawAutomationLaneArgs {
  ctx: CanvasRenderingContext2D;
  width: number;
  laneTop: number;
  laneHeight: number;
  lane: AutomationLaneDto;
  tone: AutomationLaneTone;
  pxPerTick: number;
  scrollX: number;
  hoveredPoint: AutomationPointRef | null;
  draggedPoint: AutomationPointRef | null;
  livePointOverride: AutomationPointOverride | null;
  hoveredLane: boolean;
  emptyLabel: string;
  fillBackground?: boolean;
  drawInlineLabel?: boolean;
}

type LanePalette = { bg: string; stroke: string; fill: string; halo: string };

const DISABLED_PALETTE: LanePalette = { bg: '#efefef', stroke: '#94a3b8', fill: 'rgba(148,163,184,0.11)', halo: 'rgba(148,163,184,0.28)' };
const TONE_PALETTES: Record<AutomationLaneTone, LanePalette> = {
  midi: { bg: '#f6f7f9', stroke: '#2f5fd0', fill: 'rgba(47,95,208,0.13)', halo: 'rgba(47,95,208,0.26)' },
  audio: { bg: '#f6f7f9', stroke: '#0f766e', fill: 'rgba(15,118,110,0.12)', halo: 'rgba(15,118,110,0.24)' },
  bus: { bg: '#f6f7f9', stroke: '#475569', fill: 'rgba(71,85,105,0.12)', halo: 'rgba(71,85,105,0.24)' },
  master: { bg: '#f6f7f9', stroke: '#1e3f8f', fill: 'rgba(30,63,143,0.13)', halo: 'rgba(30,63,143,0.25)' },
};

/** 绘制单条瑞士制图蓝图风格的自动化子泳道。 */
export function drawAutomationLane(args: DrawAutomationLaneArgs): void {
  const { ctx, width, laneTop, laneHeight, lane, tone, hoveredLane, emptyLabel } = args;
  if (width <= 0 || laneHeight <= 4) return;
  const palette = lane.enabled ? TONE_PALETTES[tone] : DISABLED_PALETTE;
  const range: AutomationValueRange = { min: lane.min, max: lane.max };
  const valueKind = normalizeValueKind(lane.value_kind);
  const points = resolveRenderPoints(lane, args.livePointOverride);

  ctx.save();
  ctx.beginPath();
  ctx.rect(0, laneTop, width, laneHeight);
  ctx.clip();

  if (args.fillBackground) { ctx.fillStyle = palette.bg; ctx.fillRect(0, laneTop, width, laneHeight); }
  if (hoveredLane) { ctx.fillStyle = 'rgba(47, 95, 208, 0.03)'; ctx.fillRect(0, laneTop, width, laneHeight); }
  ctx.fillStyle = palette.stroke;
  ctx.fillRect(0, laneTop, hoveredLane ? 3 : 2, laneHeight);

  drawRefLines(ctx, width, laneTop, laneHeight, range, valueKind);
  if (points.length === 0) {
    drawEmptyGuide(ctx, width, laneTop, laneHeight, emptyLabel, hoveredLane);
  } else {
    drawEnvelope(args, points, range, palette);
    drawHandlesAndTooltip(args, points, range, valueKind, palette);
  }
  if (args.drawInlineLabel ?? true) drawInlineLabelPill(ctx, laneTop, lane, palette.stroke, hoveredLane);

  ctx.strokeStyle = '#b8c0cb';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, laneTop + laneHeight - 0.5);
  ctx.lineTo(width, laneTop + laneHeight - 0.5);
  ctx.stroke();
  ctx.restore();
}

function drawRefLines(
  ctx: CanvasRenderingContext2D, width: number, laneTop: number, laneHeight: number,
  range: AutomationValueRange, kind: AutomationValueKind,
): void {
  const refs = resolveReferenceLines(range, kind);
  if (refs.length === 0) return;
  ctx.save();
  ctx.strokeStyle = 'rgba(100, 116, 139, 0.34)';
  ctx.setLineDash([3, 3]);
  ctx.font = `600 8px ${MONO_FONT}`;
  ctx.fillStyle = 'rgba(95, 104, 120, 0.72)';
  ctx.textAlign = 'right';
  ctx.textBaseline = 'bottom';
  for (const ref of refs) {
    const y = Math.round(valueToLaneY(ref.value, range, laneTop, laneHeight, AUTO_LANE_PAD_Y)) + 0.5;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(width, y);
    ctx.stroke();
    if (ref.tag) ctx.fillText(ref.tag, width - 5, y - 1);
  }
  ctx.restore();
}

function drawEmptyGuide(
  ctx: CanvasRenderingContext2D, width: number, laneTop: number, laneHeight: number, label: string, hovered: boolean,
): void {
  const midY = Math.round(laneTop + laneHeight * 0.5) + 0.5;
  ctx.save();
  ctx.strokeStyle = 'rgba(148, 163, 184, 0.45)';
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  ctx.moveTo(0, midY);
  ctx.lineTo(width, midY);
  ctx.stroke();
  ctx.font = `500 9px ${MONO_FONT}`;
  ctx.fillStyle = hovered ? '#5f6878' : '#8d98a8';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(label, width * 0.5, midY - 8);
  ctx.restore();
}

function drawEnvelope(
  args: DrawAutomationLaneArgs, points: readonly AutomationPointLike[],
  range: AutomationValueRange, palette: LanePalette,
): void {
  const { ctx, width, laneTop, laneHeight, pxPerTick, scrollX, lane } = args;
  const verts = buildEnvelopeVertices(points, range, width, laneTop, laneHeight, pxPerTick, scrollX);
  const trace = () => {
    ctx.beginPath();
    ctx.moveTo(verts[0].x, verts[0].y);
    for (let i = 1; i < verts.length; i += 1) ctx.lineTo(verts[i].x, verts[i].y);
  };
  trace();
  ctx.lineTo(width, laneTop + laneHeight);
  ctx.lineTo(0, laneTop + laneHeight);
  ctx.closePath();
  ctx.fillStyle = palette.fill;
  ctx.fill();

  ctx.save();
  trace();
  ctx.strokeStyle = palette.stroke;
  ctx.lineWidth = lane.enabled ? 1.75 : 1.25;
  ctx.lineJoin = 'round';
  if (!lane.enabled) ctx.setLineDash([4, 3]);
  ctx.stroke();
  ctx.restore();
}

function drawHandlesAndTooltip(
  args: DrawAutomationLaneArgs, points: readonly AutomationPointLike[],
  range: AutomationValueRange, valueKind: AutomationValueKind, palette: LanePalette,
): void {
  const { ctx, width, laneTop, laneHeight, lane, pxPerTick, scrollX, hoveredPoint, draggedPoint } = args;
  let tip: { x: number; y: number; value: number } | null = null;
  for (const pt of points) {
    const px = tickToX(pt.tick, pxPerTick, scrollX);
    if (px < -10 || px > width + 10) continue;
    const py = valueToLaneY(pt.value, range, laneTop, laneHeight, AUTO_LANE_PAD_Y);
    const dragged = draggedPoint?.laneId === lane.id && draggedPoint.pointId === pt.id;
    const hovered = hoveredPoint?.laneId === lane.id && hoveredPoint.pointId === pt.id;
    const r = dragged ? 5 : hovered ? 4.5 : 3.5;
    if (dragged || hovered) {
      ctx.beginPath();
      ctx.arc(px, py, r + 3.5, 0, Math.PI * 2);
      ctx.fillStyle = palette.halo;
      ctx.fill();
      if (dragged || tip === null) tip = { x: px, y: py, value: pt.value };
    }
    ctx.beginPath();
    if (pt.curve === 'step') {
      ctx.moveTo(px, py - r); ctx.lineTo(px + r, py); ctx.lineTo(px, py + r); ctx.lineTo(px - r, py); ctx.closePath();
    } else {
      ctx.arc(px, py, r, 0, Math.PI * 2);
    }
    ctx.fillStyle = pt.curve === 'smooth' ? '#ffffff' : palette.stroke;
    ctx.fill();
    ctx.strokeStyle = pt.curve === 'smooth' ? palette.stroke : '#ffffff';
    ctx.lineWidth = pt.curve === 'smooth' ? 1.8 : 1.15;
    ctx.stroke();
  }
  if (!tip) return;
  const text = formatAutomationValue(tip.value, valueKind, lane.unit);
  ctx.save();
  ctx.font = `600 9px ${MONO_FONT}`;
  const boxW = Math.ceil(ctx.measureText(text).width) + 8;
  const boxX = tip.x + boxW + 12 <= width ? tip.x + 9 : Math.max(4, tip.x - boxW - 9);
  const boxY = Math.max(laneTop + 2, Math.min(laneTop + laneHeight - 16, tip.y - 7));
  ctx.fillStyle = '#1b1f26';
  ctx.fillRect(boxX, boxY, boxW, 14);
  ctx.fillStyle = '#ffffff';
  ctx.textBaseline = 'middle';
  ctx.fillText(text, boxX + 4, boxY + 7.5);
  ctx.restore();
}

function drawInlineLabelPill(
  ctx: CanvasRenderingContext2D, laneTop: number, lane: AutomationLaneDto, accent: string, hovered: boolean,
): void {
  const text = hovered && !lane.enabled ? `${lane.label} · OFF` : lane.label;
  ctx.save();
  ctx.font = `600 9px ${SANS_FONT}`;
  const w = Math.ceil(ctx.measureText(text).width) + 12;
  ctx.fillStyle = 'rgba(255, 255, 255, 0.9)';
  ctx.fillRect(6, laneTop + 3, w, 15);
  ctx.strokeStyle = hovered ? accent : '#b8c0cb';
  ctx.strokeRect(6.5, laneTop + 3.5, w - 1, 14);
  ctx.fillStyle = lane.enabled ? '#1b1f26' : '#64748b';
  ctx.textBaseline = 'middle';
  ctx.fillText(text, 12, laneTop + 11);
  ctx.restore();
}
