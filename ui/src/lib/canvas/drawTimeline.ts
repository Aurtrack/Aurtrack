// 时间线 DPR 感知蓝图 Canvas 绘制器：小节标尺、可拖循环边界、内联轨道标签、片段编排与播放头。

import type { AutomationLaneDto, ProjectSnapshotDto, TrackDto, WaveformTileDto } from '../bindings';
import { computeBarLines, type RulerBarLine } from '../math/tempoMapMath';
import { visibleRows, type TimelineRowLayout } from '../math/timelineLayout';
import { tickToX, ticksPerBar, ticksPerBeat, visibleTickRange } from '../math/timelineMath';
import { isMidiTrack } from '../stores/dawHelpers';
import {
  drawAutomationLane,
  type AutomationLaneTone,
  type AutomationPointOverride,
  type AutomationPointRef,
} from './drawAutomation';
import { drawTimelineClip, type FadeEdge, type TimelineFadePreview } from './drawTimelineClips';
import { drawTimelineMarkers, type TimelineMarkerPreview } from './drawTimelineMarkers';

export interface TimelineDragPreview {
  trackId: string;
  clipId: string;
  startTick: number;
  durationTick: number;
}

export interface TimelineLoopPreview {
  startTick: number;
  endTick: number;
}

export interface TimelineRenderParams {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  project: ProjectSnapshotDto;
  pxPerTick: number;
  scrollX: number;
  scrollY: number;
  rulerHeight: number;
  rows: readonly TimelineRowLayout[];
  laneById: ReadonlyMap<string, AutomationLaneDto>;
  playheadTick: number;
  scrubbing: boolean;
  selectedTrackId: string | null;
  selectedClipId: string | null;
  hoveredClipId?: string | null;
  hoveredFade?: { clipId: string; edge: FadeEdge } | null;
  dragPreview: TimelineDragPreview | null;
  fadePreview?: TimelineFadePreview | null;
  loopPreview: TimelineLoopPreview | null;
  markerPreview?: TimelineMarkerPreview | null;
  hoveredMarkerId?: string | null;
  hoveredPoint: AutomationPointRef | null;
  draggedPoint: AutomationPointRef | null;
  livePointOverride: AutomationPointOverride | null;
  hoveredLaneId: string | null;
  emptyText: string;
  autoEmptyText: string;
  requestTile: (assetId: string, level: number, startBin: number, count: number) => WaveformTileDto | null;
}

export const LANE_LABEL_H = 16;
const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';
const SANS_FONT = '"Bahnschrift", "Segoe UI", "Microsoft YaHei", sans-serif';

