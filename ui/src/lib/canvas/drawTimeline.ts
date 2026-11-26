// 时间线 DPR 感知 Canvas 绘制器：小节标尺、循环高亮区、视口裁剪轨面、MIDI 缩略音符、立体声波形瓦片与播放头。

import type { ClipDto, ProjectSnapshotDto, TrackDto, WaveformTileDto } from '../bindings';
import { isMidiClip } from '../stores/dawHelpers';
import {
  WAVEFORM_MIPMAP_LEVELS,
  pickMipmapLevel,
  tickToFrame,
  tickToX,
  ticksPerBar,
  ticksPerBeat,
  visibleTickRange,
  visibleTrackRange,
} from '../math/timelineMath';

export interface TimelineDragPreview {
  trackId: string;
  clipId: string;
  startTick: number;
  durationTick: number;
}

export interface TimelineRenderParams {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  project: ProjectSnapshotDto;
  pxPerTick: number;
  scrollX: number;
  scrollY: number;
  rowHeight: number;
  rulerHeight: number;
  playheadTick: number;
  selectedTrackId: string | null;
  selectedClipId: string | null;
  dragPreview: TimelineDragPreview | null;
  requestTile: (assetId: string, level: number, startBin: number, count: number) => WaveformTileDto | null;
}

/** 绘制完整时间线视口（标尺 + 可见轨道 + 可见片段 + 播放头）。 */
export function drawTimelineCanvas(params: TimelineRenderParams): void {
  const {
    ctx,
    width,
    height,
    project,
    pxPerTick,
    scrollX,
    scrollY,
    rowHeight,
    rulerHeight,
    playheadTick,
    selectedTrackId,
    selectedClipId,
    dragPreview,
    requestTile,
  } = params;

  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = '#14161a';
  ctx.fillRect(0, 0, width, height);

  const barTicks = ticksPerBar(project.time_sig_num, project.time_sig_den);
  const beatTicks = ticksPerBeat(project.time_sig_den);
  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 64);

  drawGridAndTracks(
    ctx,
    width,
    height,
    project.tracks,
    selectedTrackId,
    startTick,
    endTick,
    barTicks,
    beatTicks,
    pxPerTick,
    scrollX,
    scrollY,
    rowHeight,
    rulerHeight,
  );

  // 裁剪轨道区域绘制片段，防止滚出顶部标尺。
  ctx.save();
  ctx.beginPath();
  ctx.rect(0, rulerHeight, width, Math.max(0, height - rulerHeight));
  ctx.clip();

  const { startIndex, endIndex } = visibleTrackRange(
    scrollY,
    Math.max(0, height - rulerHeight),
    rowHeight,
    project.tracks.length,
  );

  for (let i = startIndex; i < endIndex; i += 1) {
    const track = project.tracks[i];
    const laneTop = rulerHeight + i * rowHeight - scrollY;
    for (const clip of track.clips) {
      const activeDrag =
        dragPreview && dragPreview.clipId === clip.id ? dragPreview : null;
      const start = activeDrag ? activeDrag.startTick : clip.start_tick;
      const duration = activeDrag ? activeDrag.durationTick : clip.duration_tick;
      if (start + duration < startTick || start > endTick) {
        continue;
      }
      drawClip({
        ctx,
        project,
        clip,
        startTick: start,
        durationTick: duration,
        laneTop,
        rowHeight,
        pxPerTick,
        scrollX,
        selected: clip.id === selectedClipId,
        requestTile,
      });
    }
  }
  ctx.restore();

  drawRuler(ctx, width, project, startTick, endTick, barTicks, beatTicks, pxPerTick, scrollX, rulerHeight);
  drawPlayhead(ctx, height, rulerHeight, playheadTick, pxPerTick, scrollX);
}

