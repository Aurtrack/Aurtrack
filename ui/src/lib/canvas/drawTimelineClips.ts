// 时间线片段绘制子模块：轨道色标、静音虚线态、循环接缝与平铺缩略音符、等功率自动交叉淡变与双声道波形。

import type { ClipDto, ProjectSnapshotDto, WaveformTileDto } from '../bindings';
import { visibleRows, type TimelineRowLayout } from '../math/timelineLayout';
import { WAVEFORM_MIPMAP_LEVELS, pickMipmapLevel, tickToFrame, tickToX } from '../math/timelineMath';
import { isAudioTrack, isMidiClip } from '../stores/dawHelpers';
import { resolveTrackColorSwatch, type TrackColorSwatch } from '../stores/dawM9';
import { evaluateFadeCurve } from '../stores/dawMidiFreeze';

const SANS_FONT = '"Bahnschrift", "Segoe UI", "Microsoft YaHei", sans-serif';
const MONO_FONT = '"Cascadia Mono", Consolas, monospace';
export const FADE_HANDLE_SIZE = 8;
const MIN_FADE_HANDLE_CLIP_W = 20;

export type FadeEdge = 'fade-in' | 'fade-out';
export interface FadeHandleHit { clip: ClipDto; edge: FadeEdge; }
export interface TimelineFadePreview { trackId: string; clipId: string; edge: FadeEdge; frames: number; }
export interface AutoCrossfadeSpan { startTick: number; endTick: number; }
export type WaveformTileRequester = (
  assetId: string, level: number, startBin: number, count: number,
) => WaveformTileDto | null;

export interface DrawClipArgs {
  ctx: CanvasRenderingContext2D;
  project: ProjectSnapshotDto;
  clip: ClipDto;
  startTick: number;
  durationTick: number;
  laneTop: number;
  clipAreaHeight: number;
  pxPerTick: number;
  scrollX: number;
  selected: boolean;
  frozen?: boolean;
  hovered?: boolean;
  trackColor?: string | null;
  activeFadeEdge?: FadeEdge | null;
  fadeInFrames?: number;
  fadeOutFrames?: number;
  requestTile: WaveformTileRequester;
}

export interface DrawAutoCrossfadesArgs {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  project: ProjectSnapshotDto;
  pxPerTick: number;
  scrollX: number;
  scrollY: number;
  rulerHeight: number;
  laneLabelHeight: number;
  rows: readonly TimelineRowLayout[];
  autoCrossfade: boolean;
  dragPreview?: { trackId: string; clipId: string; startTick: number; durationTick: number } | null;
}

/** 计算单个片段在时间线画布上的绘制矩形（绘制与淡变手柄命中共用唯一来源）。 */
export function clipRect(
  startTick: number, durationTick: number, laneTop: number,
  clipAreaHeight: number, pxPerTick: number, scrollX: number,
): { x: number; y: number; w: number; h: number } {
  return {
    x: tickToX(startTick, pxPerTick, scrollX),
    y: laneTop + 3,
    w: Math.max(8, durationTick * pxPerTick),
    h: Math.max(18, clipAreaHeight - 6),
  };
}

/** 计算片段时长在工程采样率下对应的总帧数（与后端淡变帧单位一致）。 */
export function clipProjectFrames(durationTick: number, project: ProjectSnapshotDto): number {
  return Math.max(1, tickToFrame(durationTick, project.tempo_bpm, project.sample_rate));
}

function fadeHandlePositions(x: number, w: number, fadeInPx: number, fadeOutPx: number): { inLeft: number; outLeft: number } {
  const half = FADE_HANDLE_SIZE / 2;
  const maxLeft = x + Math.max(0, w - FADE_HANDLE_SIZE);
  return {
    inLeft: Math.max(x, Math.min(maxLeft, x + fadeInPx - half)),
    outLeft: Math.max(x, Math.min(maxLeft, x + w - fadeOutPx - half)),
  };
}

