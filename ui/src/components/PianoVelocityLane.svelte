<script lang="ts">
  // 钢琴卷帘底部多通道编辑器：支持默认音符力度柱状轨与弯音/CC1/CC11/CC64/CC74 表情曲线轨。

  import type { MidiExpressionDto, NoteDto } from '../lib/bindings';
  import {
    MIDI_EXPRESSION_LANES, drawMidiExpressionLane, filterExpressionEvents,
    getExpressionLaneDescriptor, hitTestExpressionEvent, laneToKindInput, laneYToValue,
    type MidiExpressionLaneId,
  } from '../lib/canvas/drawMidiExpression';
  import { drawVelocityLaneCanvas } from '../lib/canvas/drawPianoRoll';
  import { nextGestureId } from '../lib/gesture';
  import { yToVelocity } from '../lib/math/pianoRollMath';
  import { formatBarBeatTick, snapTick, tickToX, ticksPerBar, ticksPerBeat, xToTick } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { addMidiExpression, deleteMidiExpression, updateMidiExpression } from '../lib/stores/dawM8';

  const PREVIEW_EVENT_ID = '__expr-create-preview__';

  interface Props {
    trackId: string;
    clipId: string;
    notes: NoteDto[];
    ccEvents?: readonly MidiExpressionDto[];
    clipDuration?: number;
    clipStartTick?: number;
    snapTicks?: number;
    playheadRelTick?: number | null;
    barTicks?: number;
    disabled?: boolean;
    keyboardWidth: number;
    width: number;
    height: number;
    pxPerTick: number;
    scrollX: number;
    onLaneChange?: (lane: MidiExpressionLaneId) => void;
  }

  type ExprDragState =
    | { mode: 'move'; eventId: string; origTick: number; origValue: number; tick: number; value: number; gestureId: string }
    | { mode: 'create'; tick: number; value: number };

  let {
    trackId, clipId, notes, ccEvents = [], clipDuration = 0, clipStartTick = 0,
    snapTicks = 0, playheadRelTick = null, barTicks, disabled = false,
    keyboardWidth, width, height, pxPerTick, scrollX, onLaneChange,
  }: Props = $props();

  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let laneId = $state<MidiExpressionLaneId>('velocity');
  let velDrag = $state<{ noteId: string; velocity: number; gestureId: string } | null>(null);
  let exprDrag = $state<ExprDragState | null>(null);
  let selectedEventId = $state<string | null>(null);
  let hoveredEventId = $state<string | null>(null);

  const isVelocity = $derived(laneId === 'velocity');
  const laneDesc = $derived(getExpressionLaneDescriptor(laneId));
  const laneEvents = $derived(filterExpressionEvents(ccEvents, laneId));
  const timeSigNum = $derived(daw.project?.time_sig_num ?? 4);
  const timeSigDen = $derived(daw.project?.time_sig_den ?? 4);
  const beatTicks = $derived(ticksPerBeat(timeSigDen));
  const effectiveBarTicks = $derived(barTicks ?? ticksPerBar(timeSigNum, timeSigDen));

  const renderEvents = $derived.by((): readonly MidiExpressionDto[] => {
    if (exprDrag?.mode !== 'create') return laneEvents;
    return [
      ...laneEvents,
      {
        id: PREVIEW_EVENT_ID, tick: exprDrag.tick, value: exprDrag.value,
        kind: laneDesc.kind === 'pitch_bend' ? 'pitch_bend' : 'cc', controller: laneDesc.controller,
      },
    ];
  });

  const activePointInfo = $derived.by((): { tick: number; value: number } | null => {
    if (isVelocity) return null;
    if (exprDrag) return { tick: exprDrag.tick, value: exprDrag.value };
    if (!hoveredEventId) return null;
    const hovered = laneEvents.find((ev) => ev.id === hoveredEventId);
    return hovered ? { tick: hovered.tick, value: hovered.value } : null;
  });

  const canvasCursor = $derived.by((): string => {
    if (disabled) return 'not-allowed';
    if (isVelocity) return 'ns-resize';
    if (exprDrag) return 'grabbing';
    return hoveredEventId ? 'pointer' : 'crosshair';
  });

  const canvasTitle = $derived.by((): string | undefined => {
    if (isVelocity) return undefined;
    if (!activePointInfo) return daw.t('piano.expr.hint');
    const pos = formatBarBeatTick(clipStartTick + activePointInfo.tick, timeSigNum, timeSigDen);
    return `${daw.t(laneDesc.labelKey)} · ${pos} · ${formatExprValue(activePointInfo.value)}`;
  });

  $effect(() => {
    void [clipId, laneId];
    velDrag = null;
    exprDrag = null;
    selectedEventId = null;
    hoveredEventId = null;
  });

  $effect(() => {
    const canvas = canvasEl;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    const tw = Math.round(width * dpr);
    const th = Math.round(height * dpr);
    if (canvas.width !== tw || canvas.height !== th) { canvas.width = tw; canvas.height = th; }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    if (isVelocity) {
      drawVelocityLaneCanvas({
        ctx, width, height, notes, pxPerTick, scrollX,
        selectedNoteIds: daw.selectedNoteIds,
        velocityOverride: velDrag ? { noteId: velDrag.noteId, velocity: velDrag.velocity } : null,
      });
      return;
    }

    drawMidiExpressionLane(ctx, {
      width, height, lane: laneId, events: renderEvents, clipDurationTick: clipDuration,
      pixelsPerTick: pxPerTick, scrollX, barTicks: effectiveBarTicks, beatTicks,
      selectedEventId: exprDrag?.mode === 'create' ? PREVIEW_EVENT_ID : selectedEventId,
      hoveredEventId,
      dragOverride: exprDrag?.mode === 'move'
        ? { eventId: exprDrag.eventId, tick: exprDrag.tick, value: exprDrag.value }
        : null,
      playheadLocalTick: playheadRelTick,
    });
  });

  function formatExprValue(value: number): string {
    if (laneDesc.stepMode) return value >= 0.5 ? daw.t('piano.expr.sustainOn') : daw.t('piano.expr.sustainOff');
    if (laneDesc.bipolar) return `${value > 0.005 ? '+' : ''}${value.toFixed(2)}`;
    return String(Math.round(Math.max(0, Math.min(1, value)) * 127));
  }

  function computeExprTick(x: number, free: boolean): number {
    const raw = xToTick(x, pxPerTick, scrollX);
    const snapped = !free && snapTicks > 0 ? snapTick(raw, snapTicks) : raw;
    return clipDuration > 0 ? Math.max(0, Math.min(Math.round(clipDuration), snapped)) : Math.max(0, snapped);
  }

  function computeExprValue(y: number): number {
    const raw = laneYToValue(y, height, laneDesc.bipolar, laneDesc.stepMode);
    if (laneDesc.stepMode) return raw >= 0.5 ? 1 : 0;
    const rounded = Math.round(raw * 1000) / 1000;
    return rounded === 0 ? 0 : rounded;
  }

  function handleLaneSelect(event: Event): void {
    const next = (event.currentTarget as HTMLSelectElement).value as MidiExpressionLaneId;
    laneId = next;
    onLaneChange?.(next);
  }

  async function handleClearLane(): Promise<void> {
    if (disabled || isVelocity || laneEvents.length === 0) return;
    const ids = laneEvents.map((ev) => ev.id);
    selectedEventId = null;
    hoveredEventId = null;
    await deleteMidiExpression(trackId, clipId, ids);
  }

  function onPointerDown(event: PointerEvent): void {
    if (!canvasEl || disabled) return;
    const rect = canvasEl.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;

    if (isVelocity) {
      if (event.button !== 0 || notes.length === 0) return;
      let nearest = notes[0];
      let bestDist = Infinity;
      for (const note of notes) {
        const dist = Math.abs(tickToX(note.start_tick, pxPerTick, scrollX) - x);
        if (dist < bestDist) { bestDist = dist; nearest = note; }
      }
      if (bestDist > 18) return;
      daw.selectedNoteIds = [nearest.id];
      velDrag = { noteId: nearest.id, velocity: yToVelocity(y, height, 6), gestureId: nextGestureId('vel') };
      canvasEl.setPointerCapture(event.pointerId);
      return;
    }

    const hit = hitTestExpressionEvent(laneEvents, x, y, width, height, pxPerTick, scrollX, laneDesc.bipolar);
    if (event.button === 2) {
      event.preventDefault();
      if (hit) {
        if (selectedEventId === hit.id) selectedEventId = null;
        if (hoveredEventId === hit.id) hoveredEventId = null;
        void deleteMidiExpression(trackId, clipId, hit.id);
      }
      return;
    }
    if (event.button !== 0) return;

    if (hit) {
      selectedEventId = hit.id;
      hoveredEventId = hit.id;
      exprDrag = {
        mode: 'move', eventId: hit.id, origTick: hit.tick, origValue: hit.value,
        tick: hit.tick, value: hit.value, gestureId: nextGestureId('expr'),
      };
    } else {
      selectedEventId = null;
      exprDrag = { mode: 'create', tick: computeExprTick(x, event.altKey), value: computeExprValue(y) };
    }
    canvasEl.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: PointerEvent): void {
    if (!canvasEl) return;
    const rect = canvasEl.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;

    if (isVelocity) {
      if (velDrag) velDrag = { ...velDrag, velocity: yToVelocity(y, height, 6) };
      return;
    }
    if (exprDrag) {
      exprDrag = { ...exprDrag, tick: computeExprTick(x, event.altKey), value: computeExprValue(y) };
      return;
    }
    const hit = hitTestExpressionEvent(laneEvents, x, y, width, height, pxPerTick, scrollX, laneDesc.bipolar);
    hoveredEventId = hit?.id ?? null;
  }

  async function onPointerUp(event: PointerEvent): Promise<void> {
    if (canvasEl?.hasPointerCapture(event.pointerId)) canvasEl.releasePointerCapture(event.pointerId);
    if (velDrag) {
      const activeVel = velDrag;
      velDrag = null;
      await daw.updateNote(
        trackId, clipId, activeVel.noteId,
        { velocity: Math.round(activeVel.velocity * 100) / 100 },
        activeVel.gestureId,
      );
      return;
    }
    const activeExpr = exprDrag;
    exprDrag = null;
    if (!activeExpr) return;

    if (activeExpr.mode === 'create') {
      const kind = laneToKindInput(laneId);
      if (!kind) return;
      const res = await addMidiExpression(trackId, clipId, activeExpr.tick, kind, activeExpr.value);
      if (res?.event_id) selectedEventId = res.event_id;
      return;
    }
    if (activeExpr.tick === activeExpr.origTick && Math.abs(activeExpr.value - activeExpr.origValue) < 1e-6) return;
    await updateMidiExpression(
      trackId, clipId, activeExpr.eventId,
      { tick: activeExpr.tick, value: activeExpr.value },
      activeExpr.gestureId,
    );
  }

  function onPointerCancel(event: PointerEvent): void {
    velDrag = null;
    exprDrag = null;
    if (canvasEl?.hasPointerCapture(event.pointerId)) canvasEl.releasePointerCapture(event.pointerId);
  }

  function onPointerLeave(): void {
    if (!exprDrag) hoveredEventId = null;
  }
