// 时间线片段绘制子模块：MIDI 钴蓝片段（白色缩略音符）与音频青绿片段（双声道 L/R 立体声 Mipmap 波形）。

import type { ClipDto, ProjectSnapshotDto, WaveformTileDto } from '../bindings';
import {
  WAVEFORM_MIPMAP_LEVELS,
  pickMipmapLevel,
  tickToFrame,
  tickToX,
} from '../math/timelineMath';
import { isMidiClip } from '../stores/dawHelpers';

const SANS_FONT = '"Bahnschrift", "Segoe UI", "Microsoft YaHei", sans-serif';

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
  requestTile: (
    assetId: string,
    level: number,
    startBin: number,
    count: number,
  ) => WaveformTileDto | null;
}

/** 绘制单个蓝图风格片段（MIDI 为深钴蓝配白色音符条，音频为青绿框配双声道高对比波形）。 */
export function drawTimelineClip(args: DrawClipArgs): void {
  const {
    ctx,
    project,
    clip,
    startTick,
    durationTick,
    laneTop,
    clipAreaHeight,
    pxPerTick,
    scrollX,
    selected,
    requestTile,
  } = args;

  const x = tickToX(startTick, pxPerTick, scrollX);
  const w = Math.max(8, durationTick * pxPerTick);
  const y = laneTop + 3;
  const h = Math.max(18, clipAreaHeight - 6);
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
  } else if (clip.asset_id) {
    drawAudioStereoWaveform(
      ctx,
      project,
      clip,
      durationTick,
      x,
      y + headerH + 1,
      w,
      h - headerH - 2,
      requestTile,
    );
  }
  ctx.restore();

  ctx.strokeStyle = midi
    ? selected ? '#1b1f26' : '#1e3f8f'
    : selected ? '#115e59' : '#0f766e';
  ctx.lineWidth = selected ? 2 : 1;
  ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1);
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

function drawAudioStereoWaveform(
  ctx: CanvasRenderingContext2D,
  project: ProjectSnapshotDto,
  clip: ClipDto,
  durationTick: number,
  clipX: number,
  bodyY: number,
  clipW: number,
  bodyH: number,
  requestTile: (
    assetId: string,
    level: number,
    startBin: number,
    count: number,
  ) => WaveformTileDto | null,
): void {
  if (!clip.asset_id || clipW < 4 || bodyH < 10) return;
  const asset = project.assets.find((item) => item.id === clip.asset_id);
  const sampleRate = asset?.sample_rate ?? project.sample_rate;
  const clipFrames = Math.max(1, tickToFrame(durationTick, project.tempo_bpm, sampleRate));
  const offsetFrames = clip.source_offset_frames ?? 0;
  const framesPerPx = clipFrames / Math.max(1, clipW);
  const level = pickMipmapLevel(framesPerPx);
  const spb = WAVEFORM_MIPMAP_LEVELS[level];
  const startBin = Math.floor(offsetFrames / spb);
  const binCount = Math.min(2048, Math.max(8, Math.ceil(clipFrames / spb)));
  const tile = requestTile(clip.asset_id, level, startBin, binCount);
  if (!tile || tile.max_left.length === 0) return;

  const halfH = bodyH / 2;
  const leftCenter = bodyY + halfH * 0.5;
  const rightCenter = bodyY + halfH * 1.5;
  const ampScale = halfH * 0.45;
  const bins = tile.max_left.length;
  const colStep = Math.max(1, Math.floor(bins / Math.max(1, clipW)));
  const colW = Math.max(1, clipW / (bins / colStep));

  ctx.strokeStyle = 'rgba(15, 118, 110, 0.22)';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(clipX, Math.round(leftCenter) + 0.5);
  ctx.lineTo(clipX + clipW, Math.round(leftCenter) + 0.5);
  ctx.moveTo(clipX, Math.round(rightCenter) + 0.5);
  ctx.lineTo(clipX + clipW, Math.round(rightCenter) + 0.5);
  ctx.stroke();

  ctx.fillStyle = '#0f766e';
  for (let i = 0; i < bins; i += colStep) {
    const px = clipX + (i / bins) * clipW;
    const topL = leftCenter - tile.max_left[i] * ampScale;
    const botL = leftCenter - tile.min_left[i] * ampScale;
    ctx.fillRect(px, topL, colW, Math.max(1, botL - topL));
  }
  ctx.fillStyle = '#0d9488';
  for (let i = 0; i < bins; i += colStep) {
    const px = clipX + (i / bins) * clipW;
    const topR = rightCenter - tile.max_right[i] * ampScale;
    const botR = rightCenter - tile.min_right[i] * ampScale;
    ctx.fillRect(px, topR, colW, Math.max(1, botR - topR));
  }
}