function resolveFadePixels(
  clip: ClipDto, durationTick: number, clipW: number, project: ProjectSnapshotDto,
  fadeInOverride?: number, fadeOutOverride?: number,
): { fadeInPx: number; fadeOutPx: number } {
  const totalFrames = clipProjectFrames(durationTick, project);
  const rawIn = Math.max(0, fadeInOverride ?? clip.fade_in_frames ?? 0);
  const rawOut = Math.max(0, fadeOutOverride ?? clip.fade_out_frames ?? 0);
  return {
    fadeInPx: (Math.min(totalFrames, rawIn) / totalFrames) * clipW,
    fadeOutPx: (Math.min(totalFrames, rawOut) / totalFrames) * clipW,
  };
}

/** 命中测试音频片段顶部左右 8×8px 淡入/淡出拖拽手柄（逆序遍历优先命中上层片段）。 */
export function hitTestFadeHandle(
  clips: readonly ClipDto[], project: ProjectSnapshotDto, pointerX: number, pointerY: number,
  laneTop: number, clipAreaHeight: number, pxPerTick: number, scrollX: number,
  fadePreview?: TimelineFadePreview | null,
): FadeHandleHit | null {
  for (let i = clips.length - 1; i >= 0; i -= 1) {
    const clip = clips[i];
    if (isMidiClip(clip)) continue;
    const { x, y, w } = clipRect(clip.start_tick, clip.duration_tick, laneTop, clipAreaHeight, pxPerTick, scrollX);
    if (w < MIN_FADE_HANDLE_CLIP_W || pointerY < y || pointerY > y + FADE_HANDLE_SIZE) continue;
    const previewIn = fadePreview?.clipId === clip.id && fadePreview.edge === 'fade-in' ? fadePreview.frames : undefined;
    const previewOut = fadePreview?.clipId === clip.id && fadePreview.edge === 'fade-out' ? fadePreview.frames : undefined;
    const { fadeInPx, fadeOutPx } = resolveFadePixels(clip, clip.duration_tick, w, project, previewIn, previewOut);
    const { inLeft, outLeft } = fadeHandlePositions(x, w, fadeInPx, fadeOutPx);
    const hitIn = pointerX >= inLeft && pointerX <= inLeft + FADE_HANDLE_SIZE;
    const hitOut = pointerX >= outLeft && pointerX <= outLeft + FADE_HANDLE_SIZE;
    if (hitIn && hitOut) {
      const distIn = Math.abs(pointerX - (inLeft + FADE_HANDLE_SIZE / 2));
      const distOut = Math.abs(pointerX - (outLeft + FADE_HANDLE_SIZE / 2));
      return { clip, edge: distIn <= distOut ? 'fade-in' : 'fade-out' };
    }
    if (hitIn) return { clip, edge: 'fade-in' };
    if (hitOut) return { clip, edge: 'fade-out' };
  }
  return null;
}

function resolveClipTrackSwatch(
  project: ProjectSnapshotDto, clipId: string, explicitColor?: string | null,
): TrackColorSwatch | null {
  if (explicitColor !== undefined) return resolveTrackColorSwatch(explicitColor);
  const owner = project.tracks.find((track) => track.clips.some((item) => item.id === clipId));
  return resolveTrackColorSwatch(owner?.color);
}

/** 扫描音频轨道非静音片段，找出所有非完全包含的相邻部分重叠自动交叉淡变区间。 */
export function findAutoCrossfadeSpans(
  clips: readonly ClipDto[],
  dragPreview?: { clipId: string; startTick: number; durationTick: number } | null,
): AutoCrossfadeSpan[] {
  const ranges: Array<{ start: number; end: number }> = [];
  for (const clip of clips) {
    if (clip.muted || isMidiClip(clip)) continue;
    const active = dragPreview?.clipId === clip.id ? dragPreview : null;
    const start = active ? active.startTick : clip.start_tick;
    const duration = active ? active.durationTick : clip.duration_tick;
    if (duration > 0) ranges.push({ start, end: start + duration });
  }
  if (ranges.length < 2) return [];
  ranges.sort((a, b) => a.start - b.start || a.end - b.end);

  const spans: AutoCrossfadeSpan[] = [];
  for (let i = 0; i < ranges.length - 1; i += 1) {
    const prev = ranges[i];
    const next = ranges[i + 1];
    if (prev.end <= next.start) continue;
    if (next.start <= prev.start || next.end <= prev.end) continue;
    spans.push({ startTick: next.start, endTick: prev.end });
  }
  return spans;
}

