<script lang="ts">
  // 通用蓝图风格可拖拽播放进度条（Timeline 与 Transport 共用）：支持点击与连续拖动 60fps 定位播放头。

  import {
    progressRatioToTick,
    tickToProgressRatio,
  } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { telemetry } from '../lib/stores/telemetry.svelte';

  interface Props {
    compact?: boolean;
  }

  let { compact = false }: Props = $props();

  let trackEl = $state<HTMLDivElement | null>(null);
  let scrubbing = $state(false);
  let lastSeekAt = 0;

  const project = $derived(daw.project);
  const totalTicks = $derived(Math.max(1, project?.length_ticks ?? 3840 * 4));
  const playRatio = $derived(tickToProgressRatio(telemetry.transportTick, totalTicks));
  const loopStartPct = $derived(
    project?.loop_enabled ? tickToProgressRatio(project.loop_start_tick, totalTicks) * 100 : 0,
  );
  const loopEndPct = $derived(
    project?.loop_enabled ? tickToProgressRatio(project.loop_end_tick, totalTicks) * 100 : 0,
  );

  function tickFromClientX(clientX: number): number {
    if (!trackEl) return 0;
    const rect = trackEl.getBoundingClientRect();
    if (rect.width <= 0) return 0;
    const ratio = (clientX - rect.left) / rect.width;
    return progressRatioToTick(ratio, totalTicks);
  }

  function handlePointerDown(event: PointerEvent): void {
    if (event.button !== 0 || !trackEl) return;
    event.preventDefault();
    scrubbing = true;
    telemetry.beginScrub();
    trackEl.setPointerCapture(event.pointerId);

    const tick = tickFromClientX(event.clientX);
    lastSeekAt = performance.now();
    void daw.seekTick(tick, { sendBackend: true, log: false });
  }

  function handlePointerMove(event: PointerEvent): void {
    if (!scrubbing) return;
    const tick = tickFromClientX(event.clientX);
    const now = performance.now();
    const shouldSend = now - lastSeekAt >= 32;
    if (shouldSend) lastSeekAt = now;
    void daw.seekTick(tick, { sendBackend: shouldSend, log: false });
  }

  function finishScrub(event: PointerEvent): void {
    if (!scrubbing) return;
    scrubbing = false;
    if (trackEl?.hasPointerCapture(event.pointerId)) {
      trackEl.releasePointerCapture(event.pointerId);
    }
    const tick = tickFromClientX(event.clientX);
    void daw.seekTick(tick, { sendBackend: true, log: true });
    telemetry.endScrub();
  }
</script>

<div
  bind:this={trackEl}
  class="scrubber-track"
  class:compact
  class:scrubbing
  role="slider"
  tabindex="0"
  aria-label={daw.t('transport.progress')}
  aria-valuemin={0}
  aria-valuemax={totalTicks}
  aria-valuenow={telemetry.transportTick}
  onpointerdown={handlePointerDown}
  onpointermove={handlePointerMove}
  onpointerup={finishScrub}
  onpointercancel={finishScrub}
>
  {#if project?.loop_enabled && loopEndPct > loopStartPct}
    <div
      class="loop-band"
      style:left={`${loopStartPct}%`}
      style:width={`${loopEndPct - loopStartPct}%`}
    ></div>
  {/if}
  <div class="fill" style:width={`${(playRatio * 100).toFixed(3)}%`}></div>
  <div class="thumb" style:left={`${(playRatio * 100).toFixed(3)}%`}></div>
</div>

<style>
  .scrubber-track {
    position: relative;
    height: 14px;
    width: 100%;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    cursor: ew-resize;
    touch-action: none;
    overflow: hidden;
  }

  .scrubber-track.compact {
    height: 10px;
  }

  .scrubber-track:hover,
  .scrubber-track.scrubbing {
    border-color: var(--blue);
  }

  .loop-band {
    position: absolute;
    top: 0;
    bottom: 0;
    background: var(--blue-tint);
    border-left: 1px dashed var(--blue);
    border-right: 1px dashed var(--blue);
    pointer-events: none;
  }

  .fill {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    background: rgba(47, 95, 208, 0.28);
    pointer-events: none;
  }

  .thumb {
    position: absolute;
    top: -1px;
    bottom: -1px;
    width: 4px;
    transform: translateX(-50%);
    background: var(--blue-dark);
    pointer-events: none;
  }

  .scrubber-track.scrubbing .thumb {
    width: 6px;
    background: var(--blue);
  }
</style>
