// 钢琴卷帘 DPR 感知 Canvas 绘制器：左侧琴键、视口裁剪音符网格与底部力度轨。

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
import { PPQ, tickToX, visibleTickRange } from '../math/timelineMath';

export interface NoteDragPreview {
  mode: 'create' | 'move' | 'resize';
  noteId: string | null;
  pitch: number;
  startTick: number;
  durationTick: number;
  velocity: number;
}

/** 绘制左侧垂直钢琴键盘（支持高亮当前按住试听的音高）。 */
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

  ctx.font = '600 9px "JetBrains Mono", Consolas, monospace';
  ctx.textBaseline = 'middle';

  for (let pitch = minPitch; pitch <= maxPitch; pitch += 1) {
    const y = pitchToY(pitch, rowHeight, scrollY);
    const black = isBlackKey(pitch);
    const active = activePitch === pitch;

    ctx.fillStyle = active ? '#f0a500' : black ? '#171a20' : '#d5dce6';
    ctx.fillRect(0, y, width, rowHeight);

    ctx.strokeStyle = '#2b303b';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y + rowHeight - 0.5);
    ctx.lineTo(width, y + rowHeight - 0.5);
    ctx.stroke();

    if (black && !active) {
      ctx.fillStyle = '#0d0f13';
      ctx.fillRect(0, y + 1, width * 0.68, rowHeight - 2);
    }

    // 在每个八度 C 键或当前按下琴键显示标准音名。
    if (pitch % 12 === 0 || active) {
      ctx.fillStyle = active ? '#111317' : black ? '#e2e8f0' : '#1b1e24';
      ctx.fillText(midiToNoteName(pitch), 6, y + rowHeight / 2);
    }
  }
}

/** 绘制视口裁剪的音符编辑网格、已有音符、拖拽预览与相对播放头。 */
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
  } = args;

  ctx.clearRect(0, 0, width, height);
  const { minPitch, maxPitch } = visiblePitchRange(scrollY, height, rowHeight);
  const { startTick, endTick } = visibleTickRange(scrollX, width, pxPerTick, 32);

  // 水平音高行背景（黑键行加深，八度 C 线加亮）。
  for (let pitch = minPitch; pitch <= maxPitch; pitch += 1) {
    const y = pitchToY(pitch, rowHeight, scrollY);
    ctx.fillStyle = isBlackKey(pitch) ? '#13161b' : '#191d24';
    ctx.fillRect(0, y, width, rowHeight);
    ctx.strokeStyle = pitch % 12 === 0 ? '#2f3746' : '#202530';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, y + rowHeight - 0.5);
    ctx.lineTo(width, y + rowHeight - 0.5);
    ctx.stroke();
  }

  // 垂直时间网格线（按吸附档位、拍线、小节线分级着色）。
  const step = snapTicks > 0 ? snapTicks : PPQ / 4;
  const minPxStep = step * pxPerTick;
  const drawStep = minPxStep >= 10 ? step : PPQ;
  const firstTick = Math.floor(startTick / drawStep) * drawStep;
  for (let t = firstTick; t <= endTick; t += drawStep) {
    const x = Math.round(tickToX(t, pxPerTick, scrollX)) + 0.5;
    const isBar = t % barTicks === 0;
    const isBeat = t % PPQ === 0;
    ctx.strokeStyle = isBar ? '#3b4456' : isBeat ? '#29303d' : '#1e232d';
    ctx.beginPath();
    ctx.moveTo(x, 0);
    ctx.lineTo(x, height);
    ctx.stroke();
  }

  // 片段结尾暗区提示。
  const clipEndX = tickToX(clip.duration_tick, pxPerTick, scrollX);
  if (clipEndX < width) {
    ctx.fillStyle = 'rgba(0, 0, 0, 0.28)';
    ctx.fillRect(Math.max(0, clipEndX), 0, width - Math.max(0, clipEndX), height);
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

  // 播放头投影到当前片段局部时间轴。
  const localPlayhead = playheadTick - clip.start_tick;
  if (localPlayhead >= 0 && localPlayhead <= clip.duration_tick) {
    const px = Math.round(tickToX(localPlayhead, pxPerTick, scrollX)) + 0.5;
    ctx.strokeStyle = '#f0a500';
    ctx.lineWidth = 1.5;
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
  const alpha = 0.45 + Math.max(0.1, Math.min(1, velocity)) * 0.55;

  ctx.fillStyle = selected ? '#ffb829' : `rgba(240, 165, 0, ${alpha.toFixed(2)})`;
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, 3);
  ctx.fill();

  ctx.strokeStyle = selected ? '#fff6dc' : '#854d0e';
  ctx.lineWidth = selected ? 1.5 : 1;
  ctx.stroke();

  if (w >= 26 && h >= 11) {
    ctx.fillStyle = '#121418';
    ctx.font = '600 9px "JetBrains Mono", Consolas, monospace';
    ctx.textBaseline = 'middle';
    ctx.fillText(midiToNoteName(pitch), x + 4, y + h / 2);
  }
}

/** 绘制底部力度轨柱状条，支持预览当前拖拽中的力度修改。 */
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
  ctx.fillStyle = '#13161b';
  ctx.fillRect(0, 0, width, height);

  // 50% 参考虚线。
  const midY = Math.round(height / 2) + 0.5;
  ctx.strokeStyle = '#232834';
  ctx.beginPath();
  ctx.moveTo(0, midY);
  ctx.lineTo(width, midY);
  ctx.stroke();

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

    ctx.fillStyle = selected ? '#ffb829' : '#f0a500';
    ctx.fillRect(x, topY, 4, Math.max(2, height - topY - 2));
    ctx.beginPath();
    ctx.arc(x + 2, topY, 3, 0, Math.PI * 2);
    ctx.fill();
  }
}

export function clampPitch(pitch: number): number {
  return Math.max(MIDI_MIN, Math.min(MIDI_MAX, Math.round(pitch)));
}