/** 在已绘制的时间线轨道之上叠加所有可见音频轨的自动等功率 X 形交叉淡变可视化。 */
export function drawTimelineAutoCrossfades(args: DrawAutoCrossfadesArgs): void {
  const {
    ctx, width, height, project, pxPerTick, scrollX, scrollY,
    rulerHeight, laneLabelHeight, rows, autoCrossfade, dragPreview = null,
  } = args;
  if (!autoCrossfade) return;

  const visRows = visibleRows(rows, scrollY, Math.max(0, height - rulerHeight));
  ctx.save();
  ctx.beginPath();
  ctx.rect(0, rulerHeight, width, Math.max(0, height - rulerHeight));
  ctx.clip();

  for (const row of visRows) {
    if (row.kind !== 'track') continue;
    const track = project.tracks[row.trackIndex];
    if (!track || !isAudioTrack(track) || track.clips.length < 2) continue;
    const spans = findAutoCrossfadeSpans(track.clips, dragPreview?.trackId === track.id ? dragPreview : null);
    if (spans.length === 0) continue;
    const y = rulerHeight + row.top - scrollY + laneLabelHeight + 3;
    const h = Math.max(18, Math.max(24, row.height - laneLabelHeight) - 6);
    for (const span of spans) {
      const x1 = tickToX(span.startTick, pxPerTick, scrollX);
      const x2 = tickToX(span.endTick, pxPerTick, scrollX);
      if (x2 >= 0 && x1 <= width && x2 - x1 >= 2) drawSingleCrossfadeOverlay(ctx, x1, x2, y, h);
    }
  }
  ctx.restore();
}

function drawSingleCrossfadeOverlay(
  ctx: CanvasRenderingContext2D, x1: number, x2: number, y: number, h: number,
): void {
  const w = x2 - x1;
  const innerY = y + 1;
  const innerH = Math.max(4, h - 2);
  const steps = Math.max(8, Math.min(36, Math.ceil(w / 3)));

  ctx.save();
  ctx.beginPath();
  ctx.rect(x1, y, w, h);
  ctx.clip();

  ctx.fillStyle = 'rgba(47, 95, 208, 0.14)';
  ctx.fillRect(x1, y, w, h);

  ctx.strokeStyle = 'rgba(47, 95, 208, 0.48)';
  ctx.lineWidth = 1;
  ctx.setLineDash([2, 2]);
  ctx.beginPath();
  ctx.moveTo(x1 + 0.5, y); ctx.lineTo(x1 + 0.5, y + h);
  ctx.moveTo(x2 - 0.5, y); ctx.lineTo(x2 - 0.5, y + h);
  ctx.stroke();
  ctx.setLineDash([]);

  ctx.strokeStyle = '#1e3f8f';
  ctx.lineWidth = 1.5;
  for (const fadeOut of [true, false]) {
    ctx.beginPath();
    for (let i = 0; i <= steps; i += 1) {
      const u = i / steps;
      const py = innerY + (1 - evaluateFadeCurve('equal_power', fadeOut ? 1 - u : u)) * innerH;
      if (i === 0) ctx.moveTo(x1 + u * w, py); else ctx.lineTo(x1 + u * w, py);
    }
    ctx.stroke();
  }

  const cx = (x1 + x2) * 0.5;
  const cy = innerY + (1 - Math.SQRT1_2) * innerH;
  const r = Math.min(3.5, Math.max(2.2, w * 0.16));
  ctx.fillStyle = '#ffffff';
  ctx.strokeStyle = '#1e3f8f';
  ctx.lineWidth = 1.2;
  ctx.beginPath();
  ctx.moveTo(cx, cy - r); ctx.lineTo(cx + r, cy);
  ctx.lineTo(cx, cy + r); ctx.lineTo(cx - r, cy);
  ctx.closePath();
  ctx.fill();
  ctx.stroke();
  ctx.restore();
}

