// 钢琴卷帘 DPR 感知蓝图 Canvas 绘制器：顶部可擦洗标尺、左侧黑白琴键、音符网格与底部力度轨。

import type { ClipDto, NoteDto } from '../bindings';
import {
  MIDI_MAX,
  MIDI_MIN,
  isBlackKey,
  midiToNoteName,
  pitchToY,
  velocityToY,
  visiblePitchRange,
} from '../math/pianoRollMath';
import { isPitchInScale, isScaleRoot, type ScaleId } from '../math/pianoScale';
import { PPQ, tickToX, ticksPerBeat, visibleTickRange } from '../math/timelineMath';

export interface NoteDragPreview {
  mode: 'create' | 'move' | 'resize';
  noteId: string | null;
  pitch: number;
  startTick: number;
  durationTick: number;
  velocity: number;
}

export interface MarqueeRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';

/** 绘制钢琴卷帘顶部 22px 标尺（显示工程绝对小节号与可拖拽播放头三角手柄）。 */
export function drawPianoRulerCanvas(args: {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  clip: ClipDto;
  pxPerTick: number;
  scrollX: number;
  barTicks: number;
  timeSigNum: number;
  timeSigDen: number;
  playheadTick: number;
  scrubbing: boolean;
}): void {
  const {
    ctx,
    width,
    height,
    clip,
    pxPerTick,
    scrollX,
    barTicks,
    timeSigNum,
    timeSigDen,
    playheadTick,
    scrubbing,
  } = args;

  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = '#eef0f1';
  ctx.fillRect(0, 0, width, height);

  ctx.strokeStyle = '#8d98a8';
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(0, height - 0.5);
  ctx.lineTo(width, height - 0.5);
  ctx.stroke();

  const beatTicks = ticksPerBeat(timeSigDen);
  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 48);
  const firstLocalBar = Math.floor(startTick / barTicks) * barTicks;

  ctx.font = `600 9px ${MONO_FONT}`;
  ctx.textBaseline = 'middle';

  for (let localT = firstLocalBar; localT <= endTick + barTicks; localT += barTicks) {
    const x = Math.round(tickToX(localT, pxPerTick, scrollX)) + 0.5;
    const songBar = Math.floor((clip.start_tick + localT) / barTicks) + 1;

    ctx.strokeStyle = '#8d98a8';
    ctx.beginPath();
    ctx.moveTo(x, 4);
    ctx.lineTo(x, height);
    ctx.stroke();

    ctx.fillStyle = '#1b1f26';
    ctx.fillText(String(songBar), x + 4, height * 0.54);

    if (beatTicks * pxPerTick >= 18) {
      for (let b = 1; b < timeSigNum; b += 1) {
        const bx = Math.round(tickToX(localT + b * beatTicks, pxPerTick, scrollX)) + 0.5;
        ctx.strokeStyle = '#b8c0cb';
        ctx.beginPath();
        ctx.moveTo(bx, height - 6);
        ctx.lineTo(bx, height);
        ctx.stroke();
      }
    }
  }

  // 片段局部播放头手柄（允许延伸到片段边界之外，与工程播放头完全一致）。
  const localPlayhead = playheadTick - clip.start_tick;
  const px = Math.round(tickToX(localPlayhead, pxPerTick, scrollX)) + 0.5;
  if (px >= -8 && px <= width + 8) {
    const color = scrubbing ? '#2f5fd0' : '#1e3f8f';
    const halfTri = scrubbing ? 6 : 5;
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.moveTo(px - halfTri, 0);
    ctx.lineTo(px + halfTri, 0);
    ctx.lineTo(px, scrubbing ? 10 : 8);
    ctx.closePath();
    ctx.fill();

    ctx.strokeStyle = color;
    ctx.lineWidth = scrubbing ? 2 : 1.5;
    ctx.beginPath();
    ctx.moveTo(px, 7);
    ctx.lineTo(px, height);
    ctx.stroke();
  }
}

/** 绘制左侧垂直钢琴键盘（白键纯白、黑键炭蓝灰、试听高亮钴蓝）。 */
export function drawPianoKeysCanvas(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  rowHeight: number,
  scrollY: number,
  activePitch: number | null,
): void {
  ctx.clearRect(0, 0, width, height);
  const { minPitch, maxPitch } = visiblePitchRange(scrollY, height, rowHeight);

  ctx.font = `600 9px ${MONO_FONT}`;
  ctx.textBaseline = 'middle';

  for (let pitch = minPitch; pitch <= maxPitch; pitch += 1) {
    const y = pitchToY(pitch, rowHeight, scrollY);
    const black = isBlackKey(pitch);
    const active = activePitch === pitch;

    ctx.fillStyle = active ? '#2f5fd0' : '#ffffff';
    ctx.fillRect(0, y, width, rowHeight);

    if (black && !active) {
      ctx.fillStyle = '#2a3140';
      ctx.fillRect(0, y + 0.5, width * 0.68, Math.max(2, rowHeight - 1));
    }

    ctx.strokeStyle = pitch % 12 === 0 ? '#8d98a8' : '#b8c0cb';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y + rowHeight - 0.5);
    ctx.lineTo(width, y + rowHeight - 0.5);
    ctx.stroke();

    if (pitch % 12 === 0 || active) {
      ctx.fillStyle = active ? '#ffffff' : '#1b1f26';
      ctx.fillText(midiToNoteName(pitch), black && !active ? width * 0.72 : 5, y + rowHeight / 2 + 0.5);
    }
  }
}