function drawGridAndTracks(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  tracks: readonly TrackDto[],
  selectedTrackId: string | null,
  startTick: number,
  endTick: number,
  barTicks: number,
  beatTicks: number,
  pxPerTick: number,
  scrollX: number,
  scrollY: number,
  rowHeight: number,
  rulerHeight: number,
): void {
  const { startIndex, endIndex } = visibleTrackRange(
    scrollY,
    Math.max(0, height - rulerHeight),
    rowHeight,
    tracks.length,
  );
  for (let i = startIndex; i < endIndex; i += 1) {
    const top = rulerHeight + i * rowHeight - scrollY;
    const isSel = tracks[i].id === selectedTrackId;
    ctx.fillStyle = isSel ? '#1c2029' : i % 2 === 0 ? '#15181d' : '#171a20';
    ctx.fillRect(0, top, width, rowHeight);
    ctx.strokeStyle = '#252a34';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, top + rowHeight - 0.5);
    ctx.lineTo(width, top + rowHeight - 0.5);
    ctx.stroke();
  }

  // 绘制垂直拍线与小节线（按缩放级别自动省略过密拍线）。
  const showBeats = beatTicks * pxPerTick >= 14;
  const step = showBeats ? beatTicks : barTicks;
  const firstTick = Math.floor(startTick / step) * step;
  for (let t = firstTick; t <= endTick; t += step) {
    const x = Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5;
    const isBar = t % barTicks === 0;
    ctx.strokeStyle = isBar ? '#2e3440' : '#1f232c';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(x, rulerHeight);
    ctx.lineTo(x, height);
    ctx.stroke();
  }
}

function drawRuler(
  ctx: CanvasRenderingContext2D,
  width: number,
  project: ProjectSnapshotDto,
  startTick: number,
  endTick: number,
  barTicks: number,
  beatTicks: number,
  pxPerTick: number,
  scrollX: number,
  rulerHeight: number,
): void {
  ctx.fillStyle = '#1b1e24';
  ctx.fillRect(0, 0, width, rulerHeight);

  // 循环区间高亮指示条。
  const loopX1 = tickToX(project.loop_start_tick, pxPerTick, scrollX);
  const loopX2 = tickToX(project.loop_end_tick, pxPerTick, scrollX);
  if (loopX2 > 0 && loopX1 < width) {
    ctx.fillStyle = project.loop_enabled
      ? 'rgba(240, 165, 0, 0.24)'
      : 'rgba(148, 163, 184, 0.1)';
    ctx.fillRect(Math.max(0, loopX1), 0, Math.min(width, loopX2) - Math.max(0, loopX1), 6);
    if (project.loop_enabled) {
      ctx.fillStyle = '#f0a500';
      ctx.fillRect(Math.max(0, loopX1), 0, Math.min(width, loopX2) - Math.max(0, loopX1), 2);
    }
  }

  ctx.strokeStyle = '#2e3440';
  ctx.beginPath();
  ctx.moveTo(0, rulerHeight - 0.5);
  ctx.lineTo(width, rulerHeight - 0.5);
  ctx.stroke();

  const firstBar = Math.floor(startTick / barTicks) * barTicks;
  ctx.font = '600 10px "JetBrains Mono", Consolas, monospace';
  ctx.textBaseline = 'middle';
  for (let t = firstBar; t <= endTick + barTicks; t += barTicks) {
    const x = Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5;
    const barNum = Math.floor(t / barTicks) + 1;
    ctx.strokeStyle = '#475166';
    ctx.beginPath();
    ctx.moveTo(x, 8);
    ctx.lineTo(x, rulerHeight);
    ctx.stroke();
    ctx.fillStyle = '#a2adbe';
    ctx.fillText(String(barNum), x + 4, rulerHeight * 0.56);

    if (beatTicks * pxPerTick >= 22) {
      for (let b = 1; b < project.time_sig_num; b += 1) {
        const bx = Math.round(tickToX(t + b * beatTicks, pxPerTick, scrollX)) + 0.5;
        ctx.strokeStyle = '#333a48';
        ctx.beginPath();
        ctx.moveTo(bx, rulerHeight - 6);
        ctx.lineTo(bx, rulerHeight);
        ctx.stroke();
      }
    }
  }
}