/** 绘制单个蓝图风格片段（含轨道色标竖条、静音降透明度/虚线框、循环接缝刻度与平铺缩略音符）。 */
export function drawTimelineClip(args: DrawClipArgs): void {
  const {
    ctx, project, clip, startTick, durationTick, laneTop, clipAreaHeight,
    pxPerTick, scrollX, selected, frozen = false, hovered = false, trackColor,
    activeFadeEdge = null, fadeInFrames, fadeOutFrames, requestTile,
  } = args;

  const { x, y, w, h } = clipRect(startTick, durationTick, laneTop, clipAreaHeight, pxPerTick, scrollX);
  const headerH = 15;
  const midi = isMidiClip(clip);
  const swatch = resolveClipTrackSwatch(project, clip.id, trackColor);
  const rawPeriod = clip.loop_length_tick ?? durationTick;
  const loopPeriod = clip.loop_enabled && rawPeriod > 0 && rawPeriod < durationTick ? rawPeriod : null;

  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  if (clip.muted) ctx.globalAlpha = 0.42;
  ctx.fillStyle = midi
    ? selected ? '#1e3f8f' : '#2f5fd0'
    : selected ? '#d9f0ec' : '#e6f4f1';
  ctx.fill();
  ctx.clip();

  if (!midi) {
    ctx.fillStyle = swatch ? swatch.softBg : selected ? 'rgba(15, 118, 110, 0.22)' : 'rgba(15, 118, 110, 0.12)';
    ctx.fillRect(x, y, w, headerH);
  } else if (swatch) {
    ctx.fillStyle = swatch.softBg;
    ctx.fillRect(x + 3, y, Math.max(0, w - 3), headerH);
  }
  if (swatch) {
    ctx.fillStyle = swatch.hex;
    ctx.fillRect(x, y, 3, h);
  }

  ctx.fillStyle = midi ? '#ffffff' : (swatch ? swatch.hex : '#0f766e');
  ctx.font = `600 10px ${SANS_FONT}`;
  ctx.textBaseline = 'middle';
  ctx.fillText(clip.name, x + (swatch ? 7 : 5), y + headerH / 2 + 0.5);

  let badgePad = 3;
  if (midi) {
    drawMidiMiniNotes(ctx, clip, durationTick, loopPeriod, x, y + headerH + 2, w, h - headerH - 4, pxPerTick);
  } else {
    if (clip.asset_id) {
      drawAudioStereoWaveform(ctx, project, clip, durationTick, x, y + headerH + 1, w, h - headerH - 2, requestTile);
    }
    const { fadeInPx, fadeOutPx } = resolveFadePixels(clip, durationTick, w, project, fadeInFrames, fadeOutFrames);
    drawAudioFadeWedges(ctx, clip, x, y, w, h, fadeInPx, fadeOutPx, selected);
    const showHandles = !frozen && w >= MIN_FADE_HANDLE_CLIP_W && (hovered || selected || activeFadeEdge !== null);
    if (showHandles && fadeOutPx < FADE_HANDLE_SIZE + 4) badgePad = FADE_HANDLE_SIZE + 4;
    if (showHandles) drawFadeHandles(ctx, x, y, w, fadeInPx, fadeOutPx, activeFadeEdge);
  }

  if (loopPeriod !== null) {
    drawLoopSeamNotches(ctx, x, y, w, h, durationTick, loopPeriod, pxPerTick, midi, swatch);
  }
  if (clip.muted) ctx.globalAlpha = 1;
  drawClipHeaderBadges(ctx, clip, midi, x, y, w, headerH, badgePad);
  ctx.restore();

  ctx.save();
  if (clip.muted) ctx.setLineDash([4, 3]);
  ctx.strokeStyle = swatch
    ? (selected && midi ? '#1b1f26' : swatch.hex)
    : midi
      ? selected ? '#1b1f26' : '#1e3f8f'
      : selected ? '#115e59' : '#0f766e';
  ctx.lineWidth = selected ? 2 : 1;
  ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1);
  ctx.restore();
}