/** 绘制视口裁剪的蓝图音符网格、钴蓝音符块、拖拽预览与相对播放头。 */
export function drawPianoGridCanvas(args: {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  clip: ClipDto;
  pxPerTick: number;
  rowHeight: number;
  scrollX: number;
  scrollY: number;
  snapTicks: number;
  barTicks: number;
  selectedNoteIds: readonly string[];
  dragPreview: NoteDragPreview | null;
  playheadTick: number;
  scrubbing?: boolean;
  scaleRoot?: number;
  scaleId?: ScaleId;
  marqueeRect?: MarqueeRect | null;
}): void {
  const {
    ctx,
    width,
    height,
    clip,
    pxPerTick,
    rowHeight,
    scrollX,
    scrollY,
    snapTicks,
    barTicks,
    selectedNoteIds,
    dragPreview,
    playheadTick,
    scrubbing = false,
    scaleRoot = 0,
    scaleId = 'off',
    marqueeRect = null,
  } = args;

  ctx.clearRect(0, 0, width, height);
  const { minPitch, maxPitch } = visiblePitchRange(scrollY, height, rowHeight);
  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 32);
  const hasScale = scaleId !== 'off';

  for (let pitch = minPitch; pitch <= maxPitch; pitch += 1) {
    const y = pitchToY(pitch, rowHeight, scrollY);
    if (hasScale) {
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(0, y, width, rowHeight);
      if (isScaleRoot(pitch, scaleRoot, scaleId)) {
        ctx.fillStyle = 'rgba(47, 95, 208, 0.09)';
        ctx.fillRect(0, y, width, rowHeight);
        ctx.fillStyle = '#2f5fd0';
        ctx.fillRect(0, y, 3, rowHeight);
      } else if (!isPitchInScale(pitch, scaleRoot, scaleId)) {
        ctx.fillStyle = 'rgba(15, 23, 42, 0.075)';
        ctx.fillRect(0, y, width, rowHeight);
      }
    } else {
      ctx.fillStyle = isBlackKey(pitch) ? '#eef0f3' : '#ffffff';
      ctx.fillRect(0, y, width, rowHeight);
    }
    ctx.strokeStyle = pitch % 12 === 0 ? '#b8c0cb' : '#e2e6ec';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y + rowHeight - 0.5);
    ctx.lineTo(width, y + rowHeight - 0.5);
    ctx.stroke();
  }

  const step = snapTicks > 0 ? snapTicks : PPQ / 4;
  const drawStep = step * pxPerTick >= 10 ? step : PPQ;
  const firstTick = Math.floor(startTick / drawStep) * drawStep;
  for (let t = firstTick; t <= endTick; t += drawStep) {
    const x = Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5;
    const isBar = t % barTicks === 0;
    const isBeat = t % PPQ === 0;
    ctx.strokeStyle = isBar ? '#b8c0cb' : isBeat ? '#d8dde5' : '#eceff4';
    ctx.beginPath();
    ctx.moveTo(x, 0);
    ctx.lineTo(x, height);
    ctx.stroke();
  }

  // 片段结尾区域浅灰遮罩提示。
  const clipEndX = tickToX(clip.duration_tick, pxPerTick, scrollX);
  if (clipEndX < width) {
    ctx.fillStyle = 'rgba(141, 152, 168, 0.16)';
    ctx.fillRect(Math.max(0, clipEndX), 0, width - Math.max(0, clipEndX), height);
    ctx.strokeStyle = '#8d98a8';
    ctx.beginPath();
    ctx.moveTo(Math.round(clipEndX) + 0.5, 0);
    ctx.lineTo(Math.round(clipEndX) + 0.5, height);
    ctx.stroke();
  }

  const selSet = new Set(selectedNoteIds);
  for (const note of clip.notes) {
    const isDragged = dragPreview?.noteId === note.id;
    const pitch = isDragged && dragPreview ? dragPreview.pitch : note.pitch;
    const start = isDragged && dragPreview ? dragPreview.startTick : note.start_tick;
    const dur = isDragged && dragPreview ? dragPreview.durationTick : note.duration_tick;
    if (pitch < minPitch || pitch > maxPitch) continue;
    if (start + dur < startTick || start > endTick) continue;

    drawNoteRect(
      ctx,
      pitch,
      start,
      dur,
      note.velocity,
      pxPerTick,
      rowHeight,
      scrollX,
      scrollY,
      selSet.has(note.id) || isDragged,
    );
  }

  if (dragPreview && dragPreview.mode === 'create') {
    drawNoteRect(
      ctx,
      dragPreview.pitch,
      dragPreview.startTick,
      dragPreview.durationTick,
      dragPreview.velocity,
      pxPerTick,
      rowHeight,
      scrollX,
      scrollY,
      true,
    );
  }

  if (marqueeRect && (marqueeRect.w > 1 || marqueeRect.h > 1)) {
    ctx.save();
    ctx.fillStyle = 'rgba(47, 95, 208, 0.12)';
    ctx.fillRect(marqueeRect.x, marqueeRect.y, marqueeRect.w, marqueeRect.h);
    ctx.strokeStyle = '#2f5fd0';
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 3]);
    ctx.strokeRect(
      Math.round(marqueeRect.x) + 0.5,
      Math.round(marqueeRect.y) + 0.5,
      Math.max(1, Math.round(marqueeRect.w) - 1),
      Math.max(1, Math.round(marqueeRect.h) - 1),
    );
    ctx.restore();
  }

  // 播放头投影到当前片段局部时间轴。
  const localPlayhead = playheadTick - clip.start_tick;
  const px = Math.round(tickToX(localPlayhead, pxPerTick, scrollX)) + 0.5;
  if (px >= -2 && px <= width + 2) {
    ctx.strokeStyle = scrubbing ? '#2f5fd0' : '#1e3f8f';
    ctx.lineWidth = scrubbing ? 2 : 1.5;
    ctx.beginPath();
    ctx.moveTo(px, 0);
    ctx.lineTo(px, height);
    ctx.stroke();
  }
}

