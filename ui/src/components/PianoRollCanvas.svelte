<script lang="ts">
  // [07] 钢琴卷帘独立模块化面板：顶部 22px 可拖拽定位标尺 + 蓝图工具栏 + 左侧可试听琴键 + 视口裁剪音符网格 + 力度轨。

  import {
    clampPitch,
    drawPianoGridCanvas,
    drawPianoKeysCanvas,
    drawPianoRulerCanvas,
    type NoteDragPreview,
  } from '../lib/canvas/drawPianoRoll';
  import { nextGestureId } from '../lib/gesture';
  import {
    MIDI_COUNT,
    SNAP_OPTIONS,
    hitTestNote,
    pitchToY,
    snapNoteTick,
    yToPitch,
  } from '../lib/math/pianoRollMath';
  import { PPQ, snapTick, ticksPerBar, xToTick } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { isMidiClip } from '../lib/stores/dawHelpers';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import PianoVelocityLane from './PianoVelocityLane.svelte';

  const KEYBOARD_W = 54;
  const RULER_H = 22;
  const VELOCITY_H = 54;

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
  let snapId = $state<'1/4' | '1/8' | '1/16' | '1/32' | 'free'>('1/16');

  let activeKeyPitch = $state<number | null>(null);
  let rulerScrubbing = $state(false);
  let lastRulerSeekAt = 0;

  let dragPreview = $state<NoteDragPreview | null>(null);
  let dragAnchor = $state<{
    trackId: string;
    clipId: string;
    origPitch: number;
    origStart: number;
    origDuration: number;
    pointerStartTick: number;
    gestureId: string;
    auditionPitch: number | null;
  } | null>(null);

  const clipCtx = $derived(daw.selectedClipContext);
  const midiClip = $derived(clipCtx && isMidiClip(clipCtx.clip) ? clipCtx : null);
  const snapTicks = $derived(SNAP_OPTIONS.find((opt) => opt.id === snapId)?.ticks ?? PPQ / 4);
  const barTicks = $derived(
    daw.project ? ticksPerBar(daw.project.time_sig_num, daw.project.time_sig_den) : 3840,
  );
  const scrubbing = $derived(rulerScrubbing || telemetry.isScrubbing);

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
    if (canvas.width !== tw || canvas.height !== th) {
      canvas.width = tw;
      canvas.height = th;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    return ctx;
  }

  // 左侧静态琴键单独重绘，避免 60Hz 播放头推进时重复绘制键盘。
  $effect(() => {
    const kCanvas = keysCanvas;
    if (!kCanvas || !midiClip) return;
    const kCtx = setupCanvas(kCanvas, KEYBOARD_W, gridH);
    if (kCtx) drawPianoKeysCanvas(kCtx, KEYBOARD_W, gridH, rowHeight, scrollY, activeKeyPitch);
  });

  $effect(() => {
    const rCanvas = rulerCanvas;
    const gCanvas = gridCanvas;
    const active = midiClip;
    if (!rCanvas || !gCanvas || !active) return;

    const rCtx = setupCanvas(rCanvas, gridW, RULER_H);
    if (rCtx) {
      drawPianoRulerCanvas({
        ctx: rCtx,
        width: gridW,
        height: RULER_H,
        clip: active.clip,
        pxPerTick,
        scrollX,
        barTicks,
        timeSigNum: daw.project?.time_sig_num ?? 4,
        timeSigDen: daw.project?.time_sig_den ?? 4,
        playheadTick: telemetry.transportTick,
        scrubbing,
      });
    }

    const gCtx = setupCanvas(gCanvas, gridW, gridH);
    if (gCtx) {
      drawPianoGridCanvas({
        ctx: gCtx,
        width: gridW,
        height: gridH,
        clip: active.clip,
        pxPerTick,
        rowHeight,
        scrollX,
        scrollY,
        snapTicks,
        barTicks,
        selectedNoteIds: daw.selectedNoteIds,
        dragPreview,
        playheadTick: telemetry.transportTick,
        scrubbing,
      });
    }
  });

  function songTickFromRulerX(clientX: number, free: boolean): number {
    if (!rulerCanvas || !midiClip) return 0;
    const rect = rulerCanvas.getBoundingClientRect();
    const localRaw = xToTick(clientX - rect.left, pxPerTick, scrollX);
    const grid = snapTicks > 0 ? snapTicks : PPQ / 4;
    const localTick = free ? localRaw : snapTick(localRaw, grid);
    return midiClip.clip.start_tick + localTick;
  }

  function handleRulerPointerDown(event: PointerEvent): void {
    if (event.button !== 0 || !rulerCanvas || !midiClip) return;
    event.preventDefault();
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
    if (rulerCanvas?.hasPointerCapture(event.pointerId)) {
      rulerCanvas.releasePointerCapture(event.pointerId);
    }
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
    if (activeKeyPitch !== null) {
      void daw.auditionSelectedTrack(activeKeyPitch, false);
      activeKeyPitch = null;
    }
  }

  function handleGridPointerDown(event: PointerEvent): void {
    if (!midiClip || !gridCanvas) return;
    const rect = gridCanvas.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const hit = hitTestNote(midiClip.clip.notes, x, y, pxPerTick, rowHeight, scrollX, scrollY);

    if (event.button === 2) {
      if (hit) void daw.deleteNotes(midiClip.track.id, midiClip.clip.id, [hit.note.id]);
      return;
    }
    if (event.button !== 0) return;

    const pointerTick = xToTick(x, pxPerTick, scrollX);
    if (hit) {
      daw.selectedNoteIds = [hit.note.id];
      const mode = hit.region === 'resize-right' ? 'resize' : 'move';
      dragPreview = {
        mode,
        noteId: hit.note.id,
        pitch: hit.note.pitch,
        startTick: hit.note.start_tick,
        durationTick: hit.note.duration_tick,
        velocity: hit.note.velocity,
      };
      dragAnchor = {
        trackId: midiClip.track.id,
        clipId: midiClip.clip.id,
        origPitch: hit.note.pitch,
        origStart: hit.note.start_tick,
        origDuration: hit.note.duration_tick,
        pointerStartTick: pointerTick,
        gestureId: nextGestureId('note'),
        auditionPitch: mode === 'move' ? hit.note.pitch : null,
      };
      if (mode === 'move') void daw.auditionSelectedTrack(hit.note.pitch, true, hit.note.velocity);
    } else {
      const pitch = yToPitch(y, rowHeight, scrollY);
      const start = snapNoteTick(pointerTick, snapTicks);
      const defaultDur = snapTicks > 0 ? snapTicks : PPQ / 2;
      dragPreview = { mode: 'create', noteId: null, pitch, startTick: start, durationTick: defaultDur, velocity: 0.82 };
      dragAnchor = {
        trackId: midiClip.track.id,
        clipId: midiClip.clip.id,
        origPitch: pitch,
        origStart: start,
        origDuration: defaultDur,
        pointerStartTick: pointerTick,
        gestureId: nextGestureId('note'),
        auditionPitch: pitch,
      };
      void daw.auditionSelectedTrack(pitch, true, 0.82);
    }
    gridCanvas.setPointerCapture(event.pointerId);
  }

  function handleGridPointerMove(event: PointerEvent): void {
    if (!dragPreview || !dragAnchor || !gridCanvas) return;
    const rect = gridCanvas.getBoundingClientRect();
    const curTick = xToTick(event.clientX - rect.left, pxPerTick, scrollX);
    const minDur = snapTicks > 0 ? snapTicks : 60;

    if (dragPreview.mode === 'create') {
      const endTick = snapNoteTick(curTick, snapTicks);
      dragPreview = { ...dragPreview, durationTick: Math.max(minDur, endTick - dragAnchor.origStart) };
    } else if (dragPreview.mode === 'resize') {
      const delta = curTick - dragAnchor.pointerStartTick;
      dragPreview = { ...dragPreview, durationTick: Math.max(minDur, snapNoteTick(dragAnchor.origDuration + delta, snapTicks)) };
    } else {
      const delta = curTick - dragAnchor.pointerStartTick;
      const nextStart = snapNoteTick(Math.max(0, dragAnchor.origStart + delta), snapTicks);
      const nextPitch = clampPitch(yToPitch(event.clientY - rect.top, rowHeight, scrollY));
      if (nextPitch !== dragAnchor.auditionPitch) {
        if (dragAnchor.auditionPitch !== null) void daw.auditionSelectedTrack(dragAnchor.auditionPitch, false);
        dragAnchor.auditionPitch = nextPitch;
        void daw.auditionSelectedTrack(nextPitch, true, dragPreview.velocity);
      }
      dragPreview = { ...dragPreview, startTick: nextStart, pitch: nextPitch };
    }
  }

  async function handleGridPointerUp(event: PointerEvent): Promise<void> {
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
    if (preview.pitch === anchor.origPitch && preview.startTick === anchor.origStart && preview.durationTick === anchor.origDuration) {
      return;
    }
    await daw.updateNote(
      anchor.trackId,
      anchor.clipId,
      preview.noteId,
      { pitch: preview.pitch, start: preview.startTick, duration: preview.durationTick },
      anchor.gestureId,
    );
  }

  function handleGridWheel(event: WheelEvent): void {
    event.preventDefault();
    if (event.ctrlKey) {
      pxPerTick = Math.max(0.03, Math.min(0.6, pxPerTick * (event.deltaY < 0 ? 1.15 : 0.87)));
      return;
    }
    if (event.shiftKey || Math.abs(event.deltaX) > Math.abs(event.deltaY)) {
      scrollX = Math.max(0, scrollX + (Math.abs(event.deltaX) > 0 ? event.deltaX : event.deltaY));
    } else {
      scrollY = Math.max(0, Math.min(Math.max(0, MIDI_COUNT * rowHeight - gridH), scrollY + event.deltaY));
    }
  }
