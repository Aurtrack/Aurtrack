<script lang="ts">
  // 视口裁剪 DPR 感知时间线 Canvas：标尺点击定位、双击新建片段、拖拽移动与右边缘调整时长、60Hz 播放头渲染。

  import { daw } from '../lib/stores/daw.svelte';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import { drawTimelineCanvas, type TimelineDragPreview } from '../lib/canvas/drawTimeline';
  import { nextGestureId } from '../lib/gesture';
  import {
    PPQ,
    hitTestClip,
    snapTick,
    ticksPerBar,
    xToTick,
  } from '../lib/math/timelineMath';

  interface Props {
    rowHeight: number;
    rulerHeight: number;
    scrollY: number;
    onScrollY: (next: number) => void;
  }

  let { rowHeight, rulerHeight, scrollY, onScrollY }: Props = $props();

  let containerEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let viewportW = $state(800);
  let viewportH = $state(280);
  let pxPerTick = $state(0.055);
  let scrollX = $state(0);

  let dragState = $state<{
    mode: 'move' | 'resize-right';
    trackId: string;
    clipId: string;
    origStart: number;
    origDuration: number;
    anchorTick: number;
    gestureId: string;
    preview: TimelineDragPreview;
  } | null>(null);

  const project = $derived(daw.project);
  const gridTicks = $derived(PPQ / 2);

  $effect(() => {
    if (!containerEl) return;
    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        viewportW = Math.max(200, Math.floor(entry.contentRect.width));
        viewportH = Math.max(120, Math.floor(entry.contentRect.height));
      }
    });
    observer.observe(containerEl);
    return () => observer.disconnect();
  });

  // 响应式重绘：工程快照、波形瓦片缓存、滚动/缩放、拖拽预览或 60Hz 播放头变化时刷新画布。
  $effect(() => {
    const canvas = canvasEl;
    const proj = project;
    if (!canvas || !proj) return;
    // 显式读取响应式依赖，确保瓦片就绪和播放头推进自动触发重绘。
    const _tiles = daw.waveformTiles;
    const playheadTick = telemetry.transportTick;
    const selTrack = daw.selectedTrackId;
    const selClip = daw.selectedClipId;
    const preview = dragState?.preview ?? null;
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
      rowHeight,
      rulerHeight,
      playheadTick,
      selectedTrackId: selTrack,
      selectedClipId: selClip,
      dragPreview: preview,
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
    if (y < rulerHeight) return -1;
    return Math.floor((y - rulerHeight + scrollY) / rowHeight);
  }

  function handlePointerDown(event: PointerEvent): void {
    if (!project || event.button !== 0) return;
    const { x, y } = pointerCoords(event);

    // 单击顶部标尺即时定位播放头。
    if (y <= rulerHeight) {
      const tick = snapTick(xToTick(x, pxPerTick, scrollX), PPQ / 4);
      void daw.seekTick(tick);
      return;
    }

    const idx = trackIndexAtY(y);
    const track = project.tracks[idx];
    if (!track) return;
    daw.selectTrack(track.id);

    const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
    if (!hit) return;

    daw.selectClip(track.id, hit.clip.id);
    const anchorTick = xToTick(x, pxPerTick, scrollX);
    dragState = {
      mode: hit.region === 'resize-right' ? 'resize-right' : 'move',
      trackId: track.id,
      clipId: hit.clip.id,
      origStart: hit.clip.start_tick,
      origDuration: hit.clip.duration_tick,
      anchorTick,
      gestureId: nextGestureId('clip'),
      preview: {
        trackId: track.id,
        clipId: hit.clip.id,
        startTick: hit.clip.start_tick,
        durationTick: hit.clip.duration_tick,
      },
    };
    canvasEl?.setPointerCapture(event.pointerId);
  }

  function handlePointerMove(event: PointerEvent): void {
    if (!dragState) return;
    const { x } = pointerCoords(event);
    const currTick = xToTick(x, pxPerTick, scrollX);
    const delta = currTick - dragState.anchorTick;

    if (dragState.mode === 'move') {
      const nextStart = snapTick(Math.max(0, dragState.origStart + delta), gridTicks);
      dragState = {
        ...dragState,
        preview: { ...dragState.preview, startTick: nextStart },
      };
    } else {
      const nextDur = Math.max(
        gridTicks,
        snapTick(Math.max(gridTicks, dragState.origDuration + delta), gridTicks),
      );
      dragState = {
        ...dragState,
        preview: { ...dragState.preview, durationTick: nextDur },
      };
    }
  }

  async function handlePointerUp(event: PointerEvent): Promise<void> {
    const active = dragState;
    if (!active) return;
    dragState = null;
    if (canvasEl?.hasPointerCapture(event.pointerId)) {
      canvasEl.releasePointerCapture(event.pointerId);
    }

    const changed =
      active.preview.startTick !== active.origStart ||
      active.preview.durationTick !== active.origDuration;
    if (!changed) return;

    await daw.updateClip(
      active.trackId,
      active.clipId,
      {
        start: active.preview.startTick,
        duration: active.preview.durationTick,
      },
      active.gestureId,
    );
  }

  function handleDoubleClick(event: MouseEvent): void {
    if (!project) return;
    const { x, y } = pointerCoords(event);
    const idx = trackIndexAtY(y);
    const track = project.tracks[idx];
    if (!track) return;

    const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
    if (hit) {
      daw.selectClip(track.id, hit.clip.id);
      daw.activeTab = 'piano-roll';
      return;
    }

    const barTicks = ticksPerBar(project.time_sig_num, project.time_sig_den);
    const start = snapTick(xToTick(x, pxPerTick, scrollX), barTicks);
    void daw.createClip(track.id, start, barTicks);
  }

  function handleWheel(event: WheelEvent): void {
    event.preventDefault();
    if (event.ctrlKey) {
      const factor = event.deltaY < 0 ? 1.15 : 0.87;
      pxPerTick = Math.max(0.012, Math.min(0.45, pxPerTick * factor));
      return;
    }
    if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
      const delta = Math.abs(event.deltaX) > 0 ? event.deltaX : event.deltaY;
      scrollX = Math.max(0, scrollX + delta);
    } else {
      const maxScrollY = Math.max(0, (project?.tracks.length ?? 0) * rowHeight - (viewportH - rulerHeight));
      onScrollY(Math.max(0, Math.min(maxScrollY, scrollY + event.deltaY)));
    }
  }