/** 绘制完整瑞士制图蓝图风格时间线视口（背景网格 + 轨道片段 + 循环区 + 标尺 + 播放头）。 */
export function drawTimelineCanvas(params: TimelineRenderParams): void {
  const {
    ctx, width, height, project, pxPerTick, scrollX, scrollY, rulerHeight, rows, laneById,
    playheadTick, scrubbing, selectedTrackId, selectedClipId, hoveredClipId = null,
    hoveredFade = null, dragPreview, fadePreview = null, loopPreview,
    markerPreview = null, hoveredMarkerId = null,
    hoveredPoint, draggedPoint, livePointOverride, hoveredLaneId, emptyText, autoEmptyText, requestTile,
  } = params;

  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = '#f2f2ee';
  ctx.fillRect(0, 0, width, height);

  ctx.fillStyle = '#c4cad3';
  for (let gx = 12; gx < width; gx += 24) {
    for (let gy = rulerHeight + 12; gy < height; gy += 24) {
      ctx.fillRect(gx, gy, 1, 1);
    }
  }

  const barTicks = ticksPerBar(project.time_sig_num, project.time_sig_den);
  const beatTicks = ticksPerBeat(project.time_sig_den);
  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 64);
  const dynamicBars: RulerBarLine[] | null = (project.time_sig_events?.length ?? 0) > 0
    ? computeBarLines({
      baseBpm: project.tempo_bpm, baseNum: project.time_sig_num, baseDen: project.time_sig_den,
      sampleRate: project.sample_rate, tempoEvents: project.tempo_events, timeSigEvents: project.time_sig_events,
    }, endTick + barTicks)
    : null;
  const loopStart = loopPreview ? loopPreview.startTick : project.loop_start_tick;
  const loopEnd = loopPreview ? loopPreview.endTick : project.loop_end_tick;
  const loopActive = project.loop_enabled || loopPreview !== null;

  const visRows = visibleRows(rows, scrollY, Math.max(0, height - rulerHeight));
  const trackById = new Map(project.tracks.map((track) => [track.id, track]));

  drawGridAndTrackRows(
    ctx, width, height, visRows, project.tracks, laneById, selectedTrackId,
    startTick, endTick, barTicks, beatTicks, pxPerTick, scrollX, scrollY, rulerHeight, dynamicBars,
  );

  ctx.save();
  ctx.beginPath();
  ctx.rect(0, rulerHeight, width, Math.max(0, height - rulerHeight));
  ctx.clip();

  if (loopActive && loopEnd > loopStart) {
    const lx1 = Math.max(0, tickToX(loopStart, pxPerTick, scrollX));
    const lx2 = Math.min(width, tickToX(loopEnd, pxPerTick, scrollX));
    if (lx2 > lx1) {
      ctx.fillStyle = 'rgba(47, 95, 208, 0.08)';
      ctx.fillRect(lx1, rulerHeight, lx2 - lx1, height - rulerHeight);
    }
  }

  if (project.tracks.length === 0 && rows.length === 0) {
    ctx.fillStyle = '#5f6878';
    ctx.font = `11px ${MONO_FONT}`;
    ctx.textBaseline = 'top';
    ctx.fillText(emptyText, 14, rulerHeight + 16);
  } else {
    for (const row of visRows) {
      const laneTop = rulerHeight + row.top - scrollY;
      if (row.kind === 'automation') {
        const lane = laneById.get(row.laneId);
        if (!lane) continue;
        const tone: AutomationLaneTone = row.trackId
          ? (isMidiTrack(trackById.get(row.trackId)) ? 'midi' : 'audio')
          : row.busId ? 'bus' : 'master';
        drawAutomationLane({
          ctx, width, laneTop, laneHeight: row.height, lane, tone, pxPerTick, scrollX,
          hoveredPoint, draggedPoint, livePointOverride, hoveredLane: row.laneId === hoveredLaneId,
          emptyLabel: autoEmptyText, fillBackground: false, drawInlineLabel: false,
        });
        continue;
      }
      const track = project.tracks[row.trackIndex];
      if (!track) continue;
      drawInlineTrackHeader(ctx, width, laneTop, track, track.id === selectedTrackId);
      for (const clip of track.clips) {
        const activeDrag = dragPreview && dragPreview.clipId === clip.id ? dragPreview : null;
        const start = activeDrag ? activeDrag.startTick : clip.start_tick;
        const duration = activeDrag ? activeDrag.durationTick : clip.duration_tick;
        if (start + duration < startTick || start > endTick) continue;
        const activeFade = fadePreview && fadePreview.clipId === clip.id ? fadePreview : null;
        const activeFadeEdge = activeFade
          ? activeFade.edge
          : hoveredFade && hoveredFade.clipId === clip.id ? hoveredFade.edge : null;
        drawTimelineClip({
          ctx, project, clip, startTick: start, durationTick: duration,
          laneTop: laneTop + LANE_LABEL_H, clipAreaHeight: Math.max(24, row.height - LANE_LABEL_H),
          pxPerTick, scrollX, selected: clip.id === selectedClipId,
          frozen: track.frozen, hovered: clip.id === hoveredClipId, activeFadeEdge,
          fadeInFrames: activeFade?.edge === 'fade-in' ? activeFade.frames : undefined,
          fadeOutFrames: activeFade?.edge === 'fade-out' ? activeFade.frames : undefined,
          requestTile,
        });
      }
    }
  }

  if (loopActive && loopEnd > loopStart) {
    drawLoopGuides(ctx, width, height, rulerHeight, loopStart, loopEnd, pxPerTick, scrollX);
  }
  const markers = project.markers ?? [];
  drawTimelineMarkers(ctx, markers, {
    width, height, rulerHeight, pxPerTick, scrollX, markerPreview, hoveredMarkerId, layer: 'guides',
  });
  ctx.restore();

  drawRuler(
    ctx, width, project, loopStart, loopEnd, loopActive,
    startTick, endTick, barTicks, beatTicks, pxPerTick, scrollX, rulerHeight, dynamicBars,
  );
  drawTimelineMarkers(ctx, markers, {
    width, height, rulerHeight, pxPerTick, scrollX, markerPreview, hoveredMarkerId, layer: 'flags',
  });
  drawPlayhead(ctx, width, height, playheadTick, pxPerTick, scrollX, scrubbing);
}