function drawNoteRect(
  ctx: CanvasRenderingContext2D,
  pitch: number,
  startTick: number,
  durationTick: number,
  velocity: number,
  pxPerTick: number,
  rowHeight: number,
  scrollX: number,
  scrollY: number,
  selected: boolean,
): void {
  const x = tickToX(startTick, pxPerTick, scrollX);
  const w = Math.max(6, durationTick * pxPerTick);
  const y = pitchToY(pitch, rowHeight, scrollY) + 1;
  const h = Math.max(4, rowHeight - 2);
  const alpha = 0.68 + Math.max(0.05, Math.min(1, velocity)) * 0.32;

  ctx.fillStyle = selected ? '#1e3f8f' : `rgba(47, 95, 208, ${alpha.toFixed(2)})`;
  ctx.fillRect(x, y, w, h);

  ctx.strokeStyle = selected ? '#1b1f26' : '#1e3f8f';
  ctx.lineWidth = selected ? 1.5 : 1;
  ctx.strokeRect(x + 0.5, y + 0.5, Math.max(1, w - 1), Math.max(1, h - 1));

  if (w >= 24 && h >= 11) {
    ctx.fillStyle = '#ffffff';
    ctx.font = `600 9px ${MONO_FONT}`;
    ctx.textBaseline = 'middle';
    ctx.fillText(midiToNoteName(pitch), x + 4, y + h / 2 + 0.5);
  }
}

/** 绘制浅色制图纸风格的底部力度柱状轨，支持实时预览拖拽修改。 */
export function drawVelocityLaneCanvas(args: {
  ctx: CanvasRenderingContext2D;
  width: number;
  height: number;
  notes: readonly NoteDto[];
  pxPerTick: number;
  scrollX: number;
  selectedNoteIds: readonly string[];
  velocityOverride: { noteId: string; velocity: number } | null;
}): void {
  const { ctx, width, height, notes, pxPerTick, scrollX, selectedNoteIds, velocityOverride } = args;
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = '#f7f7f4';
  ctx.fillRect(0, 0, width, height);

  const midY = Math.round(height / 2) + 0.5;
  ctx.strokeStyle = '#d8dde5';
  ctx.setLineDash([3, 3]);
  ctx.beginPath();
  ctx.moveTo(0, midY);
  ctx.lineTo(width, midY);
  ctx.stroke();
  ctx.setLineDash([]);

  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 16);
  const selSet = new Set(selectedNoteIds);

  for (const note of notes) {
    if (note.start_tick < startTick || note.start_tick > endTick) continue;
    const vel =
      velocityOverride && velocityOverride.noteId === note.id
        ? velocityOverride.velocity
        : note.velocity;
    const x = tickToX(note.start_tick, pxPerTick, scrollX);
    const topY = velocityToY(vel, height, 6);
    const selected = selSet.has(note.id) || velocityOverride?.noteId === note.id;

    ctx.fillStyle = selected ? '#1e3f8f' : '#2f5fd0';
    ctx.fillRect(x, topY, 4, Math.max(2, height - topY - 2));
    ctx.fillRect(x - 1, topY - 2, 6, 4);
  }
}

export function clampPitch(pitch: number): number {
  return Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(pitch)));
}
