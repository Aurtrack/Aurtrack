<script lang="ts">
  // 时间线速度与拍号交互泳道：蓝图风格包络曲线、可拖拽速度控制点与顶部拍号标签。

  import type { ProjectSnapshotDto, TempoEventDto } from '../lib/bindings';
  import { nextGestureId } from '../lib/gesture';
  import { bpmAtTick, type TempoMapInput } from '../lib/math/tempoMapMath';
  import { snapTick, tickToX, xToTick } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import {
    createTempoEvent, deleteTempoEvent, setTimeSigEvent, updateTempoEvent, type TempoCurveKind,
  } from '../lib/stores/dawM7';

  interface Props {
    project: ProjectSnapshotDto; scrollLeft: number; pixelsPerTick: number; totalTicks: number;
    headerWidth?: number; snapTicks: number; playheadTick?: number; onWheel?: (event: WheelEvent) => void;
  }

  let {
    project, scrollLeft, pixelsPerTick, totalTicks,
    headerWidth = 0, snapTicks, playheadTick = 0, onWheel,
  }: Props = $props();

  const LANE_H = 56, PAD_TOP = 12, PAD_BOT = 6, VIS_MIN = 40, VIS_MAX = 240;
  const VALID_DENS = new Set([1, 2, 4, 8, 16, 32]);
  const GUIDE_BPMS = [200, 120, 60] as const;

  type TempoDrag = {
    eventId: string; origTick: number; origBpm: number; origCurve: TempoCurveKind;
    startX: number; startY: number; tick: number; bpm: number; moved: boolean; gestureId: string;
  };

  let stripEl = $state<HTMLDivElement | null>(null);
  let stripWidth = $state(640);
  let drag = $state<TempoDrag | null>(null);
  let pending = $state<{ id: string; tick: number; bpm: number } | null>(null);
  let hoveredId = $state<string | null>(null);

  const bpmToY = (bpm: number): number =>
    PAD_TOP + (1 - (Math.max(VIS_MIN, Math.min(VIS_MAX, bpm)) - VIS_MIN) / (VIS_MAX - VIS_MIN)) * (LANE_H - PAD_TOP - PAD_BOT);

  const yToBpm = (y: number): number =>
    Math.max(20, Math.min(300, VIS_MIN + (1 - (y - PAD_TOP) / (LANE_H - PAD_TOP - PAD_BOT)) * (VIS_MAX - VIS_MIN)));

  const toCurve = (c: string): TempoCurveKind => (c === 'linear' ? 'linear' : 'step');
  const fmtBpm = (v: number): string => (v % 1 === 0 ? v.toFixed(0) : v.toFixed(1));

  function resolveFreeTick(desired: number, excludeId: string | null, orig = desired): number {
    const base = Math.max(0, Math.round(Number.isFinite(desired) ? desired : 0));
    const used = new Set<number>();
    for (const ev of project.tempo_events) if (ev.id !== excludeId) used.add(Math.round(ev.tick));
    if (!used.has(base)) return base;
    const dir = base >= orig ? 1 : -1;
    for (let off = 1; off <= used.size + 2; off += 1) {
      if (base + dir * off >= 0 && !used.has(base + dir * off)) return base + dir * off;
      if (base - dir * off >= 0 && !used.has(base - dir * off)) return base - dir * off;
    }
    return base;
  }

  const effectiveEvents = $derived.by(() => {
    const ov = drag ? { id: drag.eventId, tick: drag.tick, bpm: drag.bpm } : pending;
    return project.tempo_events
      .map((ev) => (ov && ev.id === ov.id ? { ...ev, tick: ov.tick, bpm: ov.bpm } : ev))
      .sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
  });

  const curvePaths = $derived.by(() => {
    const nodes: Array<{ tick: number; bpm: number; curve: TempoCurveKind }> = [];
    if (effectiveEvents.length === 0 || effectiveEvents[0].tick > 0) {
      nodes.push({ tick: 0, bpm: project.tempo_bpm, curve: 'step' });
    }
    for (const ev of effectiveEvents) nodes.push({ tick: ev.tick, bpm: ev.bpm, curve: toCurve(ev.curve) });
    const rightX = Math.max(stripWidth + 8, tickToX(Math.max(totalTicks, nodes[nodes.length - 1].tick), pixelsPerTick, scrollLeft));
    const x0 = tickToX(nodes[0].tick, pixelsPerTick, scrollLeft);
    const parts = [`M ${x0.toFixed(1)} ${bpmToY(nodes[0].bpm).toFixed(1)}`];
    for (let i = 0; i < nodes.length - 1; i += 1) {
      const cur = nodes[i], next = nodes[i + 1];
      const nx = tickToX(next.tick, pixelsPerTick, scrollLeft), ny = bpmToY(next.bpm);
      parts.push(cur.curve === 'linear' ? `L ${nx.toFixed(1)} ${ny.toFixed(1)}` : `L ${nx.toFixed(1)} ${bpmToY(cur.bpm).toFixed(1)} L ${nx.toFixed(1)} ${ny.toFixed(1)}`);
    }
    parts.push(`L ${rightX.toFixed(1)} ${bpmToY(nodes[nodes.length - 1].bpm).toFixed(1)}`);
    const line = parts.join(' ');
    return { line, area: `${line} L ${rightX.toFixed(1)} ${LANE_H} L ${x0.toFixed(1)} ${LANE_H} Z` };
  });

  const visiblePoints = $derived(
    effectiveEvents
      .map((ev) => ({ ev, x: tickToX(ev.tick, pixelsPerTick, scrollLeft), y: bpmToY(ev.bpm) }))
      .filter((pt) => pt.ev.id === drag?.eventId || (pt.x >= -24 && pt.x <= stripWidth + 24)),
  );

  const visibleTimeSigs = $derived(
    [...project.time_sig_events]
      .sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id))
      .map((ev) => ({ ev, x: tickToX(ev.tick, pixelsPerTick, scrollLeft) }))
      .filter((it) => it.x >= -36 && it.x <= stripWidth + 36),
  );

  const playheadX = $derived(tickToX(playheadTick, pixelsPerTick, scrollLeft));
  const tempoMapInput = $derived<TempoMapInput>({
    baseBpm: project.tempo_bpm, baseNum: project.time_sig_num, baseDen: project.time_sig_den,
    sampleRate: project.sample_rate, tempoEvents: project.tempo_events, timeSigEvents: project.time_sig_events,
  });

  const activeReadout = $derived.by(() => {
    if (drag) return `${fmtBpm(drag.bpm)} ${daw.t('tempo.bpm')}`;
    const hov = hoveredId ? effectiveEvents.find((e) => e.id === hoveredId) : null;
    if (hov) {
      const mode = hov.curve === 'linear' ? daw.t('tempo.curveLinear') : daw.t('tempo.curveStep');
      return `${fmtBpm(hov.bpm)} ${daw.t('tempo.bpm')} · ${mode}`;
    }
    return `${bpmAtTick(tempoMapInput, playheadTick).toFixed(1)} ${daw.t('tempo.bpm')}`;
  });

  function localCoords(event: MouseEvent): { x: number; y: number } {
    const r = stripEl?.getBoundingClientRect();
    return r ? { x: event.clientX - r.left, y: event.clientY - r.top } : { x: 0, y: 0 };
  }

  function handlePromptAddBpm(): void {
    const tick = Math.max(0, Math.round(playheadTick));
    const raw = window.prompt(daw.t('tempo.promptBpm'), String(Math.round(bpmAtTick(tempoMapInput, tick))));
    if (raw === null) return;
    const bpm = Number(raw.trim());
    if (!Number.isFinite(bpm) || bpm < 20 || bpm > 999) return;
    const existing = project.tempo_events.find((ev) => ev.tick === tick);
    if (existing) void updateTempoEvent(existing.id, { bpm });
    else void createTempoEvent(tick, bpm, 'step');
  }

  function handlePromptAddTimeSig(): void {
    const tick = Math.max(0, Math.round(playheadTick));
    const raw = window.prompt(daw.t('tempo.promptTimeSig'), '3/4');
    const m = raw ? /^\s*(\d+)\s*\/\s*(\d+)\s*$/.exec(raw) : null;
    if (!m) return;
    const numerator = Number(m[1]), denominator = Number(m[2]);
    if (numerator < 1 || numerator > 32 || !VALID_DENS.has(denominator)) return;
    void setTimeSigEvent(tick, { numerator, denominator });
  }

  function handlePointDown(event: PointerEvent, ev: TempoEventDto): void {
    if (event.button !== 0 || !stripEl) return;
    event.stopPropagation();
    const { x, y } = localCoords(event);
    drag = {
      eventId: ev.id, origTick: ev.tick, origBpm: ev.bpm, origCurve: toCurve(ev.curve),
      startX: x, startY: y, tick: ev.tick, bpm: ev.bpm, moved: false, gestureId: nextGestureId('tempo'),
    };
    stripEl.setPointerCapture(event.pointerId);
  }

  function handleStripMove(event: PointerEvent): void {
    if (!drag) return;
    const { x, y } = localCoords(event);
    if (!drag.moved && Math.hypot(x - drag.startX, y - drag.startY) < 3) return;
    const rawTick = xToTick(x, pixelsPerTick, scrollLeft);
    const tick = resolveFreeTick(event.shiftKey ? rawTick : snapTick(rawTick, snapTicks), drag.eventId, drag.origTick);
    const rawBpm = yToBpm(y);
    const bpm = event.shiftKey ? Math.round(rawBpm * 2) / 2 : Math.round(rawBpm);
    drag = { ...drag, moved: true, tick, bpm };
  }

  async function handleStripUp(event: PointerEvent): Promise<void> {
    const active = drag;
    if (!active) return;
    drag = null;
    if (stripEl?.hasPointerCapture(event.pointerId)) stripEl.releasePointerCapture(event.pointerId);
    if (active.moved) {
      if (active.tick === active.origTick && active.bpm === active.origBpm) return;
      pending = { id: active.eventId, tick: active.tick, bpm: active.bpm };
      try { await updateTempoEvent(active.eventId, { tick: active.tick, bpm: active.bpm }, active.gestureId); }
      finally { pending = null; }
    } else if (event.type !== 'pointercancel') {
      await updateTempoEvent(active.eventId, { curve: active.origCurve === 'linear' ? 'step' : 'linear' });
    }
  }

  function handleStripDblClick(event: MouseEvent): void {
    const { x, y } = localCoords(event);
    const rawTick = xToTick(x, pixelsPerTick, scrollLeft);
    const tick = resolveFreeTick(event.shiftKey ? rawTick : snapTick(rawTick, snapTicks), null);
    void createTempoEvent(tick, Math.round(yToBpm(y)), 'step');
  }