const vline = (ctx: CanvasRenderingContext2D, x: number, y1: number, y2: number): void => {
  ctx.beginPath(); ctx.moveTo(x, y1); ctx.lineTo(x, y2); ctx.stroke();
};

function drawGridAndTrackRows(
  ctx: CanvasRenderingContext2D, width: number, height: number,
  visRows: readonly TimelineRowLayout[], tracks: readonly TrackDto[],
  laneById: ReadonlyMap<string, AutomationLaneDto>, selectedTrackId: string | null,
  startTick: number, endTick: number, barTicks: number, beatTicks: number,
  pxPerTick: number, scrollX: number, scrollY: number, rulerHeight: number,
  dynamicBars: readonly RulerBarLine[] | null,
): void {
  for (const row of visRows) {
    const top = rulerHeight + row.top - scrollY;
    if (row.kind === 'automation') {
      const lane = laneById.get(row.laneId);
      ctx.fillStyle = lane?.enabled === false ? '#efefef' : '#f6f7f9';
    } else {
      const isSel = row.trackId === selectedTrackId;
      ctx.fillStyle = isSel ? '#e4eaf6' : row.trackIndex % 2 === 0 ? '#ffffff' : '#f7f7f4';
    }
    ctx.fillRect(0, top, width, row.height);
    if (row.kind === 'track' && tracks[row.trackIndex]?.frozen) {
      ctx.fillStyle = 'rgba(2, 132, 199, 0.04)';
      ctx.fillRect(0, top, width, row.height);
    }

    ctx.strokeStyle = '#b8c0cb'; ctx.lineWidth = 1;
    ctx.beginPath(); ctx.moveTo(0, top + row.height - 0.5); ctx.lineTo(width, top + row.height - 0.5); ctx.stroke();
  }

  if (dynamicBars) {
    ctx.lineWidth = 1;
    for (let i = 0; i < dynamicBars.length; i += 1) {
      const bar = dynamicBars[i];
      const nextTick = i + 1 < dynamicBars.length ? dynamicBars[i + 1].tick : bar.tick + bar.ticksPerBar;
      if (nextTick < startTick || bar.tick > endTick) continue;
      if (bar.tick >= startTick) {
        ctx.strokeStyle = bar.isSigChange ? 'rgba(47, 95, 208, 0.45)' : '#b8c0cb';
        vline(ctx, Math.round(tickToX(bar.tick, pxPerTick, scrollX)) + 0.5, rulerHeight, height);
      }
      const bStep = ticksPerBeat(bar.denominator);
      if (bStep * pxPerTick >= 14) {
        ctx.strokeStyle = '#d8dde5';
        for (let bt = bar.tick + bStep; bt < nextTick && bt <= endTick; bt += bStep) {
          if (bt >= startTick) vline(ctx, Math.round(tickToX(bt, pxPerTick, scrollX)) + 0.5, rulerHeight, height);
        }
      }
    }
    return;
  }

  const step = beatTicks * pxPerTick >= 14 ? beatTicks : barTicks;
  const firstTick = Math.floor(startTick / step) * step;
  ctx.lineWidth = 1;
  for (let t = firstTick; t <= endTick; t += step) {
    ctx.strokeStyle = t % barTicks === 0 ? '#b8c0cb' : '#d8dde5';
    vline(ctx, Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5, rulerHeight, height);
  }
}