function drawLoopSeamNotches(
  ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number,
  durationTick: number, loopPeriod: number, pxPerTick: number, midi: boolean, swatch: TrackColorSwatch | null,
): void {
  const periodPx = loopPeriod * pxPerTick;
  if (periodPx < 4) return;
  ctx.save();
  ctx.strokeStyle = midi ? 'rgba(255, 255, 255, 0.48)' : 'rgba(15, 118, 110, 0.48)';
  ctx.fillStyle = midi ? 'rgba(255, 255, 255, 0.92)' : (swatch?.hex ?? '#0f766e');
  ctx.lineWidth = 1;

  for (let k = 1; k <= 512 && k * loopPeriod < durationTick; k += 1) {
    const sx = Math.round(x + k * periodPx) + 0.5;
    if (sx < x + 2) continue;
    if (sx > x + w - 2) break;
    ctx.setLineDash([3, 3]);
    ctx.beginPath(); ctx.moveTo(sx, y + 5); ctx.lineTo(sx, y + h - 1); ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.moveTo(sx - 3.5, y); ctx.lineTo(sx + 3.5, y); ctx.lineTo(sx, y + 5);
    ctx.closePath();
    ctx.fill();
  }
  ctx.restore();
}

function drawSingleFadeWedge(
  ctx: CanvasRenderingContext2D, startX: number, topY: number, spanW: number,
  clipH: number, curve: string | null | undefined, fadeOut: boolean,
): void {
  if (spanW < 0.5) return;
  const steps = Math.max(8, Math.min(48, Math.ceil(spanW / 3)));
  const sampleY = (u: number): number => topY + (1 - evaluateFadeCurve(curve, fadeOut ? 1 - u : u)) * clipH;

  ctx.beginPath();
  ctx.moveTo(startX, topY);
  ctx.lineTo(startX + spanW, topY);
  for (let i = steps; i >= 0; i -= 1) ctx.lineTo(startX + (i / steps) * spanW, sampleY(i / steps));
  ctx.closePath();
  ctx.fill();

  ctx.beginPath();
  for (let i = 0; i <= steps; i += 1) {
    const u = i / steps;
    if (i === 0) ctx.moveTo(startX + u * spanW, sampleY(u));
    else ctx.lineTo(startX + u * spanW, sampleY(u));
  }
  ctx.stroke();
}

function drawAudioFadeWedges(
  ctx: CanvasRenderingContext2D, clip: ClipDto, x: number, y: number, w: number, h: number,
  fadeInPx: number, fadeOutPx: number, selected: boolean,
): void {
  ctx.fillStyle = selected ? 'rgba(15, 118, 110, 0.28)' : 'rgba(15, 118, 110, 0.2)';
  ctx.strokeStyle = selected ? '#115e59' : '#0f766e';
  ctx.lineWidth = 1.5;
  drawSingleFadeWedge(ctx, x, y, fadeInPx, h, clip.fade_in_curve, false);
  drawSingleFadeWedge(ctx, x + w - fadeOutPx, y, fadeOutPx, h, clip.fade_out_curve, true);
}

function drawFadeHandles(
  ctx: CanvasRenderingContext2D, x: number, y: number, w: number,
  fadeInPx: number, fadeOutPx: number, activeEdge: FadeEdge | null,
): void {
  const { inLeft, outLeft } = fadeHandlePositions(x, w, fadeInPx, fadeOutPx);
  const drawOne = (left: number, edge: FadeEdge): void => {
    const active = activeEdge === edge;
    ctx.fillStyle = active ? '#0284c7' : '#ffffff';
    ctx.strokeStyle = active ? '#0369a1' : '#0f766e';
    ctx.lineWidth = 1;
    ctx.fillRect(left + 0.5, y + 0.5, FADE_HANDLE_SIZE - 1, FADE_HANDLE_SIZE - 1);
    ctx.strokeRect(left + 0.5, y + 0.5, FADE_HANDLE_SIZE - 1, FADE_HANDLE_SIZE - 1);
    ctx.fillStyle = active ? '#ffffff' : 'rgba(15, 118, 110, 0.72)';
    ctx.beginPath();
    ctx.moveTo(left + 1.5, y + 1.5);
    ctx.lineTo(left + FADE_HANDLE_SIZE - 1.5, y + 1.5);
    ctx.lineTo(edge === 'fade-in' ? left + 1.5 : left + FADE_HANDLE_SIZE - 1.5, y + FADE_HANDLE_SIZE - 1.5);
    ctx.closePath();
    ctx.fill();
  };
  drawOne(inLeft, 'fade-in');
  drawOne(outLeft, 'fade-out');
}

