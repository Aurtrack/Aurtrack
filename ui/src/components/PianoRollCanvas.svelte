<script lang="ts">
  // [07] 钢琴卷帘独立模块化面板：顶部可擦洗标尺 + 蓝图专业编曲工具栏 + 琴键 + 调式/框选音符网格 + 力度轨。

  import type { MidiExpressionLaneId } from '../lib/canvas/drawMidiExpression';
  import {
    clampPitch, drawPianoGridCanvas, drawPianoKeysCanvas, drawPianoRulerCanvas,
    type MarqueeRect, type NoteDragPreview,
  } from '../lib/canvas/drawPianoRoll';
  import { nextGestureId } from '../lib/gesture';
  import { isEditableElement } from '../lib/math/keyboardPiano';
  import { MIDI_COUNT, SNAP_OPTIONS, hitTestNote, pitchToY, snapNoteTick, yToPitch, type SnapOption } from '../lib/math/pianoRollMath';
  import { snapPitchToScale, type ScaleId } from '../lib/math/pianoScale';
  import { PPQ, snapTick, tickToX, ticksPerBar, xToTick } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { isMidiClip } from '../lib/stores/dawHelpers';
  import {
    copyNotesToClipboard, duplicateSelectedNotes, getClipboardNotes,
    pasteClipboardIntoClip, quantizeClipNotes, transposeClipNotes,
  } from '../lib/stores/dawM5Editing';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import PianoRollToolbar from './PianoRollToolbar.svelte';
  import PianoVelocityLane from './PianoVelocityLane.svelte';

  const KEYBOARD_W = 96;
  const RULER_H = 22;
  const VELOCITY_H = 76;

  interface DragAnchor {
    trackId: string; clipId: string; origPitch: number; origStart: number;
    origDuration: number; pointerStartTick: number; gestureId: string; auditionPitch: number | null;
  }

  let containerEl = $state<HTMLElement | null>(null);
  let bodyEl = $state<HTMLDivElement | null>(null);
  let rulerCanvas = $state<HTMLCanvasElement | null>(null);
  let keysCanvas = $state<HTMLCanvasElement | null>(null);
  let gridCanvas = $state<HTMLCanvasElement | null>(null);

  let gridW = $state(640);
  let gridH = $state(200);
  let rowHeight = $state(16);
  let pxPerTick = $state(0.11);
  let scrollX = $state(0);
  let scrollY = $state(Math.max(0, pitchToY(72, 16, 0)));
  let snapId = $state<SnapOption['id']>('1/16');

  let scaleRoot = $state(0);
  let scaleId = $state<ScaleId>('off');
  let scaleSnap = $state(false);
  let quantizeStrength = $state(1);
  let quantizeSwing = $state(0);
  let clipboardCount = $state(getClipboardNotes().length);

  let activeKeyPitch = $state<number | null>(null);
  let rulerScrubbing = $state(false);
  let lastRulerSeekAt = 0;

  let marqueeOrigin = $state<{ x: number; y: number } | null>(null);
  let marqueeRect = $state<MarqueeRect | null>(null);
  let dragPreview = $state<NoteDragPreview | null>(null);
  let dragAnchor = $state<DragAnchor | null>(null);
  let expressionLane = $state<MidiExpressionLaneId>('velocity');

  const clipCtx = $derived(daw.selectedClipContext);
  const midiClip = $derived(clipCtx && isMidiClip(clipCtx.clip) ? clipCtx : null);
  const isFrozen = $derived(Boolean(midiClip?.track.frozen));
  const snapTicks = $derived(SNAP_OPTIONS.find((opt) => opt.id === snapId)?.ticks ?? PPQ / 4);
  const barTicks = $derived(daw.project ? ticksPerBar(daw.project.time_sig_num, daw.project.time_sig_den) : 3840);
  const playheadRelTick = $derived(midiClip ? telemetry.transportTick - midiClip.clip.start_tick : null);
  const scrubbing = $derived(rulerScrubbing || telemetry.isScrubbing);
  const selectedNotes = $derived.by(() => {
    if (!midiClip || daw.selectedNoteIds.length === 0) return [];
    const sel = new Set(daw.selectedNoteIds);
    return midiClip.clip.notes.filter((n) => sel.has(n.id));
  });

  $effect(() => {
    if (!bodyEl) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        gridW = Math.max(160, Math.floor(entry.contentRect.width - KEYBOARD_W));
        gridH = Math.max(84, Math.floor(entry.contentRect.height - RULER_H - VELOCITY_H));
      }
    });
    ro.observe(bodyEl);
    return () => ro.disconnect();
  });

  function setupCanvas(canvas: HTMLCanvasElement, w: number, h: number): CanvasRenderingContext2D | null {
    const dpr = window.devicePixelRatio || 1;
    const tw = Math.round(w * dpr);
    const th = Math.round(h * dpr);
    if (canvas.width !== tw || canvas.height !== th) { canvas.width = tw; canvas.height = th; }
    const ctx = canvas.getContext('2d');
    if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    return ctx;
  }

  function resolvePitch(rawPitch: number): number {
    const clamped = clampPitch(rawPitch);
    return scaleSnap && scaleId !== 'off' ? snapPitchToScale(clamped, scaleRoot, scaleId) : clamped;
  }

  function focusContainer(): void {
    containerEl?.focus({ preventScroll: true });
  }

  // 左侧静态琴键单独重绘，避免 60Hz 播放头推进时重复绘制键盘。
  $effect(() => {
    if (!keysCanvas || !midiClip) return;
    const kCtx = setupCanvas(keysCanvas, KEYBOARD_W, gridH);
    if (kCtx) drawPianoKeysCanvas(kCtx, KEYBOARD_W, gridH, rowHeight, scrollY, activeKeyPitch);
  });

  $effect(() => {
    const active = midiClip;
    if (!rulerCanvas || !gridCanvas || !active) return;

    const rCtx = setupCanvas(rulerCanvas, gridW, RULER_H);
    if (rCtx) {
      drawPianoRulerCanvas({
        ctx: rCtx, width: gridW, height: RULER_H, clip: active.clip, pxPerTick, scrollX, barTicks,
        timeSigNum: daw.project?.time_sig_num ?? 4, timeSigDen: daw.project?.time_sig_den ?? 4,
        playheadTick: telemetry.transportTick, scrubbing,
      });
    }

    const gCtx = setupCanvas(gridCanvas, gridW, gridH);
    if (gCtx) {
      drawPianoGridCanvas({
        ctx: gCtx, width: gridW, height: gridH, clip: active.clip, pxPerTick, rowHeight,
        scrollX, scrollY, snapTicks, barTicks, selectedNoteIds: daw.selectedNoteIds,
        dragPreview, playheadTick: telemetry.transportTick, scrubbing, scaleRoot, scaleId, marqueeRect,
      });
    }
  });

  function runQuantize(humanize: boolean): void {
    if (!midiClip || isFrozen || midiClip.clip.notes.length === 0) return;
    const gridTicks = snapTicks > 0 ? snapTicks : 240;
    const noteIds = daw.selectedNoteIds.length > 0 ? [...daw.selectedNoteIds] : undefined;
    void quantizeClipNotes(
      midiClip.track.id,
      midiClip.clip.id,
      humanize
        ? { noteIds, gridTicks, strength: 0, swing: 0, humanizeTick: 18, humanizeVelocity: 0.08 }
        : { noteIds, gridTicks, strength: quantizeStrength, swing: quantizeSwing },
    );
  }

  function handleTranspose(semitones: number, selectedOnly: boolean): void {
    if (!midiClip || isFrozen) return;
    const targets = selectedNotes.length > 0 ? selectedNotes : selectedOnly ? [] : midiClip.clip.notes;
    if (targets.length > 0) void transposeClipNotes(midiClip.track.id, midiClip.clip.id, targets, semitones);
  }

  function handleCopy(): void {
    if (!midiClip || selectedNotes.length === 0) return;
    copyNotesToClipboard(selectedNotes);
    clipboardCount = getClipboardNotes().length;
  }

  function handlePaste(): void {
    if (!midiClip || isFrozen || getClipboardNotes().length === 0) return;
    const anchorRelTick = Math.max(0, telemetry.transportTick - midiClip.clip.start_tick);
    void pasteClipboardIntoClip(midiClip.track.id, midiClip.clip.id, midiClip.clip.duration_tick, anchorRelTick);
  }

  function handleDuplicate(): void {
    if (!midiClip || isFrozen || selectedNotes.length === 0) return;
    void duplicateSelectedNotes();
  }

  function handleKeyDown(event: KeyboardEvent): void {
    if (!midiClip || isEditableElement(event.target)) return;
    const mod = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();
    if (mod && !event.altKey) {
      if (key === 'a') { event.preventDefault(); daw.selectedNoteIds = midiClip.clip.notes.map((n) => n.id); }
      else if (key === 'c') { event.preventDefault(); handleCopy(); }
      else if (key === 'v') { event.preventDefault(); handlePaste(); }
      else if (key === 'd') { event.preventDefault(); handleDuplicate(); }
      return;
    }
    if (event.altKey) return;
    if (event.code === 'ArrowUp' || event.code === 'ArrowDown') {
      if (selectedNotes.length === 0) return;
      event.preventDefault();
      handleTranspose((event.code === 'ArrowUp' ? 1 : -1) * (event.shiftKey ? 12 : 1), true);
    } else if (event.code === 'KeyQ' && !event.shiftKey) {
      event.preventDefault();
      if (!event.repeat) runQuantize(false);
    } else if (event.code === 'Delete' || event.code === 'Backspace') {
      event.preventDefault();
      if (!isFrozen && !event.repeat && daw.selectedNoteIds.length > 0) {
        void daw.deleteNotes(midiClip.track.id, midiClip.clip.id, [...daw.selectedNoteIds]);
      }
    }
  }

  function songTickFromRulerX(clientX: number, free: boolean): number {
    if (!rulerCanvas || !midiClip) return 0;
    const rect = rulerCanvas.getBoundingClientRect();
    const localRaw = xToTick(clientX - rect.left, pxPerTick, scrollX);
    const grid = snapTicks > 0 ? snapTicks : PPQ / 4;
    return midiClip.clip.start_tick + (free ? localRaw : snapTick(localRaw, grid));
  }

  function handleRulerPointerDown(event: PointerEvent): void {
    if (event.button !== 0 || !rulerCanvas || !midiClip) return;
    event.preventDefault();
    focusContainer();
    rulerScrubbing = true;
    telemetry.beginScrub();
    rulerCanvas.setPointerCapture(event.pointerId);
    lastRulerSeekAt = performance.now();
    void daw.seekTick(songTickFromRulerX(event.clientX, event.altKey), { sendBackend: true, log: false });
  }

  function handleRulerPointerMove(event: PointerEvent): void {
    if (!rulerScrubbing) return;
    const now = performance.now();
    const shouldSend = now - lastRulerSeekAt >= 32;
    if (shouldSend) lastRulerSeekAt = now;
    void daw.seekTick(songTickFromRulerX(event.clientX, event.altKey), { sendBackend: shouldSend, log: false });
  }

  function handleRulerPointerUp(event: PointerEvent): void {
    if (!rulerScrubbing) return;
    rulerScrubbing = false;
    if (rulerCanvas?.hasPointerCapture(event.pointerId)) rulerCanvas.releasePointerCapture(event.pointerId);
    void daw.seekTick(songTickFromRulerX(event.clientX, event.altKey), { sendBackend: true, log: true });
    telemetry.endScrub();
  }

  function playKeyAt(event: PointerEvent): void {
    const rect = keysCanvas?.getBoundingClientRect();
    if (!rect) return;
    const pitch = yToPitch(event.clientY - rect.top, rowHeight, scrollY);
    if (pitch === activeKeyPitch) return;
    if (activeKeyPitch !== null) void daw.auditionSelectedTrack(activeKeyPitch, false);
    activeKeyPitch = pitch;
    void daw.auditionSelectedTrack(pitch, true, 0.85);
  }

  function releaseActiveKey(): void {
    if (activeKeyPitch === null) return;
    void daw.auditionSelectedTrack(activeKeyPitch, false);
    activeKeyPitch = null;
  }

  function beginMarquee(x: number, y: number, pointerId: number): void {
    marqueeOrigin = { x, y };
    marqueeRect = { x, y, w: 0, h: 0 };
    gridCanvas?.setPointerCapture(pointerId);
  }

  function startNoteDrag(preview: NoteDragPreview, pointerStartTick: number, audition: boolean, pointerId: number): void {
    if (!midiClip) return;
    dragPreview = preview;
    dragAnchor = {
      trackId: midiClip.track.id, clipId: midiClip.clip.id,
      origPitch: preview.pitch, origStart: preview.startTick, origDuration: preview.durationTick,
      pointerStartTick, gestureId: nextGestureId('note'), auditionPitch: audition ? preview.pitch : null,
    };
    if (audition) void daw.auditionSelectedTrack(preview.pitch, true, preview.velocity);
    gridCanvas?.setPointerCapture(pointerId);
  }

  function selectNotesInMarquee(box: MarqueeRect): void {
    if (!midiClip) return;
    const hits: string[] = [];
    for (const note of midiClip.clip.notes) {
      const nx = tickToX(note.start_tick, pxPerTick, scrollX);
      const nw = Math.max(6, note.duration_tick * pxPerTick);
      const ny = pitchToY(note.pitch, rowHeight, scrollY);
      if (nx < box.x + box.w && nx + nw > box.x && ny < box.y + box.h && ny + rowHeight > box.y) hits.push(note.id);
    }
    daw.selectedNoteIds = hits;
  }

  function handleGridPointerDown(event: PointerEvent): void {
    if (!midiClip || !gridCanvas) return;
    focusContainer();
    const rect = gridCanvas.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const hit = hitTestNote(midiClip.clip.notes, x, y, pxPerTick, rowHeight, scrollX, scrollY);

    if (event.button === 2) {
      if (hit) { if (!isFrozen) void daw.deleteNotes(midiClip.track.id, midiClip.clip.id, [hit.note.id]); }
      else beginMarquee(x, y, event.pointerId);
      return;
    }
    if (event.button !== 0) return;

    if (event.shiftKey) {
      if (hit) {
        const exists = daw.selectedNoteIds.includes(hit.note.id);
        daw.selectedNoteIds = exists
          ? daw.selectedNoteIds.filter((id) => id !== hit.note.id)
          : [...daw.selectedNoteIds, hit.note.id];
      } else {
        beginMarquee(x, y, event.pointerId);
      }
      return;
    }

    const pointerTick = xToTick(x, pxPerTick, scrollX);
    if (hit) {
      daw.selectedNoteIds = [hit.note.id];
      if (isFrozen) return;
      const mode = hit.region === 'resize-right' ? 'resize' : 'move';
      startNoteDrag(
        { mode, noteId: hit.note.id, pitch: hit.note.pitch, startTick: hit.note.start_tick, durationTick: hit.note.duration_tick, velocity: hit.note.velocity },
        pointerTick, mode === 'move', event.pointerId,
      );
      return;
    }

    if (isFrozen) return;
    const pitch = resolvePitch(yToPitch(y, rowHeight, scrollY));
    const start = snapNoteTick(pointerTick, snapTicks);
    const dur = snapTicks > 0 ? snapTicks : PPQ / 2;
    startNoteDrag({ mode: 'create', noteId: null, pitch, startTick: start, durationTick: dur, velocity: 0.82 }, pointerTick, true, event.pointerId);
  }

  function handleGridPointerMove(event: PointerEvent): void {
    if (!gridCanvas) return;
    const rect = gridCanvas.getBoundingClientRect();
    if (marqueeOrigin) {
      const cx = Math.max(0, Math.min(gridW, event.clientX - rect.left));
      const cy = Math.max(0, Math.min(gridH, event.clientY - rect.top));
      const box: MarqueeRect = {
        x: Math.min(marqueeOrigin.x, cx), y: Math.min(marqueeOrigin.y, cy),
        w: Math.abs(cx - marqueeOrigin.x), h: Math.abs(cy - marqueeOrigin.y),
      };
      marqueeRect = box;
      if (box.w > 2 || box.h > 2) selectNotesInMarquee(box);
      return;
    }
    if (!dragPreview || !dragAnchor) return;
    const curTick = xToTick(event.clientX - rect.left, pxPerTick, scrollX);
    const minDur = snapTicks > 0 ? snapTicks : 60;
    if (dragPreview.mode === 'create') {
      dragPreview = { ...dragPreview, durationTick: Math.max(minDur, snapNoteTick(curTick, snapTicks) - dragAnchor.origStart) };
    } else if (dragPreview.mode === 'resize') {
      dragPreview = { ...dragPreview, durationTick: Math.max(minDur, snapNoteTick(dragAnchor.origDuration + curTick - dragAnchor.pointerStartTick, snapTicks)) };
    } else {
      const nextStart = snapNoteTick(Math.max(0, dragAnchor.origStart + curTick - dragAnchor.pointerStartTick), snapTicks);
      const nextPitch = resolvePitch(yToPitch(event.clientY - rect.top, rowHeight, scrollY));
      if (nextPitch !== dragAnchor.auditionPitch) {
        if (dragAnchor.auditionPitch !== null) void daw.auditionSelectedTrack(dragAnchor.auditionPitch, false);
        dragAnchor.auditionPitch = nextPitch;
        void daw.auditionSelectedTrack(nextPitch, true, dragPreview.velocity);
      }
      dragPreview = { ...dragPreview, startTick: nextStart, pitch: nextPitch };
    }
  }

  async function handleGridPointerUp(event: PointerEvent): Promise<void> {
    if (marqueeOrigin) {
      marqueeOrigin = null;
      marqueeRect = null;
      if (gridCanvas?.hasPointerCapture(event.pointerId)) gridCanvas.releasePointerCapture(event.pointerId);
      return;
    }
    const preview = dragPreview;
    const anchor = dragAnchor;
    dragPreview = null;
    dragAnchor = null;
    if (gridCanvas?.hasPointerCapture(event.pointerId)) gridCanvas.releasePointerCapture(event.pointerId);
    if (anchor?.auditionPitch !== null && anchor?.auditionPitch !== undefined) {
      void daw.auditionSelectedTrack(anchor.auditionPitch, false);
    }
    if (!preview || !anchor) return;
    if (preview.mode === 'create') {
      await daw.addNote(anchor.trackId, anchor.clipId, preview.pitch, preview.startTick, preview.durationTick, preview.velocity);
      return;
    }
    if (!preview.noteId) return;
    if (preview.pitch === anchor.origPitch && preview.startTick === anchor.origStart && preview.durationTick === anchor.origDuration) return;
    await daw.updateNote(
      anchor.trackId, anchor.clipId, preview.noteId,
      { pitch: preview.pitch, start: preview.startTick, duration: preview.durationTick },
      anchor.gestureId,
    );
  }

  function handleGridWheel(event: WheelEvent): void {
    event.preventDefault();
    if (event.ctrlKey) {
      pxPerTick = Math.max(0.03, Math.min(0.6, pxPerTick * (event.deltaY < 0 ? 1.15 : 0.87)));
    } else if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
      scrollX = Math.max(0, scrollX + (Math.abs(event.deltaX) > 0 ? event.deltaX : event.deltaY));
    } else {
      scrollY = Math.max(0, Math.min(Math.max(0, MIDI_COUNT * rowHeight - gridH), scrollY + event.deltaY));
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="piano-roll" role="application" aria-label={daw.t('piano.title')} bind:this={containerEl} tabindex="-1" onkeydown={handleKeyDown}>
  <div class="section-head">
    <span class="index">07</span>
    <span class="title">{daw.t('piano.title')}</span>
    <span class="rule"></span>
    <span class="meta">
      {#if midiClip}
        {midiClip.track.name} · {midiClip.clip.name} · {daw.t('piano.notesCount', { count: midiClip.clip.notes.length })}
      {:else}
        —
      {/if}
    </span>
  </div>

  {#if !midiClip}
    <div class="empty-piano">{daw.t('piano.emptyHint')}</div>
  {:else}
    <PianoRollToolbar
      {snapId} {rowHeight} {pxPerTick} {scaleRoot} {scaleId} {scaleSnap}
      {quantizeStrength} {quantizeSwing} disabled={isFrozen}
      hasNotes={midiClip.clip.notes.length > 0} selectedCount={selectedNotes.length} {clipboardCount}
      onSnapChange={(id) => (snapId = id)} onRowHeightChange={(next) => (rowHeight = next)}
      onPxPerTickChange={(next) => (pxPerTick = next)} onScaleRootChange={(root) => (scaleRoot = root)}
      onScaleIdChange={(id) => (scaleId = id)} onToggleScaleSnap={() => (scaleSnap = !scaleSnap)}
      onStrengthChange={(v) => (quantizeStrength = v)} onSwingChange={(v) => (quantizeSwing = v)}
      onQuantize={() => runQuantize(false)} onHumanize={() => runQuantize(true)}
      onTranspose={(st) => handleTranspose(st, false)}
      onCopy={handleCopy} onPaste={handlePaste} onDuplicate={handleDuplicate}
    />

    <div class="editor-body" bind:this={bodyEl}>
      <div class="ruler-row" style:height={`${RULER_H}px`}>
        <div class="ruler-corner mono" style:width={`${KEYBOARD_W}px`}>BAR</div>
        <canvas
          bind:this={rulerCanvas} class="ruler-canvas" aria-label="Piano Roll Playhead Ruler"
          style:width={`${gridW}px`} style:height={`${RULER_H}px`}
          onpointerdown={handleRulerPointerDown} onpointermove={handleRulerPointerMove}
          onpointerup={handleRulerPointerUp} onpointercancel={handleRulerPointerUp}
        ></canvas>
      </div>

      <div class="top-grid-row" style:height={`${gridH}px`}>
        <canvas
          bind:this={keysCanvas} class="keys-canvas" aria-label="Piano Keyboard"
          style:width={`${KEYBOARD_W}px`} style:height={`${gridH}px`}
          onpointerdown={(e) => {
            if (e.button === 0) { focusContainer(); keysCanvas?.setPointerCapture(e.pointerId); playKeyAt(e); }
          }}
          onpointermove={(e) => { if (e.buttons & 1) playKeyAt(e); }}
          onpointerup={releaseActiveKey} onpointercancel={releaseActiveKey} onwheel={handleGridWheel}
        ></canvas>

        <canvas
          bind:this={gridCanvas} class="grid-canvas" aria-label="Piano Roll Note Grid"
          style:width={`${gridW}px`} style:height={`${gridH}px`}
          onpointerdown={handleGridPointerDown} onpointermove={handleGridPointerMove}
          onpointerup={handleGridPointerUp} onpointercancel={handleGridPointerUp}
          oncontextmenu={(e) => e.preventDefault()} onwheel={handleGridWheel}
        ></canvas>
      </div>

      <PianoVelocityLane
        trackId={midiClip.track.id} clipId={midiClip.clip.id} notes={midiClip.clip.notes}
        ccEvents={midiClip.clip.cc_events} clipDuration={midiClip.clip.duration_tick}
        clipStartTick={midiClip.clip.start_tick} {snapTicks} {playheadRelTick} {barTicks}
        disabled={isFrozen} keyboardWidth={KEYBOARD_W} width={gridW} height={VELOCITY_H}
        {pxPerTick} {scrollX} onLaneChange={(lane) => (expressionLane = lane)}
      />
    </div>

    <footer class="section-foot">
      {expressionLane === 'velocity' ? daw.t('piano.hint') : daw.t('piano.expr.hint')}
    </footer>
  {/if}
</section>

<style>
  .piano-roll { flex: 1; min-height: 0; display: flex; flex-direction: column; background: var(--sheet); overflow: hidden; outline: none; }
  .empty-piano { flex: 1; display: flex; align-items: center; justify-content: center; color: var(--muted); font-family: var(--font-mono); font-size: 11px; padding: 16px; text-align: center; }
  .editor-body { flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
  .ruler-row { display: flex; flex-shrink: 0; }
  .ruler-corner { background: var(--pane-head); border-right: 1px solid var(--line-strong); border-bottom: 1px solid var(--line-strong); display: flex; align-items: center; justify-content: center; font-size: 9px; color: var(--muted); flex-shrink: 0; }
  .ruler-canvas { cursor: col-resize; touch-action: none; display: block; }
  .top-grid-row { display: flex; flex-shrink: 0; }
  .keys-canvas { border-right: 1px solid var(--line-strong); cursor: pointer; flex-shrink: 0; touch-action: none; }
  .grid-canvas { cursor: crosshair; touch-action: none; }
</style>