</script>

<div class="velocity-row" style:height={`${height}px`}>
  <div class="lane-controls" style:width={`${keyboardWidth}px`}>
    <select
      class="lane-select mono" aria-label={daw.t('piano.expr.lane')} title={daw.t(laneDesc.labelKey)}
      value={laneId} onchange={handleLaneSelect}
    >
      {#each MIDI_EXPRESSION_LANES as lane (lane.id)}
        <option value={lane.id}>{daw.t(lane.labelKey)}</option>
      {/each}
    </select>

    {#if !isVelocity}
      <div class="expr-meta mono">
        <span class="expr-badge">
          <span class="lane-dot" style:background={laneDesc.accentColor}></span>
          <span>{daw.t('piano.expr.eventsCount', { count: laneEvents.length })}</span>
        </span>
        {#if activePointInfo}<span class="expr-val">{formatExprValue(activePointInfo.value)}</span>{/if}
      </div>
      <button
        type="button" class="clear-lane-btn" disabled={disabled || laneEvents.length === 0}
        title={daw.t('piano.expr.clearLane')} onclick={() => void handleClearLane()}
      >{daw.t('piano.expr.clearLane')}</button>
    {/if}
  </div>

  <canvas
    bind:this={canvasEl} class="vel-canvas" aria-label={daw.t(laneDesc.labelKey)} title={canvasTitle}
    style:width={`${width}px`} style:height={`${height}px`} style:cursor={canvasCursor}
    onpointerdown={onPointerDown} onpointermove={onPointerMove} onpointerup={onPointerUp}
    onpointercancel={onPointerCancel} onpointerleave={onPointerLeave}
    oncontextmenu={(e) => { if (!isVelocity) e.preventDefault(); }}
  ></canvas>
</div>

<style>
  .velocity-row { display: flex; flex-shrink: 0; border-top: 1px solid var(--line-strong); }
  .lane-controls {
    background: var(--pane-head); border-right: 1px solid var(--line-strong);
    padding: 4px; display: flex; flex-direction: column; justify-content: center;
    gap: 3px; flex-shrink: 0; overflow: hidden;
  }
  .lane-select {
    width: 100%; height: 21px; padding: 0 3px; font-size: 9px;
    border: 1px solid var(--line); border-radius: var(--radius-sm);
    background: var(--surface); color: var(--ink);
  }
  .lane-select:focus { border-color: var(--blue); }
  .expr-meta {
    display: flex; align-items: center; justify-content: space-between;
    gap: 3px; font-size: 9px; line-height: 1.2; color: var(--muted); min-width: 0;
  }
  .expr-badge {
    display: inline-flex; align-items: center; gap: 3px;
    min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .lane-dot { width: 6px; height: 6px; border-radius: 50%; flex-shrink: 0; }
  .expr-val { color: var(--blue-dark); font-weight: 600; flex-shrink: 0; }
  .clear-lane-btn {
    width: 100%; height: 19px; padding: 0 4px; font-size: 8.5px; color: var(--muted);
    background: var(--surface); border: 1px solid var(--line); overflow: hidden; text-overflow: ellipsis;
  }
  .clear-lane-btn:hover:not(:disabled) { color: var(--danger); border-color: var(--danger); background: var(--danger-tint); }
  .vel-canvas { touch-action: none; display: block; }
</style>
