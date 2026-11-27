<script lang="ts">
  // [01] 时间线独立模块化面板：内联轨道轨头、可拖拽标尺与进度条定位播放头、可拖拽循环边界、片段移动/缩放与波形瓦片渲染。

  import {
    drawTimelineCanvas,
    type TimelineDragPreview,
    type TimelineLoopPreview,
  } from '../lib/canvas/drawTimeline';
  import { nextGestureId } from '../lib/gesture';
  import {
    PPQ,
    hitTestClip,
    hitTestLoopEdge,
    isPlayheadScrubHit,
    snapTick,
    ticksPerBar,
    xToTick,
  } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import ProgressScrubber from './ProgressScrubber.svelte';

  const ROW_HEIGHT = 76;
  const RULER_HEIGHT = 26;

  let containerEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let viewportW = $state(760);
  let viewportH = $state(240);
  let pxPerTick = $state(0.052);
  let scrollX = $state(0);
  let scrollY = $state(0);
  let hoverCursor = $state('crosshair');

  type ClipDrag = {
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
  type ScrubDrag = { kind: 'scrub'; lastSentAt: number };
  type LoopDrag = {
    kind: 'loop';
    edge: 'loop-start' | 'loop-end';
    origStart: number;
    origEnd: number;
    gestureId: string;
    preview: TimelineLoopPreview;
  };

  let dragState = $state<ClipDrag | ScrubDrag | LoopDrag | null>(null);

  const project = $derived(daw.project);
  const gridTicks = $derived(PPQ / 2);
  const scrubbing = $derived(dragState?.kind === 'scrub' || telemetry.isScrubbing);
  const headerMeta = $derived(
    project
      ? `${Math.round(project.tempo_bpm)} BPM · ${project.time_sig_num}/${project.time_sig_den} · ${project.tracks.length} TRK`
      : '—',
  );

  $effect(() => {
    if (!containerEl) return;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        viewportW = Math.max(180, Math.floor(entry.contentRect.width));
        viewportH = Math.max(110, Math.floor(entry.contentRect.height));
      }
    });
    observer.observe(containerEl);
    return () => observer.disconnect();
  });

  $effect(() => {
    const canvas = canvasEl;
    const proj = project;
    if (!canvas || !proj) return;

    const _tiles = daw.waveformTiles;
    const playheadTick = telemetry.transportTick;
    const isScrub = scrubbing;
    const selTrack = daw.selectedTrackId;
    const selClip = daw.selectedClipId;
    const clipPreview = dragState?.kind === 'clip' ? dragState.preview : null;
    const loopPreview = dragState?.kind === 'loop' ? dragState.preview : null;
    void _tiles;

    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.round(viewportW * dpr);
    const targetH = Math.round(viewportH * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    ctx.save();
    ctx.scale(dpr, dpr);
    drawTimelineCanvas({
      ctx,
      width: viewportW,
      height: viewportH,
      project: proj,
      pxPerTick,
      scrollX,
      scrollY,
      rowHeight: ROW_HEIGHT,
      rulerHeight: RULER_HEIGHT,
      playheadTick,
      scrubbing: isScrub,
      selectedTrackId: selTrack,
      selectedClipId: selClip,
      dragPreview: clipPreview,
      loopPreview,
      emptyText: daw.t('timeline.empty'),
      requestTile: (assetId, level, startBin, count) =>
        daw.requestWaveformTile(assetId, level, startBin, count),
    });
    ctx.restore();
  });

  function pointerCoords(event: MouseEvent): { x: number; y: number } {
    const rect = canvasEl?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return { x: event.clientX - rect.left, y: event.clientY - rect.top };
  }

  function trackIndexAtY(y: number): number {
    if (y < RULER_HEIGHT) return -1;
    return Math.floor((y - RULER_HEIGHT + scrollY) / ROW_HEIGHT);
  }

  function scrubTickFromX(x: number, free: boolean): number {
    const raw = xToTick(x, pxPerTick, scrollX);
    return free ? raw : snapTick(raw, PPQ / 4);
  }

  function updateHoverCursor(x: number, y: number): void {
    if (!project || dragState) return;
    const loopHit = hitTestLoopEdge({
      pointerX: x,
      pointerY: y,
      rulerHeight: RULER_HEIGHT,
      loopEnabled: project.loop_enabled,
      loopStartTick: project.loop_start_tick,
      loopEndTick: project.loop_end_tick,
      pxPerTick,
      scrollX,
    });
    if (loopHit) {
      hoverCursor = 'ew-resize';
      return;
    }
    if (
      isPlayheadScrubHit({
        pointerX: x,
        pointerY: y,
        rulerHeight: RULER_HEIGHT,
        playheadTick: telemetry.transportTick,
        pxPerTick,
        scrollX,
      })
    ) {
      hoverCursor = 'col-resize';
      return;
    }
    const idx = trackIndexAtY(y);
    const track = project.tracks[idx];
    if (track) {
      const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
      if (hit) {
        hoverCursor = hit.region === 'resize-right' ? 'ew-resize' : 'grab';
        return;
      }
    }
    hoverCursor = 'crosshair';
  }

  function handlePointerDown(event: PointerEvent): void {
    if (!project || !canvasEl || event.button !== 0) return;
    const { x, y } = pointerCoords(event);

    // 1. 优先命中循环起点/终点手柄（仅循环开启时）。
    const loopEdge = hitTestLoopEdge({
      pointerX: x,
      pointerY: y,
      rulerHeight: RULER_HEIGHT,
      loopEnabled: project.loop_enabled,
      loopStartTick: project.loop_start_tick,
      loopEndTick: project.loop_end_tick,
      pxPerTick,
      scrollX,
    });
    if (loopEdge) {
      dragState = {
        kind: 'loop',
        edge: loopEdge,
        origStart: project.loop_start_tick,
        origEnd: project.loop_end_tick,
        gestureId: nextGestureId('loop'),
        preview: { startTick: project.loop_start_tick, endTick: project.loop_end_tick },
      };
      hoverCursor = 'ew-resize';
      canvasEl.setPointerCapture(event.pointerId);
      return;
    }

    // 2. 命中顶部标尺或播放头竖线附近：进入指针捕获播放头擦洗（scrubbing）。
    if (
      isPlayheadScrubHit({
        pointerX: x,
        pointerY: y,
        rulerHeight: RULER_HEIGHT,
        playheadTick: telemetry.transportTick,
        pxPerTick,
        scrollX,
      })
    ) {
      telemetry.beginScrub();
      dragState = { kind: 'scrub', lastSentAt: performance.now() };
      hoverCursor = 'col-resize';
      canvasEl.setPointerCapture(event.pointerId);
      const tick = scrubTickFromX(x, event.altKey);
      void daw.seekTick(tick, { sendBackend: true, log: false });
      return;
    }

    // 3. 命中轨道泳道与片段主体/右边缘缩放热区。
    const idx = trackIndexAtY(y);
    const track = project.tracks[idx];
    if (!track) return;
    daw.selectTrack(track.id);

    const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
    if (!hit) return;

    daw.selectClip(track.id, hit.clip.id);
    dragState = {
      kind: 'clip',
      mode: hit.region === 'resize-right' ? 'resize-right' : 'move',
      trackId: track.id,
      clipId: hit.clip.id,
      origStart: hit.clip.start_tick,
      origDuration: hit.clip.duration_tick,
      anchorTick: xToTick(x, pxPerTick, scrollX),
      gestureId: nextGestureId('clip'),
      preview: {
        trackId: track.id,
        clipId: hit.clip.id,
        startTick: hit.clip.start_tick,
        durationTick: hit.clip.duration_tick,
      },
    };
    hoverCursor = hit.region === 'resize-right' ? 'ew-resize' : 'grabbing';
    canvasEl.setPointerCapture(event.pointerId);
  }

  function handlePointerMove(event: PointerEvent): void {
    const { x, y } = pointerCoords(event);
    const current = dragState;
    if (!current) {
      updateHoverCursor(x, y);
      return;
    }

    if (current.kind === 'scrub') {
      const tick = scrubTickFromX(x, event.altKey);
      const now = performance.now();
      const shouldSend = now - current.lastSentAt >= 32;
      if (shouldSend) current.lastSentAt = now;
      void daw.seekTick(tick, { sendBackend: shouldSend, log: false });
      return;
    }

    if (current.kind === 'loop') {
      const maxTick = project?.length_ticks ?? 3840 * 8;
      const minSpan = PPQ;
      const snapped = event.altKey
        ? xToTick(x, pxPerTick, scrollX)
        : snapTick(xToTick(x, pxPerTick, scrollX), PPQ);
      const clamped = Math.max(0, Math.min(maxTick, snapped));
      if (current.edge === 'loop-start') {
        const nextStart = Math.min(current.preview.endTick - minSpan, clamped);
        dragState = { ...current, preview: { ...current.preview, startTick: Math.max(0, nextStart) } };
      } else {
        const nextEnd = Math.max(current.preview.startTick + minSpan, clamped);
        dragState = { ...current, preview: { ...current.preview, endTick: Math.min(maxTick, nextEnd) } };
      }
      return;
    }

    const currTick = xToTick(x, pxPerTick, scrollX);
    const delta = currTick - current.anchorTick;
    if (current.mode === 'move') {
      const nextStart = snapTick(Math.max(0, current.origStart + delta), gridTicks);
      dragState = { ...current, preview: { ...current.preview, startTick: nextStart } };
    } else {
      const nextDur = Math.max(
        gridTicks,
        snapTick(Math.max(gridTicks, current.origDuration + delta), gridTicks),
      );
      dragState = { ...current, preview: { ...current.preview, durationTick: nextDur } };
    }
  }

  async function handlePointerUp(event: PointerEvent): Promise<void> {
    const active = dragState;
    if (!active) return;
    dragState = null;
    hoverCursor = 'crosshair';
    if (canvasEl?.hasPointerCapture(event.pointerId)) {
      canvasEl.releasePointerCapture(event.pointerId);
    }

    if (active.kind === 'scrub') {
      const { x } = pointerCoords(event);
      const finalTick = scrubTickFromX(x, event.altKey);
      await daw.seekTick(finalTick, { sendBackend: true, log: true });
      telemetry.endScrub();
      return;
    }

    if (active.kind === 'loop') {
      if (
        active.preview.startTick !== active.origStart ||
        active.preview.endTick !== active.origEnd
      ) {
        await daw.updateProject(
          { loop_start: active.preview.startTick, loop_end: active.preview.endTick },
          active.gestureId,
        );
      }
      return;
    }

    const changed =
      active.preview.startTick !== active.origStart ||
      active.preview.durationTick !== active.origDuration;
    if (!changed) return;

    await daw.updateClip(
      active.trackId,
      active.clipId,
      { start: active.preview.startTick, duration: active.preview.durationTick },
      active.gestureId,
    );
  }

  function handleDoubleClick(event: MouseEvent): void {
    if (!project) return;
    const { x, y } = pointerCoords(event);
    if (y <= RULER_HEIGHT) return;
    const idx = trackIndexAtY(y);
    const track = project.tracks[idx];
    if (!track) return;

    const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
    if (hit) {
      daw.selectClip(track.id, hit.clip.id);
      return;
    }
    const barTicks = ticksPerBar(project.time_sig_num, project.time_sig_den);
    const start = snapTick(xToTick(x, pxPerTick, scrollX), barTicks);
    void daw.createClip(track.id, start, barTicks);
  }

  function handleWheel(event: WheelEvent): void {
    event.preventDefault();
    if (event.ctrlKey) {
      pxPerTick = Math.max(0.012, Math.min(0.45, pxPerTick * (event.deltaY < 0 ? 1.15 : 0.87)));
      return;
    }
    if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
      const delta = Math.abs(event.deltaX) > 0 ? event.deltaX : event.deltaY;
      scrollX = Math.max(0, scrollX + delta);
    } else {
      const maxY = Math.max(0, (project?.tracks.length ?? 0) * ROW_HEIGHT - (viewportH - RULER_HEIGHT));
      scrollY = Math.max(0, Math.min(maxY, scrollY + event.deltaY));
    }
  }
