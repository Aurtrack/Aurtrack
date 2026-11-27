<script lang="ts">
  // 钢琴卷帘底部力度轨：蓝图浅色柱状条，支持按住拖拽实时调整力度并提交单条撤销命令。

  import type { NoteDto } from '../lib/bindings';
  import { drawVelocityLaneCanvas } from '../lib/canvas/drawPianoRoll';
  import { nextGestureId } from '../lib/gesture';
  import { yToVelocity } from '../lib/math/pianoRollMath';
  import { tickToX } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';

  interface Props {
    trackId: string;
    clipId: string;
    notes: NoteDto[];
    keyboardWidth: number;
    width: number;
    height: number;
    pxPerTick: number;
    scrollX: number;
  }

  let { trackId, clipId, notes, keyboardWidth, width, height, pxPerTick, scrollX }: Props = $props();

  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let drag = $state<{ noteId: string; velocity: number; gestureId: string } | null>(null);

  $effect(() => {
    const canvas = canvasEl;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    const tw = Math.round(width * dpr);
    const th = Math.round(height * dpr);
    if (canvas.width !== tw || canvas.height !== th) {
      canvas.width = tw;
      canvas.height = th;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    drawVelocityLaneCanvas({
      ctx,
      width,
      height,
      notes,
      pxPerTick,
      scrollX,
      selectedNoteIds: daw.selectedNoteIds,
      velocityOverride: drag ? { noteId: drag.noteId, velocity: drag.velocity } : null,
    });
  });

  function onPointerDown(event: PointerEvent): void {
    if (!canvasEl || event.button !== 0 || notes.length === 0) return;
    const rect = canvasEl.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;

    let nearest = notes[0];
    let bestDist = Infinity;
    for (const note of notes) {
      const dist = Math.abs(tickToX(note.start_tick, pxPerTick, scrollX) - x);
      if (dist < bestDist) {
        bestDist = dist;
        nearest = note;
      }
    }
    if (bestDist > 18) return;

    daw.selectedNoteIds = [nearest.id];
    drag = {
      noteId: nearest.id,
      velocity: yToVelocity(y, height, 6),
      gestureId: nextGestureId('vel'),
    };
    canvasEl.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: PointerEvent): void {
    if (!drag || !canvasEl) return;
    const rect = canvasEl.getBoundingClientRect();
    drag = { ...drag, velocity: yToVelocity(event.clientY - rect.top, height, 6) };
  }

  async function onPointerUp(event: PointerEvent): Promise<void> {
    const active = drag;
    drag = null;
    if (canvasEl?.hasPointerCapture(event.pointerId)) {
      canvasEl.releasePointerCapture(event.pointerId);
    }
    if (!active) return;
    await daw.updateNote(
      trackId,
      clipId,
      active.noteId,
      { velocity: Math.round(active.velocity * 100) / 100 },
      active.gestureId,
    );
  }
</script>

<div class="velocity-row" style:height={`${height}px`}>
  <div class="vel-label mono" style:width={`${keyboardWidth}px`}>
    <span>{daw.t('piano.velocity')}</span>
  </div>
  <canvas
    bind:this={canvasEl}
    class="vel-canvas"
    aria-label="Note Velocity Lane"
    style:width={`${width}px`}
    style:height={`${height}px`}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
  ></canvas>
</div>

<style>
  .velocity-row {
    display: flex;
    flex-shrink: 0;
    border-top: 1px solid var(--line-strong);
  }

  .vel-label {
    background: var(--pane-head);
    border-right: 1px solid var(--line-strong);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 9px;
    color: var(--muted);
    flex-shrink: 0;
  }

  .vel-canvas {
    cursor: ns-resize;
    touch-action: none;
  }
</style>