function drawMidiMiniNotes(
  ctx: CanvasRenderingContext2D, clip: ClipDto, durationTick: number, loopPeriod: number | null,
  clipX: number, bodyY: number, clipW: number, bodyH: number, pxPerTick: number,
): void {
  if (clip.notes.length === 0 || bodyH <= 4) return;
  let minP = 127;
  let maxP = 0;
  let hasNote = false;
  for (const n of clip.notes) {
    if (loopPeriod !== null && (n.start_tick < 0 || n.start_tick >= loopPeriod)) continue;
    hasNote = true;
    if (n.pitch < minP) minP = n.pitch;
    if (n.pitch > maxP) maxP = n.pitch;
  }
  if (!hasNote) return;
  const span = Math.max(12, maxP - minP + 2);

  if (loopPeriod !== null) {
    for (let iterStart = 0, guard = 0; iterStart < durationTick && guard < 512; iterStart += loopPeriod, guard += 1) {
      const iterEnd = Math.min(iterStart + loopPeriod, durationTick);
      ctx.fillStyle = iterStart === 0 ? 'rgba(255, 255, 255, 0.94)' : 'rgba(255, 255, 255, 0.72)';
      for (const note of clip.notes) {
        if (note.start_tick < 0 || note.start_tick >= loopPeriod) continue;
        const relStart = iterStart + note.start_tick;
        if (relStart >= iterEnd) continue;
        const relEnd = Math.min(relStart + note.duration_tick, iterEnd);
        if (relEnd <= relStart) continue;
        const nx = clipX + relStart * pxPerTick;
        if (nx > clipX + clipW) continue;
        const nw = Math.max(2, (relEnd - relStart) * pxPerTick);
        const ny = bodyY + (1 - (note.pitch - minP) / span) * Math.max(0, bodyH - 3);
        ctx.fillRect(nx, ny, Math.min(nw, clipX + clipW - nx), 2.5);
      }
    }
    return;
  }

  ctx.fillStyle = 'rgba(255, 255, 255, 0.92)';
  for (const note of clip.notes) {
    const nx = clipX + note.start_tick * pxPerTick;
    if (nx > clipX + clipW) continue;
    const nw = Math.max(2, note.duration_tick * pxPerTick);
    const ny = bodyY + (1 - (note.pitch - minP) / span) * Math.max(0, bodyH - 3);
    ctx.fillRect(nx, ny, nw, 2.5);
  }
}

function drawClipHeaderBadges(
  ctx: CanvasRenderingContext2D, clip: ClipDto, midi: boolean,
  clipX: number, clipY: number, clipW: number, headerH: number, rightPad: number,
): void {
  if (clipW < 34) return;
  const badges: Array<{ text: string; bg: string; border: string; fg: string }> = [];
  if (!midi) {
    const rate = Number.isFinite(clip.playback_rate) ? clip.playback_rate : 1;
    const pitch = Number.isFinite(clip.pitch_semitones) ? clip.pitch_semitones : 0;
    if (clip.reversed) badges.push({ text: 'REV', bg: '#fef3c7', border: '#d97706', fg: '#92400e' });
    if (Math.abs(rate - 1) > 0.005) {
      badges.push({ text: `${rate.toFixed(2).replace(/\.?0+$/, '')}×`, bg: '#ffffff', border: '#0f766e', fg: '#0f766e' });
    }
    if (Math.abs(pitch) > 0.05) {
      const sign = pitch > 0 ? '+' : '';
      badges.push({ text: `${sign}${pitch.toFixed(1).replace(/\.0$/, '')}st`, bg: '#e4eaf6', border: '#2f5fd0', fg: '#1e3f8f' });
    }
  }
  if (clip.loop_enabled) {
    badges.push(midi
      ? { text: 'LOOP', bg: 'rgba(255, 255, 255, 0.18)', border: 'rgba(255, 255, 255, 0.65)', fg: '#ffffff' }
      : { text: 'LOOP', bg: '#e4eaf6', border: '#2f5fd0', fg: '#1e3f8f' });
  }
  if (clip.muted) badges.push({ text: 'MUTE', bg: '#fff7ed', border: '#ea580c', fg: '#c2410c' });
  if (badges.length === 0) return;

  ctx.font = `700 8.5px ${MONO_FONT}`;
  ctx.textBaseline = 'middle';
  const pillH = Math.min(11, headerH - 4);
  const pillY = clipY + Math.floor((headerH - pillH) / 2);
  let cursorX = clipX + clipW - rightPad;
  for (let i = badges.length - 1; i >= 0; i -= 1) {
    const b = badges[i];
    const pillW = Math.ceil(ctx.measureText(b.text).width) + 6;
    const pillX = cursorX - pillW;
    if (pillX < clipX + 24) break;
    ctx.fillStyle = b.bg;
    ctx.fillRect(pillX, pillY, pillW, pillH);
    ctx.strokeStyle = b.border;
    ctx.lineWidth = 1;
    ctx.strokeRect(pillX + 0.5, pillY + 0.5, pillW - 1, pillH - 1);
    ctx.fillStyle = b.fg;
    ctx.fillText(b.text, pillX + 3, pillY + pillH / 2 + 0.5);
    cursorX = pillX - 3;
  }
}

