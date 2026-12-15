// 时间线基础拖拽状态机辅助：循环边界调整、播放头擦洗与片段移动/缩放，保持 TimelineCanvas 精简。

import type { ProjectSnapshotDto, TrackDto } from '../bindings';
import { nextGestureId } from '../gesture';
import { PPQ, hitTestClip, snapTick, xToTick } from '../math/timelineMath';
import { daw } from '../stores/daw.svelte';
import { telemetry } from '../stores/telemetry.svelte';
import type { TimelineDragPreview, TimelineLoopPreview } from './drawTimeline';

export type ClipDrag = {
  kind: 'clip';
  mode: 'move' | 'resize-right';
  trackId: string;
  clipId: string;
  origStart: number;
  origDuration: number;
  anchorTick: number;
  gestureId: string;
  preview: TimelineDragPreview;
};
export type ScrubDrag = { kind: 'scrub'; lastSentAt: number };
export type LoopDrag = {
  kind: 'loop';
  edge: 'loop-start' | 'loop-end';
  origStart: number;
  origEnd: number;
  gestureId: string;
  preview: TimelineLoopPreview;
};
export type BaseTimelineDrag = ClipDrag | ScrubDrag | LoopDrag;

export function scrubTickFromX(x: number, pxPerTick: number, scrollX: number, free: boolean): number {
  const raw = xToTick(x, pxPerTick, scrollX);
  return free ? raw : snapTick(raw, PPQ / 4);
}

export function startLoopDrag(project: ProjectSnapshotDto, edge: 'loop-start' | 'loop-end'): LoopDrag {
  return {
    kind: 'loop',
    edge,
    origStart: project.loop_start_tick,
    origEnd: project.loop_end_tick,
    gestureId: nextGestureId('loop'),
    preview: { startTick: project.loop_start_tick, endTick: project.loop_end_tick },
  };
}

export function startClipDrag(
  track: TrackDto, x: number, pxPerTick: number, scrollX: number,
): { drag: ClipDrag; cursor: string } | null {
  const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
  if (!hit) return null;
  daw.selectClip(track.id, hit.clip.id);
  const mode = hit.region === 'resize-right' ? 'resize-right' : 'move';
  return {
    cursor: mode === 'resize-right' ? 'ew-resize' : 'grabbing',
    drag: {
      kind: 'clip', mode, trackId: track.id, clipId: hit.clip.id,
      origStart: hit.clip.start_tick, origDuration: hit.clip.duration_tick,
      anchorTick: xToTick(x, pxPerTick, scrollX), gestureId: nextGestureId('clip'),
      preview: {
        trackId: track.id, clipId: hit.clip.id,
        startTick: hit.clip.start_tick, durationTick: hit.clip.duration_tick,
      },
    },
  };
}

export function stepBaseTimelineDrag(
  current: BaseTimelineDrag,
  project: ProjectSnapshotDto | null,
  x: number,
  altKey: boolean,
  pxPerTick: number,
  scrollX: number,
  gridTicks: number,
): BaseTimelineDrag {
  if (current.kind === 'scrub') {
    const now = performance.now();
    const shouldSend = now - current.lastSentAt >= 32;
    if (shouldSend) current.lastSentAt = now;
    void daw.seekTick(scrubTickFromX(x, pxPerTick, scrollX, altKey), { sendBackend: shouldSend, log: false });
    return current;
  }
  if (current.kind === 'loop') {
    const maxTick = project?.length_ticks ?? 3840 * 8;
    const raw = xToTick(x, pxPerTick, scrollX);
    const clamped = Math.max(0, Math.min(maxTick, altKey ? raw : snapTick(raw, PPQ)));
    if (current.edge === 'loop-start') {
      const startTick = Math.max(0, Math.min(current.preview.endTick - PPQ, clamped));
      return { ...current, preview: { ...current.preview, startTick } };
    }
    const endTick = Math.min(maxTick, Math.max(current.preview.startTick + PPQ, clamped));
    return { ...current, preview: { ...current.preview, endTick } };
  }
  const delta = xToTick(x, pxPerTick, scrollX) - current.anchorTick;
  if (current.mode === 'move') {
    const startTick = snapTick(Math.max(0, current.origStart + delta), gridTicks);
    return { ...current, preview: { ...current.preview, startTick } };
  }
  const durationTick = Math.max(gridTicks, snapTick(Math.max(gridTicks, current.origDuration + delta), gridTicks));
  return { ...current, preview: { ...current.preview, durationTick } };
}

export async function commitBaseTimelineDrag(
  active: BaseTimelineDrag, x: number, altKey: boolean, pxPerTick: number, scrollX: number,
): Promise<void> {
  if (active.kind === 'scrub') {
    await daw.seekTick(scrubTickFromX(x, pxPerTick, scrollX, altKey), { sendBackend: true, log: true });
    telemetry.endScrub();
    return;
  }
  if (active.kind === 'loop') {
    if (active.preview.startTick !== active.origStart || active.preview.endTick !== active.origEnd) {
      await daw.updateProject({ loop_start: active.preview.startTick, loop_end: active.preview.endTick }, active.gestureId);
    }
    return;
  }
  if (active.preview.startTick === active.origStart && active.preview.durationTick === active.origDuration) return;
  await daw.updateClip(
    active.trackId, active.clipId,
    { start: active.preview.startTick, duration: active.preview.durationTick },
    active.gestureId,
  );
}
