<script lang="ts">
  // [01] 时间线独立模块化面板：可变行高轨道与自动化子泳道、播放头擦洗、循环边界、片段编辑与波形瓦片。

  import type { AutomationPointOverride, AutomationPointRef } from '../lib/canvas/drawAutomation';
  import { LANE_LABEL_H, drawTimelineCanvas } from '../lib/canvas/drawTimeline';
  import {
    drawTimelineAutoCrossfades, hitTestFadeHandle, type FadeEdge, type TimelineFadePreview,
  } from '../lib/canvas/drawTimelineClips';
  import { hitTestMarkerFlag, type TimelineMarkerPreview } from '../lib/canvas/drawTimelineMarkers';
  import {
    beginAutomationPointDrag, commitAutomationPointDrag, handleAutomationContextMenu,
    handleAutomationDoubleClick, hitTestAutomationRow, stepAutomationPointDrag,
    type AutomationPointDrag, type AutomationViewportCtx,
  } from '../lib/canvas/timelineAutomationPointer';
  import {
    commitBaseTimelineDrag, scrubTickFromX, startClipDrag, startFadeDrag, startLoopDrag,
    stepBaseTimelineDrag, type BaseTimelineDrag,
  } from '../lib/canvas/timelineDrag';
  import { nextGestureId } from '../lib/gesture';
  import { isEditableElement } from '../lib/math/keyboardPiano';
  import {
    DEFAULT_AUTO_LANE_HEIGHT, DEFAULT_TRACK_ROW_HEIGHT, buildTimelineRows,
    findRowAtContentY, visibleRows, type TimelineRowLayout,
  } from '../lib/math/timelineLayout';
  import {
    PPQ, formatBarBeatTick, hitTestClip, hitTestLoopEdge, isPlayheadScrubHit, snapTick, ticksPerBar, xToTick,
  } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { buildTrackLaneMap } from '../lib/stores/dawAutomation';
  import {
    MARKER_COLOR_TAGS, createMarker, deleteMarker, splitSelectedClipAtPlayhead, updateMarker,
  } from '../lib/stores/dawM5Editing';
  import { duplicateClip, toggleClipMute } from '../lib/stores/dawM9';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import AutomationLaneControls from './AutomationLaneControls.svelte';
  import ProgressScrubber from './ProgressScrubber.svelte';
  import TimelineTempoLane from './TimelineTempoLane.svelte';

  const RULER_HEIGHT = 26;
  const TEMPO_LANE_HEIGHT = 78;

  type MarkerDrag = {
    kind: 'marker'; markerId: string; origTick: number; startX: number; moved: boolean;
    gestureId: string; preview: TimelineMarkerPreview;
  };

  let panelEl = $state<HTMLElement | null>(null);
  let containerEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let viewportW = $state(760);
  let viewportH = $state(240);
  let pxPerTick = $state(0.052);
  let scrollX = $state(0);
  let scrollY = $state(0);
  let hoverCursor = $state('crosshair');

  let dragState = $state<BaseTimelineDrag | AutomationPointDrag | MarkerDrag | null>(null);
  let expandedTrackIds = $state<Set<string>>(new Set());
  let showExtraLanes = $state(true);
  let showTempoLane = $state(false);
  let hoveredPoint = $state<AutomationPointRef | null>(null);
  let hoveredLaneId = $state<string | null>(null);
  let hoveredClipId = $state<string | null>(null);
  let hoveredFade = $state<{ clipId: string; edge: FadeEdge } | null>(null);
  let hoveredMarkerId = $state<string | null>(null);
  let pendingAutoOverride = $state<AutomationPointOverride | null>(null);
  let pendingFadeOverride = $state<TimelineFadePreview | null>(null);
  let pendingMarkerOverride = $state<TimelineMarkerPreview | null>(null);

  const project = $derived(daw.project);
  const gridTicks = $derived(PPQ / 2);
  const tempoEventCount = $derived(project ? project.tempo_events.length + project.time_sig_events.length : 0);
  const tempoLaneOffset = $derived(showTempoLane && project ? TEMPO_LANE_HEIGHT : 0);
  const canSplitClip = $derived(Boolean(daw.selectedClipContext && !daw.selectedClipContext.track.frozen));
  const sortedMarkers = $derived(project ? [...project.markers].sort((a, b) => a.tick - b.tick) : []);
  const scrubbing = $derived(dragState?.kind === 'scrub' || telemetry.isScrubbing);
  const laneMap = $derived(
    project ? buildTrackLaneMap(project)
      : { trackLaneIds: new Map<string, string[]>(), extraLaneRows: [], laneById: new Map() },
  );
  const layout = $derived(
    buildTimelineRows(
      project ? project.tracks.map((t) => t.id) : [], expandedTrackIds, laneMap.trackLaneIds,
      showExtraLanes ? laneMap.extraLaneRows : [], DEFAULT_TRACK_ROW_HEIGHT, DEFAULT_AUTO_LANE_HEIGHT,
    ),
  );
  const livePointOverride = $derived<AutomationPointOverride | null>(
    dragState?.kind === 'auto-point'
      ? { laneId: dragState.laneId, pointId: dragState.pointId, tick: dragState.lastTick, value: dragState.lastValue }
      : pendingAutoOverride,
  );
  const hasVisibleAuto = $derived(
    visibleRows(layout.rows, scrollY, Math.max(0, viewportH - RULER_HEIGHT)).some((r) => r.kind === 'automation'),
  );
  const headerMeta = $derived(
    project ? `${Math.round(project.tempo_bpm)} BPM · ${project.time_sig_num}/${project.time_sig_den} · ${project.tracks.length} TRK` : '—',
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
    const maxY = Math.max(0, layout.totalHeight - Math.max(0, viewportH - RULER_HEIGHT));
    if (scrollY > maxY) scrollY = maxY;
  });

  $effect(() => {
    const canvas = canvasEl;
    const proj = project;
    if (!canvas || !proj) return;

    void daw.waveformTiles;
    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.round(viewportW * dpr);
    const targetH = Math.round(viewportH * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const draggedPoint = dragState?.kind === 'auto-point'
      ? { laneId: dragState.laneId, pointId: dragState.pointId }
      : null;

    ctx.save();
    ctx.scale(dpr, dpr);
    drawTimelineCanvas({
      ctx, width: viewportW, height: viewportH, project: proj, pxPerTick, scrollX, scrollY,
      rulerHeight: RULER_HEIGHT, rows: layout.rows, laneById: laneMap.laneById,
      playheadTick: telemetry.transportTick, scrubbing,
      selectedTrackId: daw.selectedTrackId, selectedClipId: daw.selectedClipId,
      hoveredClipId, hoveredFade,
      dragPreview: dragState?.kind === 'clip' ? dragState.preview : null,
      fadePreview: dragState?.kind === 'fade' ? dragState.preview : pendingFadeOverride,
      loopPreview: dragState?.kind === 'loop' ? dragState.preview : null,
      markerPreview: dragState?.kind === 'marker' ? dragState.preview : pendingMarkerOverride,
      hoveredMarkerId,
      hoveredPoint, draggedPoint, livePointOverride, hoveredLaneId,
      emptyText: daw.t('timeline.empty'), autoEmptyText: daw.t('automation.empty'),
      requestTile: (assetId, level, startBin, count) => daw.requestWaveformTile(assetId, level, startBin, count),
    });
    drawTimelineAutoCrossfades({
      ctx, width: viewportW, height: viewportH, project: proj, pxPerTick, scrollX, scrollY,
      rulerHeight: RULER_HEIGHT, laneLabelHeight: LANE_LABEL_H, rows: layout.rows,
      autoCrossfade: proj.auto_crossfade, dragPreview: dragState?.kind === 'clip' ? dragState.preview : null,
    });
    ctx.restore();
  });

  function pointerCoords(event: MouseEvent): { x: number; y: number } {
    const rect = canvasEl?.getBoundingClientRect();
    return rect ? { x: event.clientX - rect.left, y: event.clientY - rect.top } : { x: 0, y: 0 };
  }
  const rowAtY = (y: number): TimelineRowLayout | null =>
    y < RULER_HEIGHT ? null : findRowAtContentY(layout.rows, y - RULER_HEIGHT + scrollY);
  const autoViewport = (): AutomationViewportCtx => ({ pxPerTick, scrollX, scrollY, rulerHeight: RULER_HEIGHT, gridTicks });
  const hitMarker = (x: number, y: number) =>
    project ? hitTestMarkerFlag(project.markers, x, y, RULER_HEIGHT, pxPerTick, scrollX) : null;

  function clearHover(): void {
    hoveredPoint = null; hoveredLaneId = null; hoveredClipId = null; hoveredFade = null; hoveredMarkerId = null;
  }

  function handleSplitClip(): void {
    if (daw.selectedClipContext?.track.frozen) return;
    void splitSelectedClipAtPlayhead(telemetry.transportTick);
  }

  function handleAddMarker(): void {
    if (!project) return;
    const count = project.markers.length;
    const color = MARKER_COLOR_TAGS[count % MARKER_COLOR_TAGS.length];
    void createMarker(daw.t('timeline.markerDefaultName', { n: count + 1 }), snapTick(telemetry.transportTick, gridTicks), color);
  }

  function handleMarkerJump(event: Event): void {
    const select = event.currentTarget as HTMLSelectElement;
    const target = project?.markers.find((m) => m.id === select.value);
    select.value = '';
    if (!target) return;
    void daw.seekTick(target.tick, { sendBackend: true, log: true });
    const mx = target.tick * pxPerTick - scrollX;
    if (mx < 24 || mx > viewportW - 24) scrollX = Math.max(0, target.tick * pxPerTick - viewportW * 0.25);
  }

  async function handleDuplicateClip(): Promise<void> {
    const selected = daw.selectedClipContext;
    if (!selected || selected.track.frozen) return;
    const res = await duplicateClip(selected.track.id, selected.clip.id);
    if (res?.clip_id) {
      daw.selectClip(selected.track.id, res.clip_id);
      daw.showToast(daw.t('clip.m9.toastDuplicated', { name: res.name }), 'success');
    }
  }

  function handleKeyDown(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.altKey || isEditableElement(event.target)) return;
    const mod = event.ctrlKey || event.metaKey;
    if (mod) {
      if (!event.shiftKey && event.key.toLowerCase() === 'd') {
        const selected = daw.selectedClipContext;
        if (selected && !selected.track.frozen) {
          event.preventDefault();
          if (!event.repeat) void handleDuplicateClip();
        }
      }
      return;
    }
    if (event.repeat) return;
    if (event.code === 'KeyS') { event.preventDefault(); handleSplitClip(); }
    else if (event.code === 'KeyM') { event.preventDefault(); handleAddMarker(); }
    else if (!event.shiftKey && (event.key === '0' || event.code === 'Digit0' || event.code === 'Numpad0')) {
      const selected = daw.selectedClipContext;
      if (selected && !selected.track.frozen) {
        event.preventDefault();
        void toggleClipMute(selected.track.id, selected.clip.id, selected.clip.muted);
      }
    }
  }

  function toggleSelectedTrackAuto(): void {
    const id = daw.selectedTrackId;
    if (!id) return;
    const next = new Set(expandedTrackIds);
    if (next.has(id)) next.delete(id); else next.add(id);
    expandedTrackIds = next;
  }

  function toggleAllTracksAuto(): void {
    const ids = [...laneMap.trackLaneIds.keys()];
    expandedTrackIds = ids.length > 0 && ids.every((id) => expandedTrackIds.has(id)) ? new Set() : new Set(ids);
  }

  function handleLaneAdded(ownerTrackId: string | null): void {
    if (ownerTrackId) { const next = new Set(expandedTrackIds); next.add(ownerTrackId); expandedTrackIds = next; }
    else showExtraLanes = true;
  }

  function updateHoverCursor(x: number, y: number): void {
    if (!project || dragState) return;
    clearHover();
    const markerHit = hitMarker(x, y);
    if (markerHit) { hoveredMarkerId = markerHit.id; hoverCursor = 'grab'; return; }
    if (hitTestLoopEdge({
      pointerX: x, pointerY: y, rulerHeight: RULER_HEIGHT, loopEnabled: project.loop_enabled,
      loopStartTick: project.loop_start_tick, loopEndTick: project.loop_end_tick, pxPerTick, scrollX,
    })) { hoverCursor = 'ew-resize'; return; }
    if (y <= RULER_HEIGHT) { hoverCursor = 'col-resize'; return; }

    const row = rowAtY(y);
    if (row?.kind === 'automation') {
      hoveredLaneId = row.laneId;
      const lane = laneMap.laneById.get(row.laneId);
      const hit = lane ? hitTestAutomationRow(row, lane, x, y, autoViewport(), livePointOverride) : null;
      hoveredPoint = hit ? { laneId: lane.id, pointId: hit.id } : null;
      hoverCursor = hit ? 'grab' : 'crosshair';
      return;
    }
    if (isPlayheadScrubHit({
      pointerX: x, pointerY: y, rulerHeight: RULER_HEIGHT, playheadTick: telemetry.transportTick, pxPerTick, scrollX,
    })) { hoverCursor = 'col-resize'; return; }
    const track = row ? project.tracks[row.trackIndex] : undefined;
    if (track && row) {
      const clipLaneTop = RULER_HEIGHT + row.top - scrollY + LANE_LABEL_H;
      const clipAreaH = Math.max(24, row.height - LANE_LABEL_H);
      const fadeHit = track.frozen
        ? null
        : hitTestFadeHandle(track.clips, project, x, y, clipLaneTop, clipAreaH, pxPerTick, scrollX);
      if (fadeHit) {
        hoveredClipId = fadeHit.clip.id;
        hoveredFade = { clipId: fadeHit.clip.id, edge: fadeHit.edge };
        hoverCursor = 'ew-resize';
        return;
      }
      const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
      hoveredClipId = hit?.clip.id ?? null;
      hoverCursor = hit ? (hit.region === 'resize-right' ? 'ew-resize' : 'grab') : 'crosshair';
      return;
    }
    hoverCursor = 'crosshair';
  }

  function handlePointerDown(event: PointerEvent): void {
    if (!project || !canvasEl || event.button !== 0) return;
    panelEl?.focus({ preventScroll: true });
    const { x, y } = pointerCoords(event);

    const markerHit = hitMarker(x, y);
    if (markerHit) {
      dragState = {
        kind: 'marker', markerId: markerHit.id, origTick: markerHit.tick, startX: x, moved: false,
        gestureId: nextGestureId('marker-move'), preview: { markerId: markerHit.id, tick: markerHit.tick },
      };
      hoveredMarkerId = markerHit.id;
      hoverCursor = 'grabbing';
      canvasEl.setPointerCapture(event.pointerId);
      return;
    }

    const loopEdge = hitTestLoopEdge({
      pointerX: x, pointerY: y, rulerHeight: RULER_HEIGHT, loopEnabled: project.loop_enabled,
      loopStartTick: project.loop_start_tick, loopEndTick: project.loop_end_tick, pxPerTick, scrollX,
    });
    if (loopEdge) {
      dragState = startLoopDrag(project, loopEdge);
      hoverCursor = 'ew-resize';
      canvasEl.setPointerCapture(event.pointerId);
      return;
    }

    const row = rowAtY(y);
    if (row?.kind === 'automation') {
      if (row.trackId) daw.selectTrack(row.trackId);
      const lane = laneMap.laneById.get(row.laneId);
      const drag = lane ? beginAutomationPointDrag(row, lane, x, y, autoViewport()) : null;
      if (drag) {
        dragState = drag;
        hoveredPoint = { laneId: drag.laneId, pointId: drag.pointId };
        hoverCursor = 'grabbing';
        canvasEl.setPointerCapture(event.pointerId);
      }
      return;
    }

    if (isPlayheadScrubHit({
      pointerX: x, pointerY: y, rulerHeight: RULER_HEIGHT, playheadTick: telemetry.transportTick, pxPerTick, scrollX,
    })) {
      telemetry.beginScrub();
      dragState = { kind: 'scrub', lastSentAt: performance.now() };
      hoverCursor = 'col-resize';
      canvasEl.setPointerCapture(event.pointerId);
      void daw.seekTick(scrubTickFromX(x, pxPerTick, scrollX, event.altKey), { sendBackend: true, log: false });
      return;
    }

    const track = row ? project.tracks[row.trackIndex] : undefined;
    if (!track || !row) return;
    daw.selectTrack(track.id);
    const clipLaneTop = RULER_HEIGHT + row.top - scrollY + LANE_LABEL_H;
    const fadeDrag = startFadeDrag(
      track, project, x, y, clipLaneTop, Math.max(24, row.height - LANE_LABEL_H), pxPerTick, scrollX,
    );
    if (fadeDrag) {
      dragState = fadeDrag;
      hoveredClipId = fadeDrag.clipId;
      hoveredFade = { clipId: fadeDrag.clipId, edge: fadeDrag.edge };
      hoverCursor = 'ew-resize';
      canvasEl.setPointerCapture(event.pointerId);
      return;
    }
    const started = startClipDrag(track, x, pxPerTick, scrollX);
    if (!started) return;
    dragState = started.drag;
    hoverCursor = started.cursor;
    canvasEl.setPointerCapture(event.pointerId);
  }

  function handlePointerMove(event: PointerEvent): void {
    const { x, y } = pointerCoords(event);
    const current = dragState;
    if (!current) { updateHoverCursor(x, y); return; }
    if (current.kind === 'marker') {
      if (!current.moved && Math.abs(x - current.startX) < 3) return;
      const maxTick = project?.length_ticks ?? 3840 * 8;
      const raw = xToTick(x, pxPerTick, scrollX);
      const tick = Math.max(0, Math.min(maxTick, event.altKey ? raw : snapTick(raw, gridTicks)));
      dragState = { ...current, moved: true, preview: { markerId: current.markerId, tick } };
      return;
    }
    dragState = current.kind === 'auto-point'
      ? stepAutomationPointDrag(current, laneMap.laneById.get(current.laneId), x, y, event.shiftKey, autoViewport())
      : stepBaseTimelineDrag(current, project, x, event.altKey, pxPerTick, scrollX, gridTicks);
  }

  async function handlePointerUp(event: PointerEvent): Promise<void> {
    const active = dragState;
    if (!active) return;
    dragState = null;
    hoverCursor = 'crosshair';
    if (canvasEl?.hasPointerCapture(event.pointerId)) canvasEl.releasePointerCapture(event.pointerId);
    const { x, y } = pointerCoords(event);

    if (active.kind === 'marker') {
      if (active.moved && active.preview.tick !== active.origTick) {
        pendingMarkerOverride = active.preview;
        try { await updateMarker(active.markerId, { tick: active.preview.tick }, active.gestureId); }
        finally { pendingMarkerOverride = null; }
      } else if (!active.moved && event.type !== 'pointercancel') {
        await daw.seekTick(active.origTick, { sendBackend: true, log: true });
      }
      updateHoverCursor(x, y);
      return;
    }

    if (active.kind === 'auto-point') {
      const changed = active.moved && (active.lastTick !== active.origTick || active.lastValue !== active.origValue);
      if (changed) {
        pendingAutoOverride = {
          laneId: active.laneId, pointId: active.pointId, tick: active.lastTick, value: active.lastValue,
        };
      }
      try { await commitAutomationPointDrag(active); } finally { pendingAutoOverride = null; }
      updateHoverCursor(x, y);
      return;
    }
    if (active.kind === 'fade' && active.preview.frames !== active.origFrames) {
      pendingFadeOverride = active.preview;
      try { await commitBaseTimelineDrag(active, x, event.altKey, pxPerTick, scrollX); } finally { pendingFadeOverride = null; }
      updateHoverCursor(x, y);
      return;
    }
    await commitBaseTimelineDrag(active, x, event.altKey, pxPerTick, scrollX);
    updateHoverCursor(x, y);
  }

  function handleDoubleClick(event: MouseEvent): void {
    if (!project) return;
    const { x, y } = pointerCoords(event);
    const markerHit = hitMarker(x, y);
    if (markerHit) {
      const next = window.prompt(daw.t('timeline.markerRenamePrompt'), markerHit.name);
      const trimmed = next?.trim();
      if (trimmed && trimmed !== markerHit.name) void updateMarker(markerHit.id, { name: trimmed });
      return;
    }
    const row = rowAtY(y);
    if (!row) return;
    if (row.kind === 'automation') {
      const lane = laneMap.laneById.get(row.laneId);
      if (lane) handleAutomationDoubleClick(row, lane, x, y, event.shiftKey, autoViewport());
      return;
    }
    const track = project.tracks[row.trackIndex];
    if (!track) return;
    const hit = hitTestClip(track.clips, x, pxPerTick, scrollX);
    if (hit) { daw.selectClip(track.id, hit.clip.id); return; }
    const barTicks = ticksPerBar(project.time_sig_num, project.time_sig_den);
    void daw.createClip(track.id, snapTick(xToTick(x, pxPerTick, scrollX), barTicks), barTicks);
  }

  function handleContextMenu(event: MouseEvent): void {
    if (!project) return;
    const { x, y } = pointerCoords(event);
    const markerHit = hitMarker(x, y);
    if (markerHit) {
      event.preventDefault();
      hoveredMarkerId = null;
      void deleteMarker(markerHit.id);
      return;
    }
    const row = rowAtY(y);
    if (row?.kind !== 'automation') return;
    event.preventDefault();
    const lane = laneMap.laneById.get(row.laneId);
    if (lane && handleAutomationContextMenu(row, lane, x, y, autoViewport())) hoveredPoint = null;
  }

  function handlePointerLeave(): void {
    if (dragState) return;
    clearHover();
    hoverCursor = 'crosshair';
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
      const maxY = Math.max(0, layout.totalHeight - Math.max(0, viewportH - RULER_HEIGHT));
      scrollY = Math.max(0, Math.min(maxY, scrollY + event.deltaY));
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="timeline-panel" aria-label={daw.t('timeline.title')} tabindex="0" bind:this={panelEl} onkeydown={handleKeyDown}>
  <div class="section-head">
    <span class="index">01</span>
    <span class="title">{daw.t('timeline.title')}</span>
    <span class="rule"></span>
    <div class="tl-toolbar">
      <button type="button" class="tl-btn" disabled={!canSplitClip} title={daw.t('timeline.splitTitle')} onclick={handleSplitClip}>{daw.t('timeline.split')}</button>
      <button type="button" class="tl-btn" disabled={!project} title={daw.t('timeline.addMarkerTitle')} onclick={handleAddMarker}>{daw.t('timeline.addMarker')}</button>
      <button type="button" class="tl-btn" class:active={showTempoLane} disabled={!project} title={daw.t('tempo.laneTitle')} onclick={() => (showTempoLane = !showTempoLane)}>
        {daw.t('tempo.toggle')}{#if tempoEventCount > 0}<span class="tl-cnt">{tempoEventCount}</span>{/if}
      </button>
      {#if sortedMarkers.length > 0}
        <select class="marker-select" aria-label={daw.t('timeline.markers')} title={daw.t('timeline.markers')} onchange={handleMarkerJump}>
          <option value="">{daw.t('timeline.markers')} ({sortedMarkers.length})</option>
          {#each sortedMarkers as m (m.id)}
            <option value={m.id}>{m.name} · {formatBarBeatTick(m.tick, project?.time_sig_num ?? 4, project?.time_sig_den ?? 4).slice(0, 5)}</option>
          {/each}
        </select>
      {/if}
    </div>
    <span class="meta">{headerMeta}</span>
    <div class="zoom-group">
      <button type="button" class="mini-btn" title={daw.t('timeline.zoomOut')} onclick={() => (pxPerTick = Math.max(0.012, pxPerTick * 0.8))}>−</button>
      <span class="zoom-val mono">{Math.round(pxPerTick * 1000)}%</span>
      <button type="button" class="mini-btn" title={daw.t('timeline.zoomIn')} onclick={() => (pxPerTick = Math.min(0.45, pxPerTick * 1.25))}>+</button>
    </div>
  </div>

  <AutomationLaneControls
    {project} selectedTrack={daw.selectedTrack} rows={layout.rows} laneById={laneMap.laneById}
    {expandedTrackIds} {showExtraLanes} trackLaneIds={laneMap.trackLaneIds}
    extraLaneCount={laneMap.extraLaneRows.length} rulerHeight={RULER_HEIGHT + tempoLaneOffset} {scrollY} viewportH={viewportH + tempoLaneOffset}
    onToggleSelectedTrack={toggleSelectedTrackAuto} onToggleAllTracks={toggleAllTracksAuto}
    onToggleExtraLanes={() => (showExtraLanes = !showExtraLanes)} onLaneAdded={handleLaneAdded}
  >
    {#if showTempoLane && project}
      <TimelineTempoLane
        {project} scrollLeft={scrollX} pixelsPerTick={pxPerTick} totalTicks={project.length_ticks}
        headerWidth={0} snapTicks={gridTicks} playheadTick={telemetry.transportTick} onWheel={handleWheel}
      />
    {/if}
    <div class="timeline-canvas-wrap" bind:this={containerEl}>
      <canvas
        bind:this={canvasEl} aria-label="Timeline Canvas"
        style:width={`${viewportW}px`} style:height={`${viewportH}px`} style:cursor={hoverCursor}
        onpointerdown={handlePointerDown} onpointermove={handlePointerMove}
        onpointerup={handlePointerUp} onpointercancel={handlePointerUp}
        onpointerleave={handlePointerLeave} ondblclick={handleDoubleClick}
        oncontextmenu={handleContextMenu} onwheel={handleWheel}
      ></canvas>
    </div>
  </AutomationLaneControls>

  <div class="scrubber-strip"><ProgressScrubber compact /></div>
  <footer class="section-foot">
    <span class="hint">{hoveredLaneId || hasVisibleAuto ? daw.t('automation.hint') : showTempoLane ? daw.t('tempo.hint') : daw.t('timeline.hint')}</span>
  </footer>
</section>

<style>
  .timeline-panel {
    flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column;
    background: var(--sheet); overflow: hidden;
  }
  .timeline-panel:focus { outline: none; }
  .tl-toolbar { display: inline-flex; align-items: center; gap: 4px; flex-shrink: 0; }
  .tl-btn { height: 18px; padding: 0 6px; font-size: 9px; line-height: 1; gap: 3px; }
  .tl-cnt { font-size: 8px; opacity: 0.82; }
  .marker-select { height: 18px; max-width: 118px; padding: 0 4px; font-size: 9px; }
  .zoom-group { display: inline-flex; align-items: center; gap: 3px; }
  .mini-btn { padding: 0 5px; height: 18px; font-size: 11px; line-height: 1; }
  .zoom-val { min-width: 34px; text-align: center; font-size: 9px; color: var(--muted); }
  .timeline-canvas-wrap { flex: 1; min-height: 0; position: relative; overflow: hidden; }
  canvas { display: block; touch-action: none; }
  .scrubber-strip { padding: 4px 10px; background: var(--sheet); border-top: 1px solid var(--line); flex-shrink: 0; }
  .hint { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