</script>

<section class="piano-roll">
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
    <div class="toolbar">
      <label class="tool-group">
        <span class="tool-label">{daw.t('piano.snap')}</span>
        <select class="mono" bind:value={snapId}>
          {#each SNAP_OPTIONS as opt}
            <option value={opt.id}>{opt.id === 'free' ? daw.t('piano.snap.free') : opt.id}</option>
          {/each}
        </select>
      </label>

      <div class="tool-group">
        <span class="tool-label">{daw.t('piano.keyHeight')}</span>
        <button type="button" class="mini" onclick={() => (rowHeight = Math.max(10, rowHeight - 2))}>−</button>
        <span class="mono readout">{rowHeight}px</span>
        <button type="button" class="mini" onclick={() => (rowHeight = Math.min(28, rowHeight + 2))}>+</button>
      </div>

      <div class="tool-group">
        <span class="tool-label">{daw.t('piano.timeZoom')}</span>
        <button type="button" class="mini" title={daw.t('piano.zoomOut')} onclick={() => (pxPerTick = Math.max(0.03, pxPerTick * 0.8))}>−</button>
        <span class="mono readout">{Math.round(pxPerTick * 1000)}%</span>
        <button type="button" class="mini" title={daw.t('piano.zoomIn')} onclick={() => (pxPerTick = Math.min(0.6, pxPerTick * 1.25))}>+</button>
      </div>

      <span class="spacer"></span>

      <div class="tool-group">
        <button
          type="button"
          class="mini"
          class:active={daw.keyboardPianoEnabled}
          title={daw.t('piano.keyboardActive')}
          onclick={() => (daw.keyboardPianoEnabled = !daw.keyboardPianoEnabled)}
        >
          🎹
        </button>
        {#each [3, 4, 5] as oct}
          <button
            type="button"
            class="mini"
            class:active={daw.pianoOctave === oct}
            onclick={() => daw.setPianoOctave(oct)}
          >
            C{oct}
          </button>
        {/each}
      </div>
    </div>

    <div class="editor-body" bind:this={bodyEl}>
      <div class="ruler-row" style:height={`${RULER_H}px`}>
        <div class="ruler-corner mono" style:width={`${KEYBOARD_W}px`}>BAR</div>
        <canvas
          bind:this={rulerCanvas}
          class="ruler-canvas"
          aria-label="Piano Roll Playhead Ruler"
          style:width={`${gridW}px`}
          style:height={`${RULER_H}px`}
          onpointerdown={handleRulerPointerDown}
          onpointermove={handleRulerPointerMove}
          onpointerup={handleRulerPointerUp}
          onpointercancel={handleRulerPointerUp}
        ></canvas>
      </div>

      <div class="top-grid-row" style:height={`${gridH}px`}>
        <canvas
          bind:this={keysCanvas}
          class="keys-canvas"
          aria-label="Piano Keyboard"
          style:width={`${KEYBOARD_W}px`}
          style:height={`${gridH}px`}
          onpointerdown={(e) => {
            if (e.button === 0) {
              keysCanvas?.setPointerCapture(e.pointerId);
              playKeyAt(e);
            }
          }}
          onpointermove={(e) => { if (e.buttons & 1) playKeyAt(e); }}
          onpointerup={releaseActiveKey}
          onpointercancel={releaseActiveKey}
          onwheel={handleGridWheel}
        ></canvas>

        <canvas
          bind:this={gridCanvas}
          class="grid-canvas"
          aria-label="Piano Roll Note Grid"
          style:width={`${gridW}px`}
          style:height={`${gridH}px`}
          onpointerdown={handleGridPointerDown}
          onpointermove={handleGridPointerMove}
          onpointerup={handleGridPointerUp}
          oncontextmenu={(e) => e.preventDefault()}
          onwheel={handleGridWheel}
        ></canvas>
      </div>

      <PianoVelocityLane
        trackId={midiClip.track.id}
        clipId={midiClip.clip.id}
        notes={midiClip.clip.notes}
        keyboardWidth={KEYBOARD_W}
        width={gridW}
        height={VELOCITY_H}
        {pxPerTick}
        {scrollX}
      />
    </div>

    <footer class="section-foot">{daw.t('piano.hint')}</footer>
  {/if}
</section>

<style>
  .piano-roll { flex: 1; min-height: 0; display: flex; flex-direction: column; background: var(--sheet); overflow: hidden; }
  .empty-piano { flex: 1; display: flex; align-items: center; justify-content: center; color: var(--muted); font-family: var(--font-mono); font-size: 11px; padding: 16px; text-align: center; }
  .toolbar { padding: 4px 10px; background: var(--pane-head); border-bottom: 1px solid var(--line); display: flex; align-items: center; flex-wrap: wrap; gap: 8px; flex-shrink: 0; }
  .tool-group { display: inline-flex; align-items: center; gap: 4px; }
  .tool-label { font-family: var(--font-mono); font-size: 9px; color: var(--muted); }
  .toolbar select { height: 20px; padding: 0 4px; font-size: 10px; }
  .mini { height: 20px; padding: 0 6px; font-size: 10px; }
  .readout { min-width: 34px; text-align: center; font-size: 9px; color: var(--muted); }
  .spacer { flex: 1; }
  .editor-body { flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
  .ruler-row { display: flex; flex-shrink: 0; }
  .ruler-corner { background: var(--pane-head); border-right: 1px solid var(--line-strong); border-bottom: 1px solid var(--line-strong); display: flex; align-items: center; justify-content: center; font-size: 9px; color: var(--muted); flex-shrink: 0; }
  .ruler-canvas { cursor: col-resize; touch-action: none; display: block; }
  .top-grid-row { display: flex; flex-shrink: 0; }
  .keys-canvas { border-right: 1px solid var(--line-strong); cursor: pointer; flex-shrink: 0; touch-action: none; }
  .grid-canvas { cursor: crosshair; touch-action: none; }
</style>