function drawInlineTrackHeader(
  ctx: CanvasRenderingContext2D,
  width: number,
  laneTop: number,
  track: TrackDto,
  selected: boolean,
): void {
  const midi = isMidiTrack(track);
  ctx.fillStyle = selected ? 'rgba(47, 95, 208, 0.1)' : 'rgba(238, 240, 241, 0.85)';
  ctx.fillRect(0, laneTop, width, LANE_LABEL_H);

  ctx.strokeStyle = '#d8dde5';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, laneTop + LANE_LABEL_H - 0.5);
  ctx.lineTo(width, laneTop + LANE_LABEL_H - 0.5);
  ctx.stroke();

  ctx.fillStyle = track.frozen ? '#0284c7' : midi ? '#2f5fd0' : '#0f766e';
  ctx.fillRect(0, laneTop, 3, LANE_LABEL_H);

  ctx.font = `700 8px ${MONO_FONT}`;
  ctx.textBaseline = 'middle';
  ctx.fillStyle = midi ? 'rgba(47, 95, 208, 0.14)' : 'rgba(15, 118, 110, 0.14)';
  ctx.fillRect(7, laneTop + 2, 26, LANE_LABEL_H - 4);
  ctx.fillStyle = midi ? '#1e3f8f' : '#0f766e';
  ctx.fillText(midi ? 'MIDI' : 'AUD', 10, laneTop + LANE_LABEL_H / 2 + 0.5);

  ctx.font = `600 10px ${SANS_FONT}`;
  ctx.fillStyle = '#1b1f26';
  ctx.fillText(track.name, 38, laneTop + LANE_LABEL_H / 2 + 0.5);

  let statusX = 38 + ctx.measureText(track.name).width + 8;
  ctx.font = `700 8px ${MONO_FONT}`;
  if (track.mixer.muted) {
    ctx.fillStyle = '#ea580c';
    ctx.fillText('M', statusX, laneTop + LANE_LABEL_H / 2 + 0.5);
    statusX += 12;
  }
  if (track.mixer.solo) {
    ctx.fillStyle = '#d97706';
    ctx.fillText('S', statusX, laneTop + LANE_LABEL_H / 2 + 0.5);
    statusX += 12;
  }
  if (track.frozen) {
    const pillW = 38;
    ctx.fillStyle = 'rgba(2, 132, 199, 0.14)';
    ctx.fillRect(statusX, laneTop + 2, pillW, LANE_LABEL_H - 4);
    ctx.strokeStyle = 'rgba(2, 132, 199, 0.55)';
    ctx.lineWidth = 1;
    ctx.strokeRect(statusX + 0.5, laneTop + 2.5, pillW - 1, LANE_LABEL_H - 5);
    ctx.fillStyle = '#0369a1';
    ctx.fillText('FROZEN', statusX + 4, laneTop + LANE_LABEL_H / 2 + 0.5);
  }
}

function drawLoopGuides(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  rulerHeight: number,
  loopStart: number,
  loopEnd: number,
  pxPerTick: number,
  scrollX: number,
): void {
  const lx1 = Math.round(tickToX(loopStart, pxPerTick, scrollX)) + 0.5;
  const lx2 = Math.round(tickToX(loopEnd, pxPerTick, scrollX)) + 0.5;
  ctx.save();
  ctx.strokeStyle = '#2f5fd0';
  ctx.lineWidth = 1;
  ctx.setLineDash([4, 3]);
  ctx.beginPath();
  if (lx1 >= 0 && lx1 <= width) {
    ctx.moveTo(lx1, rulerHeight);
    ctx.lineTo(lx1, height);
  }
  if (lx2 >= 0 && lx2 <= width) {
    ctx.moveTo(lx2, rulerHeight);
    ctx.lineTo(lx2, height);
  }
  ctx.stroke();
  ctx.setLineDash([]);

  if (lx1 >= -20 && lx1 <= width - 24) {
    ctx.fillStyle = '#2f5fd0';
    ctx.font = `700 8px ${MONO_FONT}`;
    ctx.textBaseline = 'top';
    ctx.fillText('LOOP', lx1 + 4, rulerHeight + 3);
  }
  ctx.restore();
}