</script>

<section class="timeline-panel">
  <div class="section-head">
    <span class="index">01</span>
    <span class="title">{daw.t('timeline.title')}</span>
    <span class="rule"></span>
    <span class="meta">{headerMeta}</span>
    <div class="zoom-group">
      <button
        type="button"
        class="mini-btn"
        title={daw.t('timeline.zoomOut')}
        onclick={() => (pxPerTick = Math.max(0.012, pxPerTick * 0.8))}
      >
        −
      </button>
      <span class="zoom-val mono">{Math.round(pxPerTick * 1000)}%</span>
      <button
        type="button"
        class="mini-btn"
        title={daw.t('timeline.zoomIn')}
        onclick={() => (pxPerTick = Math.min(0.45, pxPerTick * 1.25))}
      >
        +
      </button>
    </div>
  </div>

  <div class="timeline-canvas-wrap" bind:this={containerEl}>
    <canvas
      bind:this={canvasEl}
      aria-label="Timeline Canvas"
      style:width={`${viewportW}px`}
      style:height={`${viewportH}px`}
      style:cursor={hoverCursor}
      onpointerdown={handlePointerDown}
      onpointermove={handlePointerMove}
      onpointerup={handlePointerUp}
      onpointercancel={handlePointerUp}
      ondblclick={handleDoubleClick}
      onwheel={handleWheel}
    ></canvas>
  </div>

  <div class="scrubber-strip">
    <ProgressScrubber compact />
  </div>

  <footer class="section-foot">
    <span class="hint">{daw.t('timeline.hint')}</span>
  </footer>
</section>

<style>
  .timeline-panel {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
  }

  .zoom-group {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  .mini-btn {
    padding: 0 5px;
    height: 18px;
    font-size: 11px;
    line-height: 1;
  }

  .zoom-val {
    min-width: 34px;
    text-align: center;
    font-size: 9px;
    color: var(--muted);
  }

  .timeline-canvas-wrap {
    flex: 1;
    min-height: 0;
    position: relative;
    overflow: hidden;
  }

  canvas {
    display: block;
    touch-action: none;
  }

  .scrubber-strip {
    padding: 4px 10px;
    background: var(--sheet);
    border-top: 1px solid var(--line);
    flex-shrink: 0;
  }

  .hint {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
