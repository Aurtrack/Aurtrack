// 时间线片段绘制子模块：MIDI 钴蓝片段（白色缩略音符）与音频青绿片段（双声道 L/R 立体声 Mipmap 波形）。

import type { ClipDto, ProjectSnapshotDto, WaveformTileDto } from '../bindings';
import {
  WAVEFORM_MIPMAP_LEVELS,
  pickMipmapLevel,
  tickToFrame,
  tickToX,
} from '../math/timelineMath';
import { isMidiClip } from '../stores/dawHelpers';
import { evaluateFadeCurve } from '../stores/dawMidiFreeze';

const SANS_FONT = '"Bahnschrift", "Segoe UI", "Microsoft YaHei", sans-serif';
const MONO_FONT = '"Cascadia Mono", Consolas, monospace';
export const FADE_HANDLE_SIZE = 8;
const MIN_FADE_HANDLE_CLIP_W = 20;

export type FadeEdge = 'fade-in' | 'fade-out';

export interface FadeHandleHit {
  clip: ClipDto;
  edge: FadeEdge;
}

export interface TimelineFadePreview {
  trackId: string;
  clipId: string;
  edge: FadeEdge;
  frames: number;
}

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
  activeFadeEdge?: FadeEdge | null;
  fadeInFrames?: number;
  fadeOutFrames?: number;
  requestTile: (
    assetId: string,
    level: number,
    startBin: number,
    count: number,
  ) => WaveformTileDto | null;
}

