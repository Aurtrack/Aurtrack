// 时间线段落标记蓝图绘制与命中测试子模块：标尺旗标、正文纵向虚线与语义色板映射。

import type { MarkerDto } from '../bindings';
import { tickToX } from '../math/timelineMath';

interface MarkerColorEntry { hex: string; rgb: string; }

const MARKER_PALETTE: Readonly<Record<string, MarkerColorEntry>> = {
  accent: { hex: '#2f5fd0', rgb: '47, 95, 208' },
  teal: { hex: '#0f766e', rgb: '15, 118, 110' },
  amber: { hex: '#b45309', rgb: '180, 83, 9' },
  rose: { hex: '#be185d', rgb: '190, 24, 93' },
  violet: { hex: '#7c3aed', rgb: '124, 58, 237' },
};

const FALLBACK_COLOR: MarkerColorEntry = MARKER_PALETTE.accent;
const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';
export const MARKER_FLAG_TOP = 1;
export const MARKER_FLAG_HEIGHT = 14;
const FLAG_MIN_W = 28;
const FLAG_MAX_W = 112;
const FLAG_TIP_W = 4;

export interface TimelineMarkerPreview { markerId: string; tick: number; }
export interface DrawTimelineMarkersParams {
  width: number; height: number; rulerHeight: number; pxPerTick: number; scrollX: number;
  markerPreview?: TimelineMarkerPreview | null; hoveredMarkerId?: string | null;
  layer?: 'all' | 'guides' | 'flags';
}

const resolveColor = (color: string | null | undefined): MarkerColorEntry =>
  (color && MARKER_PALETTE[color]) || FALLBACK_COLOR;

/** 将语义标记色名映射为蓝图十六进制强调色，未知或空值回退至主钴蓝 `#2f5fd0`。 */
export function markerAccentColor(color: string | null | undefined): string {
  return resolveColor(color).hex;
}

/** 估算段落标记旗标宽度（绘制与纯函数命中测试共用，兼容 ASCII 与中文字符）。 */
export function markerFlagWidth(name: string): number {
  let units = 0;
  for (const ch of name) units += ch.charCodeAt(0) > 0x2e7f ? 1.7 : 1;
  return Math.max(FLAG_MIN_W, Math.min(FLAG_MAX_W, Math.ceil(units * 5.6) + 14));
}

const markerTick = (m: MarkerDto, preview: TimelineMarkerPreview | null | undefined): number =>
  preview && preview.markerId === m.id ? preview.tick : m.tick;

/** 命中测试时间线标尺上半区（`y = 1..15`）的段落标记旗标，逆序遍历优先命中视觉顶层。 */
export function hitTestMarkerFlag(
  markers: readonly MarkerDto[], x: number, y: number, rulerHeight: number, pxPerTick: number, scrollX: number,
): MarkerDto | null {
  if (markers.length === 0 || rulerHeight <= 0) return null;
  const flagBottom = Math.min(rulerHeight - 2, MARKER_FLAG_TOP + MARKER_FLAG_HEIGHT);
  if (flagBottom < MARKER_FLAG_TOP || y < 0 || y > flagBottom) return null;
  for (let i = markers.length - 1; i >= 0; i -= 1) {
    const marker = markers[i];
    const fx = Math.round(tickToX(marker.tick, pxPerTick, scrollX));
    if (x >= fx && x <= fx + markerFlagWidth(marker.name)) return marker;
  }
  return null;
}

/** 绘制时间线段落标记（正文纵向虚线参考线与/或标尺顶部蓝图旗标徽章）。 */
export function drawTimelineMarkers(
  ctx: CanvasRenderingContext2D, markers: readonly MarkerDto[], params: DrawTimelineMarkersParams,
): void {
  if (markers.length === 0) return;
  const layer = params.layer ?? 'all';
  if (layer === 'all' || layer === 'guides') drawMarkerGuides(ctx, markers, params);
  if (layer === 'all' || layer === 'flags') drawMarkerFlags(ctx, markers, params);
}