function drawRuler(
  ctx: CanvasRenderingContext2D, width: number, project: ProjectSnapshotDto,
  loopStart: number, loopEnd: number, loopActive: boolean,
  startTick: number, endTick: number, barTicks: number, beatTicks: number,
  pxPerTick: number, scrollX: number, rulerHeight: number,
  dynamicBars: readonly RulerBarLine[] | null,
): void {
  ctx.fillStyle = '#eef0f1';
  ctx.fillRect(0, 0, width, rulerHeight);

  if (loopEnd > loopStart) {
    const lx1 = tickToX(loopStart, pxPerTick, scrollX);
    const lx2 = tickToX(loopEnd, pxPerTick, scrollX);
    if (lx2 > 0 && lx1 < width) {
      const c1 = Math.max(0, lx1);
      const c2 = Math.min(width, lx2);
      ctx.fillStyle = loopActive ? 'rgba(47, 95, 208, 0.22)' : 'rgba(141, 152, 168, 0.18)';
      ctx.fillRect(c1, 0, Math.max(0, c2 - c1), 6);
      if (loopActive) {
        ctx.fillStyle = '#2f5fd0';
        ctx.fillRect(c1, 0, Math.max(0, c2 - c1), 2);
        if (lx1 >= -6 && lx1 <= width + 6) {
          ctx.beginPath();
          ctx.moveTo(lx1, 0);
          ctx.lineTo(lx1 + 6, 0);
          ctx.lineTo(lx1, 8);
          ctx.closePath();
          ctx.fill();
        }
        if (lx2 >= -6 && lx2 <= width + 6) {
          ctx.beginPath();
          ctx.moveTo(lx2, 0);
          ctx.lineTo(lx2 - 6, 0);
          ctx.lineTo(lx2, 8);
          ctx.closePath();
          ctx.fill();
        }
      }
    }
  }

  ctx.strokeStyle = '#8d98a8';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, rulerHeight - 0.5);
  ctx.lineTo(width, rulerHeight - 0.5);
  ctx.stroke();

  ctx.font = `600 10px ${MONO_FONT}`;
  ctx.textBaseline = 'middle';
  if (dynamicBars) {
    for (let i = 0; i < dynamicBars.length; i += 1) {
      const bar = dynamicBars[i];
      const nextTick = i + 1 < dynamicBars.length ? dynamicBars[i + 1].tick : bar.tick + bar.ticksPerBar;
      if (nextTick < startTick || bar.tick > endTick + bar.ticksPerBar) continue;
      const x = Math.round(tickToX(bar.tick, pxPerTick, scrollX)) + 0.5;
      ctx.strokeStyle = bar.isSigChange ? '#2f5fd0' : '#8d98a8';
      vline(ctx, x, bar.isSigChange ? 6 : 9, rulerHeight);
      const label = String(bar.bar);
      ctx.fillStyle = bar.isSigChange ? '#1e3f8f' : '#1b1f26';
      ctx.fillText(label, x + 4, rulerHeight * 0.6);
      if (bar.isSigChange) {
        const tagX = x + 7 + ctx.measureText(label).width;
        const tag = `${bar.numerator}/${bar.denominator}`;
        ctx.font = `700 8px ${MONO_FONT}`;
        const tagW = Math.ceil(ctx.measureText(tag).width) + 6;
        ctx.fillStyle = 'rgba(47, 95, 208, 0.14)'; ctx.fillRect(tagX, 9, tagW, 13);
        ctx.fillStyle = '#1e3f8f'; ctx.fillText(tag, tagX + 3, rulerHeight * 0.6);
        ctx.font = `600 10px ${MONO_FONT}`;
      }
      const bStep = ticksPerBeat(bar.denominator);
      if (bStep * pxPerTick >= 20) {
        ctx.strokeStyle = '#b8c0cb';
        for (let bt = bar.tick + bStep; bt < nextTick && bt <= endTick; bt += bStep) {
          if (bt >= startTick) vline(ctx, Math.round(tickToX(bt, pxPerTick, scrollX)) + 0.5, rulerHeight - 6, rulerHeight);
        }
      }
    }
    return;
  }

  const firstBar = Math.floor(startTick / barTicks) * barTicks;
  for (let t = firstBar; t <= endTick + barTicks; t += barTicks) {
    const x = Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5;
    ctx.strokeStyle = '#8d98a8';
    vline(ctx, x, 9, rulerHeight);
    ctx.fillStyle = '#1b1f26';
    ctx.fillText(String(Math.floor(t / barTicks) + 1), x + 4, rulerHeight * 0.6);
    if (beatTicks * pxPerTick >= 20) {
      ctx.strokeStyle = '#b8c0cb';
      for (let b = 1; b < project.time_sig_num; b += 1) {
        vline(ctx, Math.round(tickToX(t + b * beatTicks, pxPerTick, scrollX)) + 0.5, rulerHeight - 6, rulerHeight);
      }
    }
  }
}

function drawPlayhead(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  playheadTick: number,
  pxPerTick: number,
  scrollX: number,
  scrubbing: boolean,
): void {
  const x = Math.round(tickToX(playheadTick, pxPerTick, scrollX)) + 0.5;
  if (x < -8 || x > width + 8) return;

  const color = scrubbing ? '#2f5fd0' : '#1e3f8f';
  const halfTri = scrubbing ? 6 : 5;
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.moveTo(x - halfTri, 0);
  ctx.lineTo(x + halfTri, 0);
  ctx.lineTo(x, scrubbing ? 10 : 8);
  ctx.closePath();
  ctx.fill();

  ctx.strokeStyle = color;
  ctx.lineWidth = scrubbing ? 2 : 1.5;
  ctx.beginPath();
  ctx.moveTo(x, 7);
  ctx.lineTo(x, height);
  ctx.stroke();
}