</script>

<section class="timeline-shell">
  <div class="timeline-canvas-wrap" bind:this={containerEl}>
    <canvas
      bind:this={canvasEl}
      aria-label="Timeline Canvas"
      style:width={`${viewportW}px`}
      style:height={`${viewportH}px`}
      onpointerdown={handlePointerDown}
      onpointermove={handlePointerMove}
      onpointerup={handlePointerUp}
      ondblclick={handleDoubleClick}
      onwheel={handleWheel}
    ></canvas>
  </div>

  <footer class="timeline-footer">
    <span class="hint">{daw.t('timeline.hint')}</span>
    <div class="zoom-controls">
      <button
        type="button"
        class="mini"
        title={daw.t('timeline.zoomOut')}
        onclick={() => (pxPerTick = Math.max(0.012, pxPerTick * 0.8))}
      >
        −
      </button>
      <span class="mono zoom-readout">{Math.round(pxPerTick * 1000)}%</span>
      <button
        type="button"
        class="mini"
        title={daw.t('timeline.zoomIn')}
        onclick={() => (pxPerTick = Math.min(0.45, pxPerTick * 1.25))}
      >
        +
      </button>
    </div>
  </footer>
</section>

<style>
  .timeline-shell {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-canvas);
    overflow: hidden;
  }

  .timeline-canvas-wrap {
    flex: 1;
    min-height: 0;
    position: relative;
    overflow: hidden;
  }

  canvas {
    display: block;
    cursor: crosshair;
  }

  .timeline-footer {
    height: 24px;
    padding: 0 10px;
    background: var(--bg-panel);
    border-top: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .hint {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .zoom-controls {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .mini {
    padding: 1px 6px;
    font-size: 11px;
  }

  .zoom-readout {
    min-width: 40px;
    text-align: center;
    font-size: 10px;
    color: var(--text-secondary);
  }
</style>