</script>

<div class="tempo-lane" class:has-gutter={headerWidth > 0}>
  <div class="tempo-head" style:width={headerWidth > 0 ? `${headerWidth}px` : undefined}>
    <span class="tempo-title mono">{daw.t('tempo.laneTitle')}</span>
    <div class="tempo-actions">
      <button type="button" class="tempo-btn" onclick={handlePromptAddBpm}>{daw.t('tempo.addPoint')}</button>
      <button type="button" class="tempo-btn" onclick={handlePromptAddTimeSig}>{daw.t('tempo.addTimeSig')}</button>
    </div>
    {#if headerWidth === 0}<span class="tempo-spacer"></span><span class="tempo-readout mono">{activeReadout}</span>{/if}
  </div>

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="tempo-strip" style:height={`${LANE_H}px`} bind:this={stripEl} bind:clientWidth={stripWidth}
    onpointermove={handleStripMove} onpointerup={handleStripUp} onpointercancel={handleStripUp}
    ondblclick={handleStripDblClick} onwheel={onWheel}
  >
    <svg class="tempo-svg" width={stripWidth} height={LANE_H} aria-label={daw.t('tempo.laneTitle')}>
      {#each GUIDE_BPMS as g (g)}
        {@const gy = Math.round(bpmToY(g)) + 0.5}
        <line x1="0" y1={gy} x2={stripWidth} y2={gy} class="guide-line" />
        <text x={stripWidth - 4} y={gy - 2} class="guide-text">{g}</text>
      {/each}
      <path d={curvePaths.area} class="tempo-area" />
      <path d={curvePaths.line} class="tempo-curve" />
      {#if playheadX >= -2 && playheadX <= stripWidth + 2}
        <line x1={Math.round(playheadX) + 0.5} y1="0" x2={Math.round(playheadX) + 0.5} y2={LANE_H} class="playhead-line" />
      {/if}
      {#each visiblePoints as { ev, x, y } (ev.id)}
        {@const isLinear = ev.curve === 'linear'}
        {@const active = drag?.eventId === ev.id || hoveredId === ev.id}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <g
          class="tempo-pt"
          onpointerdown={(e) => handlePointDown(e, ev)}
          onpointerenter={() => (hoveredId = ev.id)}
          onpointerleave={() => { if (hoveredId === ev.id) hoveredId = null; }}
          ondblclick={(e) => e.stopPropagation()}
          oncontextmenu={(e) => { e.preventDefault(); e.stopPropagation(); void deleteTempoEvent(ev.id); }}
        >
          <circle cx={x} cy={y} r="9" fill="transparent" />
          <circle cx={x} cy={y} r={active ? 4.5 : 3.5} class="pt-dot" class:is-linear={isLinear} class:is-active={active} />
          <text x={Math.max(4, Math.min(stripWidth - 32, x + 6))} y={Math.max(11, y - 4)} class="pt-label">
            {fmtBpm(ev.bpm)}{isLinear ? '↗' : ''}
          </text>
        </g>
      {/each}
    </svg>

    {#each visibleTimeSigs as { ev, x } (ev.id)}
      <button
        type="button" class="meter-pill mono" style:left={`${x >= 0 && x < 2 ? 2 : Math.round(x)}px`}
        title={`${daw.t('tempo.meter')} ${ev.numerator}/${ev.denominator} · ${daw.t('tempo.delete')} (RMB)`}
        onpointerdown={(e) => e.stopPropagation()} ondblclick={(e) => e.stopPropagation()}
        oncontextmenu={(e) => { e.preventDefault(); e.stopPropagation(); void setTimeSigEvent(ev.tick, { remove: true }); }}
      >{ev.numerator}/{ev.denominator}</button>
    {/each}
  </div>
</div>

<style>
  .tempo-lane { display: flex; flex-direction: column; flex-shrink: 0; background: #f6f7f9; box-shadow: inset 0 -1px 0 var(--line-strong); box-sizing: border-box; }
  .tempo-lane.has-gutter { flex-direction: row; height: 56px; }
  .tempo-head { display: flex; align-items: center; gap: 6px; height: 22px; padding: 0 8px; background: var(--pane-head); border-bottom: 1px solid var(--line); flex-shrink: 0; }
  .tempo-lane.has-gutter .tempo-head { flex-direction: column; align-items: flex-start; justify-content: center; gap: 3px; height: 100%; padding: 4px 6px; border-bottom: none; border-right: 1px solid var(--line-strong); }
  .tempo-title { font-size: 9px; font-weight: 700; letter-spacing: 0.04em; color: var(--blue-dark); white-space: nowrap; }
  .tempo-actions { display: inline-flex; align-items: center; gap: 4px; }
  .tempo-btn { height: 16px; padding: 0 5px; font-size: 9px; line-height: 1; }
  .tempo-spacer { flex: 1; }
  .tempo-readout { font-size: 9px; color: var(--muted); white-space: nowrap; }
  .tempo-strip { position: relative; flex: 1; min-width: 0; overflow: hidden; cursor: crosshair; touch-action: none; }
  .tempo-svg { display: block; width: 100%; height: 100%; }
  .guide-line { stroke: rgba(141, 152, 168, 0.32); stroke-width: 1; stroke-dasharray: 3 3; }
  .guide-text { font-family: var(--font-mono); font-size: 8px; fill: rgba(95, 104, 120, 0.72); text-anchor: end; pointer-events: none; }
  .tempo-area { fill: rgba(47, 95, 208, 0.13); pointer-events: none; }
  .tempo-curve { fill: none; stroke: #2f5fd0; stroke-width: 1.5; pointer-events: none; }
  .playhead-line { stroke: rgba(30, 63, 143, 0.7); stroke-width: 1; pointer-events: none; }
  .tempo-pt { cursor: grab; }
  .tempo-pt:active { cursor: grabbing; }
  .pt-dot { fill: #ffffff; stroke: #2f5fd0; stroke-width: 1.75; }
  .pt-dot.is-linear { fill: #2f5fd0; stroke: #1e3f8f; }
  .pt-dot.is-active { stroke: #1e3f8f; stroke-width: 2; }
  .pt-label { font-family: var(--font-mono); font-size: 8px; font-weight: 700; fill: #1e3f8f; pointer-events: none; }
  .meter-pill { position: absolute; top: 2px; height: 14px; padding: 0 4px; font-size: 8px; font-weight: 700; line-height: 1; border-color: var(--blue); background: rgba(255, 255, 255, 0.94); color: var(--blue-dark); z-index: 2; }
  .meter-pill:hover { background: var(--blue-tint); }
</style>