function drawMarkerGuides(
  ctx: CanvasRenderingContext2D, markers: readonly MarkerDto[], params: DrawTimelineMarkersParams,
): void {
  const { width, height, rulerHeight, pxPerTick, scrollX, markerPreview, hoveredMarkerId } = params;
  ctx.save();
  ctx.setLineDash([4, 3]);
  for (const marker of markers) {
    const x = Math.round(tickToX(markerTick(marker, markerPreview), pxPerTick, scrollX)) + 0.5;
    if (x < -1 || x > width + 1) continue;
    const entry = resolveColor(marker.color);
    const active = marker.id === hoveredMarkerId || markerPreview?.markerId === marker.id;
    ctx.strokeStyle = `rgba(${entry.rgb}, ${active ? 0.56 : 0.28})`;
    ctx.lineWidth = active ? 1.5 : 1;
    ctx.beginPath();
    ctx.moveTo(x, rulerHeight);
    ctx.lineTo(x, height);
    ctx.stroke();
  }
  ctx.restore();
}

function drawMarkerFlags(
  ctx: CanvasRenderingContext2D, markers: readonly MarkerDto[], params: DrawTimelineMarkersParams,
): void {
  const { width, rulerHeight, pxPerTick, scrollX, markerPreview, hoveredMarkerId } = params;
  const top = MARKER_FLAG_TOP;
  const bot = Math.min(rulerHeight - 2, MARKER_FLAG_TOP + MARKER_FLAG_HEIGHT);
  const flagH = bot - top;
  if (flagH < 8) return;

  const isActive = (m: MarkerDto): boolean => m.id === hoveredMarkerId || markerPreview?.markerId === m.id;
  const drawOne = (marker: MarkerDto, active: boolean): void => {
    const fx = Math.round(tickToX(markerTick(marker, markerPreview), pxPerTick, scrollX));
    const flagW = markerFlagWidth(marker.name);
    if (fx + flagW < -2 || fx > width + 2) return;
    const entry = resolveColor(marker.color);
    const midY = (top + bot) * 0.5;

    ctx.save();
    ctx.strokeStyle = entry.hex;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(fx + 0.5, bot);
    ctx.lineTo(fx + 0.5, rulerHeight);
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(fx + 0.5, top + 0.5);
    ctx.lineTo(fx + flagW - FLAG_TIP_W, top + 0.5);
    ctx.lineTo(fx + flagW - 0.5, midY);
    ctx.lineTo(fx + flagW - FLAG_TIP_W, bot - 0.5);
    ctx.lineTo(fx + 0.5, bot - 0.5);
    ctx.closePath();

    ctx.fillStyle = active ? entry.hex : '#ffffff';
    ctx.fill();
    if (!active) {
      ctx.fillStyle = `rgba(${entry.rgb}, 0.12)`;
      ctx.fill();
      ctx.fillStyle = entry.hex;
      ctx.fillRect(fx + 0.5, top + 0.5, 2.5, flagH - 1);
    }
    ctx.strokeStyle = active ? '#1b1f26' : `rgba(${entry.rgb}, 0.72)`;
    ctx.lineWidth = active ? 1.2 : 1;
    ctx.stroke();

    ctx.beginPath();
    ctx.rect(fx + 4, top, Math.max(0, flagW - FLAG_TIP_W - 5), flagH);
    ctx.clip();
    ctx.font = `600 9px ${MONO_FONT}`;
    ctx.textBaseline = 'middle';
    ctx.fillStyle = active ? '#ffffff' : '#1b1f26';
    ctx.fillText(marker.name, fx + 5, midY + 0.5);
    ctx.restore();
  };

  for (const m of markers) if (!isActive(m)) drawOne(m, false);
  for (const m of markers) if (isActive(m)) drawOne(m, true);
}