function drawAudioStereoWaveform(
  ctx: CanvasRenderingContext2D, project: ProjectSnapshotDto, clip: ClipDto, durationTick: number,
  clipX: number, bodyY: number, clipW: number, bodyH: number, requestTile: WaveformTileRequester,
): void {
  if (!clip.asset_id || clipW < 4 || bodyH < 10) return;
  const asset = project.assets.find((item) => item.id === clip.asset_id);
  const sampleRate = asset?.sample_rate ?? project.sample_rate;
  const clipFrames = Math.max(1, tickToFrame(durationTick, project.tempo_bpm, sampleRate));
  const rate = Number.isFinite(clip.playback_rate) && clip.playback_rate > 0
    ? Math.min(4, Math.max(0.25, clip.playback_rate)) : 1;
  const sourceSpanFrames = Math.max(1, Math.round(clipFrames * rate));
  const offsetFrames = clip.source_offset_frames ?? 0;
  const level = pickMipmapLevel(sourceSpanFrames / Math.max(1, clipW));
  const spb = WAVEFORM_MIPMAP_LEVELS[level];
  const requestedBins = Math.max(1, Math.ceil(sourceSpanFrames / spb));
  const tile = requestTile(clip.asset_id, level, Math.floor(offsetFrames / spb), Math.min(2048, Math.max(8, requestedBins)));
  if (!tile || tile.max_left.length === 0) return;

  const halfH = bodyH / 2;
  const leftCenter = bodyY + halfH * 0.5;
  const rightCenter = bodyY + halfH * 1.5;
  const ampScale = halfH * 0.45;
  const available = Math.min(tile.max_left.length, tile.min_left.length, tile.max_right.length, tile.min_right.length);
  const count = Math.min(available, requestedBins);
  if (count <= 0) return;
  const drawW = clipW * (count / Math.max(count, Math.min(2048, requestedBins)));
  const reversed = Boolean(clip.reversed);
  const colStep = Math.max(1, Math.floor(count / Math.max(1, drawW)));
  const colW = Math.max(1, drawW / (count / colStep));

  ctx.strokeStyle = 'rgba(15, 118, 110, 0.22)';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(clipX, Math.round(leftCenter) + 0.5); ctx.lineTo(clipX + clipW, Math.round(leftCenter) + 0.5);
  ctx.moveTo(clipX, Math.round(rightCenter) + 0.5); ctx.lineTo(clipX + clipW, Math.round(rightCenter) + 0.5);
  ctx.stroke();

  const drawChannel = (color: string, center: number, maxArr: number[], minArr: number[]): void => {
    ctx.fillStyle = color;
    for (let i = 0; i < count; i += colStep) {
      const srcIdx = reversed ? count - 1 - i : i;
      const top = center - maxArr[srcIdx] * ampScale;
      const bot = center - minArr[srcIdx] * ampScale;
      ctx.fillRect(clipX + (i / count) * drawW, top, colW, Math.max(1, bot - top));
    }
  };
  drawChannel('#0f766e', leftCenter, tile.max_left, tile.min_left);
  drawChannel('#0d9488', rightCenter, tile.max_right, tile.min_right);
}