/** 计算单个片段在时间线画布上的绘制矩形（绘制与淡变手柄命中共用唯一来源）。 */
export function clipRect(
  startTick: number,
  durationTick: number,
  laneTop: number,
  clipAreaHeight: number,
  pxPerTick: number,
  scrollX: number,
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

function fadeHandlePositions(
  x: number,
  w: number,
  fadeInPx: number,
  fadeOutPx: number,
): { inLeft: number; outLeft: number } {
  const half = FADE_HANDLE_SIZE / 2;
  const maxLeft = x + Math.max(0, w - FADE_HANDLE_SIZE);
  return {
    inLeft: Math.max(x, Math.min(maxLeft, x + fadeInPx - half)),
    outLeft: Math.max(x, Math.min(maxLeft, x + w - fadeOutPx - half)),
  };
}

function resolveFadePixels(
  clip: ClipDto,
  durationTick: number,
  clipW: number,
  project: ProjectSnapshotDto,
  fadeInOverride?: number,
  fadeOutOverride?: number,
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
  clips: readonly ClipDto[],
  project: ProjectSnapshotDto,
  pointerX: number,
  pointerY: number,
  laneTop: number,
  clipAreaHeight: number,
  pxPerTick: number,
  scrollX: number,
  fadePreview?: TimelineFadePreview | null,
): FadeHandleHit | null {
  for (let i = clips.length - 1; i >= 0; i -= 1) {
    const clip = clips[i];
    if (isMidiClip(clip)) continue;
    const { x, y, w } = clipRect(
      clip.start_tick, clip.duration_tick, laneTop, clipAreaHeight, pxPerTick, scrollX,
    );
    if (w < MIN_FADE_HANDLE_CLIP_W || pointerY < y || pointerY > y + FADE_HANDLE_SIZE) continue;
    const previewIn = fadePreview?.clipId === clip.id && fadePreview.edge === 'fade-in'
      ? fadePreview.frames : undefined;
    const previewOut = fadePreview?.clipId === clip.id && fadePreview.edge === 'fade-out'
      ? fadePreview.frames : undefined;
    const { fadeInPx, fadeOutPx } = resolveFadePixels(
      clip, clip.duration_tick, w, project, previewIn, previewOut,
    );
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

/** 绘制单个蓝图风格片段（MIDI 为深钴蓝配白色音符条，音频为青绿框配双声道高对比波形）。 */
export function drawTimelineClip(args: DrawClipArgs): void {
  const {
    ctx, project, clip, startTick, durationTick, laneTop, clipAreaHeight,
    pxPerTick, scrollX, selected, frozen = false, hovered = false,
    activeFadeEdge = null, fadeInFrames, fadeOutFrames, requestTile,
  } = args;

  const { x, y, w, h } = clipRect(startTick, durationTick, laneTop, clipAreaHeight, pxPerTick, scrollX);
  const headerH = 15;
  const midi = isMidiClip(clip);

  ctx.save();
  ctx.beginPath();
  ctx.rect(x, y, w, h);
  ctx.fillStyle = midi
    ? selected ? '#1e3f8f' : '#2f5fd0'
    : selected ? '#d9f0ec' : '#e6f4f1';
  ctx.fill();
  ctx.clip();

  if (!midi) {
    ctx.fillStyle = selected ? 'rgba(15, 118, 110, 0.22)' : 'rgba(15, 118, 110, 0.12)';
    ctx.fillRect(x, y, w, headerH);
  }
  ctx.fillStyle = midi ? '#ffffff' : '#0f766e';
  ctx.font = `600 10px ${SANS_FONT}`;
  ctx.textBaseline = 'middle';
  ctx.fillText(clip.name, x + 5, y + headerH / 2 + 0.5);

  if (midi) {
    drawMidiMiniNotes(ctx, clip, x, y + headerH + 2, w, h - headerH - 4, pxPerTick);
  } else {
    if (clip.asset_id) {
      drawAudioStereoWaveform(
        ctx, project, clip, durationTick, x, y + headerH + 1, w, h - headerH - 2, requestTile,
      );
    }
    const { fadeInPx, fadeOutPx } = resolveFadePixels(
      clip, durationTick, w, project, fadeInFrames, fadeOutFrames,
    );
    drawAudioFadeWedges(ctx, clip, x, y, w, h, fadeInPx, fadeOutPx, selected);
    const showHandles = !frozen && w >= MIN_FADE_HANDLE_CLIP_W && (hovered || selected || activeFadeEdge !== null);
    const badgePad = showHandles && fadeOutPx < FADE_HANDLE_SIZE + 4 ? FADE_HANDLE_SIZE + 4 : 3;
    drawAudioEditBadges(ctx, clip, x, y, w, headerH, badgePad);
    if (showHandles) drawFadeHandles(ctx, x, y, w, fadeInPx, fadeOutPx, activeFadeEdge);
  }
  ctx.restore();

  ctx.strokeStyle = midi
    ? selected ? '#1b1f26' : '#1e3f8f'
    : selected ? '#115e59' : '#0f766e';
  ctx.lineWidth = selected ? 2 : 1;
  ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1);
}

function drawSingleFadeWedge(
  ctx: CanvasRenderingContext2D,
  startX: number,
  topY: number,
  spanW: number,
  clipH: number,
  curve: string | null | undefined,
  fadeOut: boolean,
): void {
  if (spanW < 0.5) return;
  const steps = Math.max(8, Math.min(48, Math.ceil(spanW / 3)));
  const sampleY = (u: number): number =>
    topY + (1 - evaluateFadeCurve(curve, fadeOut ? 1 - u : u)) * clipH;

  ctx.beginPath();
  ctx.moveTo(startX, topY);
  ctx.lineTo(startX + spanW, topY);
  for (let i = steps; i >= 0; i -= 1) {
    const u = i / steps;
    ctx.lineTo(startX + u * spanW, sampleY(u));
  }
  ctx.closePath();
  ctx.fill();

  ctx.beginPath();
  for (let i = 0; i <= steps; i += 1) {
    const u = i / steps;
    const px = startX + u * spanW;
    if (i === 0) ctx.moveTo(px, sampleY(u));
    else ctx.lineTo(px, sampleY(u));
  }
  ctx.stroke();
}

function drawAudioFadeWedges(
  ctx: CanvasRenderingContext2D,
  clip: ClipDto,
  x: number,
  y: number,
  w: number,
  h: number,
  fadeInPx: number,
  fadeOutPx: number,
  selected: boolean,
): void {
  ctx.fillStyle = selected ? 'rgba(15, 118, 110, 0.28)' : 'rgba(15, 118, 110, 0.2)';
  ctx.strokeStyle = selected ? '#115e59' : '#0f766e';
  ctx.lineWidth = 1.5;
  drawSingleFadeWedge(ctx, x, y, fadeInPx, h, clip.fade_in_curve, false);
  drawSingleFadeWedge(ctx, x + w - fadeOutPx, y, fadeOutPx, h, clip.fade_out_curve, true);
}

function drawFadeHandles(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  fadeInPx: number,
  fadeOutPx: number,
  activeEdge: FadeEdge | null,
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
    if (edge === 'fade-in') {
      ctx.moveTo(left + 1.5, y + 1.5);
      ctx.lineTo(left + FADE_HANDLE_SIZE - 1.5, y + 1.5);
      ctx.lineTo(left + 1.5, y + FADE_HANDLE_SIZE - 1.5);
    } else {
      ctx.moveTo(left + 1.5, y + 1.5);
      ctx.lineTo(left + FADE_HANDLE_SIZE - 1.5, y + 1.5);
      ctx.lineTo(left + FADE_HANDLE_SIZE - 1.5, y + FADE_HANDLE_SIZE - 1.5);
    }
    ctx.closePath();
    ctx.fill();
  };
  drawOne(inLeft, 'fade-in');
  drawOne(outLeft, 'fade-out');
}

function drawMidiMiniNotes(
  ctx: CanvasRenderingContext2D,
  clip: ClipDto,
  clipX: number,
  bodyY: number,
  clipW: number,
  bodyH: number,
  pxPerTick: number,
): void {
  if (clip.notes.length === 0 || bodyH <= 4) return;
  let minP = 127;
  let maxP = 0;
  for (const n of clip.notes) {
    if (n.pitch < minP) minP = n.pitch;
    if (n.pitch > maxP) maxP = n.pitch;
  }
  const span = Math.max(12, maxP - minP + 2);
  ctx.fillStyle = 'rgba(255, 255, 255, 0.92)';
  for (const note of clip.notes) {
    const nx = clipX + note.start_tick * pxPerTick;
    if (nx > clipX + clipW) continue;
    const nw = Math.max(2, note.duration_tick * pxPerTick);
    const norm = (note.pitch - minP) / span;
    const ny = bodyY + (1 - norm) * Math.max(0, bodyH - 3);
    ctx.fillRect(nx, ny, nw, 2.5);
  }
}

function drawAudioEditBadges(
  ctx: CanvasRenderingContext2D,
  clip: ClipDto,
  clipX: number,
  clipY: number,
  clipW: number,
  headerH: number,
  rightPad: number,
): void {
  if (clipW < 34) return;
  const badges: Array<{ text: string; bg: string; border: string; fg: string }> = [];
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
  ctx: CanvasRenderingContext2D,
  project: ProjectSnapshotDto,
  clip: ClipDto,
  durationTick: number,
  clipX: number,
  bodyY: number,
  clipW: number,
  bodyH: number,
  requestTile: (assetId: string, level: number, startBin: number, count: number) => WaveformTileDto | null,
): void {
  if (!clip.asset_id || clipW < 4 || bodyH < 10) return;
  const asset = project.assets.find((item) => item.id === clip.asset_id);
  const sampleRate = asset?.sample_rate ?? project.sample_rate;
  const clipFrames = Math.max(1, tickToFrame(durationTick, project.tempo_bpm, sampleRate));
  const rate = Number.isFinite(clip.playback_rate) && clip.playback_rate > 0
    ? Math.min(4, Math.max(0.25, clip.playback_rate)) : 1;
  const sourceSpanFrames = Math.max(1, Math.round(clipFrames * rate));
  const offsetFrames = clip.source_offset_frames ?? 0;
  const framesPerPx = sourceSpanFrames / Math.max(1, clipW);
  const level = pickMipmapLevel(framesPerPx);
  const spb = WAVEFORM_MIPMAP_LEVELS[level];
  const startBin = Math.floor(offsetFrames / spb);
  const requestedBins = Math.max(1, Math.ceil(sourceSpanFrames / spb));
  const binCount = Math.min(2048, Math.max(8, requestedBins));
  const tile = requestTile(clip.asset_id, level, startBin, binCount);
  if (!tile || tile.max_left.length === 0) return;

  const halfH = bodyH / 2;
  const leftCenter = bodyY + halfH * 0.5;
  const rightCenter = bodyY + halfH * 1.5;
  const ampScale = halfH * 0.45;
  const available = Math.min(
    tile.max_left.length, tile.min_left.length, tile.max_right.length, tile.min_right.length,
  );
  const count = Math.min(available, requestedBins);
  if (count <= 0) return;
  const spanBins = Math.max(count, Math.min(2048, requestedBins));
  const drawW = clipW * (count / spanBins);
  const reversed = Boolean(clip.reversed);
  const colStep = Math.max(1, Math.floor(count / Math.max(1, drawW)));
  const colW = Math.max(1, drawW / (count / colStep));

  ctx.strokeStyle = 'rgba(15, 118, 110, 0.22)';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(clipX, Math.round(leftCenter) + 0.5);
  ctx.lineTo(clipX + clipW, Math.round(leftCenter) + 0.5);
  ctx.moveTo(clipX, Math.round(rightCenter) + 0.5);
  ctx.lineTo(clipX + clipW, Math.round(rightCenter) + 0.5);
  ctx.stroke();

  ctx.fillStyle = '#0f766e';
  for (let i = 0; i < count; i += colStep) {
    const srcIdx = reversed ? count - 1 - i : i;
    const px = clipX + (i / count) * drawW;
    const topL = leftCenter - tile.max_left[srcIdx] * ampScale;
    const botL = leftCenter - tile.min_left[srcIdx] * ampScale;
    ctx.fillRect(px, topL, colW, Math.max(1, botL - topL));
  }
  ctx.fillStyle = '#0d9488';
  for (let i = 0; i < count; i += colStep) {
    const srcIdx = reversed ? count - 1 - i : i;
    const px = clipX + (i / count) * drawW;
    const topR = rightCenter - tile.max_right[srcIdx] * ampScale;
    const botR = rightCenter - tile.min_right[srcIdx] * ampScale;
    ctx.fillRect(px, topR, colW, Math.max(1, botR - topR));
  }
}