function drawClip(args: {
  ctx: CanvasRenderingContext2D;
  project: ProjectSnapshotDto;
  clip: ClipDto;
  startTick: number;
  durationTick: number;
  laneTop: number;
  rowHeight: number;
  pxPerTick: number;
  scrollX: number;
  selected: boolean;
  requestTile: (assetId: string, level: number, startBin: number, count: number) => WaveformTileDto | null;
}): void {
  const { ctx, project, clip, startTick, durationTick, laneTop, rowHeight, pxPerTick, scrollX, selected, requestTile } = args;
  const x = tickToX(startTick, pxPerTick, scrollX);
  const w = Math.max(8, durationTick * pxPerTick);
  const y = laneTop + 4;
  const h = rowHeight - 8;
  const headerH = 16;
  const midi = isMidiClip(clip);

  ctx.save();
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, 4);
  ctx.fillStyle = midi ? 'rgba(240, 165, 0, 0.14)' : 'rgba(56, 189, 248, 0.14)';
  ctx.fill();
  ctx.clip();

  // 片段标题栏。
  ctx.fillStyle = midi
    ? selected ? 'rgba(240, 165, 0, 0.45)' : 'rgba(240, 165, 0, 0.28)'
    : selected ? 'rgba(56, 189, 248, 0.45)' : 'rgba(56, 189, 248, 0.28)';
  ctx.fillRect(x, y, w, headerH);
  ctx.fillStyle = '#f3f6fb';
  ctx.font = '600 10px Inter, "Segoe UI", sans-serif';
  ctx.textBaseline = 'middle';
  ctx.fillText(clip.name, x + 6, y + headerH / 2);

  if (midi) {
    drawMidiMiniNotes(ctx, clip, x, y + headerH + 2, w, h - headerH - 4, pxPerTick);
  } else if (clip.asset_id) {
    drawAudioStereoWaveform(ctx, project, clip, durationTick, x, y + headerH + 1, w, h - headerH - 2, requestTile);
  }
  ctx.restore();

  ctx.strokeStyle = selected
    ? midi ? '#f0a500' : '#38bdf8'
    : midi ? 'rgba(240, 165, 0, 0.55)' : 'rgba(56, 189, 248, 0.55)';
  ctx.lineWidth = selected ? 1.5 : 1;
  ctx.beginPath();
  ctx.roundRect(x + 0.5, y + 0.5, w - 1, h - 1, 4);
  ctx.stroke();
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
  ctx.fillStyle = '#fbbf24';
  for (const note of clip.notes) {
    const nx = clipX + note.start_tick * pxPerTick;
    if (nx > clipX + clipW) continue;
    const nw = Math.max(2, note.duration_tick * pxPerTick);
    const norm = (note.pitch - minP) / span;
    const ny = bodyY + (1 - norm) * (bodyH - 4);
    ctx.fillRect(nx, ny, nw, 3);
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
  const ampScale = halfH * 0.44;
  const bins = tile.max_left.length;
  const colStep = Math.max(1, Math.floor(bins / Math.max(1, clipW)));

  ctx.fillStyle = 'rgba(56, 189, 248, 0.72)';
  for (let i = 0; i < bins; i += colStep) {
    const px = clipX + (i / bins) * clipW;
    const topL = leftCenter - tile.max_left[i] * ampScale;
    const botL = leftCenter - tile.min_left[i] * ampScale;
    ctx.fillRect(px, topL, Math.max(1, clipW / (bins / colStep)), Math.max(1, botL - topL));

    const topR = rightCenter - tile.max_right[i] * ampScale;
    const botR = rightCenter - tile.min_right[i] * ampScale;
    ctx.fillRect(px, topR, Math.max(1, clipW / (bins / colStep)), Math.max(1, botR - topR));
  }
}

function drawPlayhead(
  ctx: CanvasRenderingContext2D,
  height: number,
  rulerHeight: number,
  playheadTick: number,
  pxPerTick: number,
  scrollX: number,
): void {
  const x = Math.round(tickToX(playheadTick, pxPerTick, scrollX)) + 0.5;
  if (x < -8 || x > ctx.canvas.width) return;
  ctx.fillStyle = '#f0a500';
  ctx.beginPath();
  ctx.moveTo(x - 5, 0);
  ctx.lineTo(x + 5, 0);
  ctx.lineTo(x, 8);
  ctx.closePath();
  ctx.fill();

  ctx.strokeStyle = '#f0a500';
  ctx.lineWidth = 1.5;
  ctx.beginPath();
  ctx.moveTo(x, rulerHeight - 16);
  ctx.lineTo(x, height);
  ctx.stroke();
}
