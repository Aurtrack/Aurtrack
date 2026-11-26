<script lang="ts">
  // 钢琴卷帘编辑器：可点击/滑奏试听的左侧琴键 + 视口裁剪音符画布 + 底部力度轨。

  import { daw } from '../lib/stores/daw.svelte';
  import { isMidiClip } from '../lib/stores/dawHelpers';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import { nextGestureId } from '../lib/gesture';
  import {
    clampPitch,
    drawPianoGridCanvas,
    drawPianoKeysCanvas,
    type NoteDragPreview,
  } from '../lib/canvas/drawPianoRoll';
  import {
    MIDI_COUNT,
    SNAP_OPTIONS,
    hitTestNote,
    pitchToY,
    snapNoteTick,
    yToPitch,
  } from '../lib/math/pianoRollMath';
  import { PPQ, ticksPerBar, xToTick } from '../lib/math/timelineMath';
  import PianoVelocityLane from './PianoVelocityLane.svelte';

  const KEYBOARD_W = 54;
  const ROW_HEIGHT = 16;
  const VELOCITY_H = 56;

  let bodyEl = $state<HTMLDivElement | null>(null);
  let keysCanvas = $state<HTMLCanvasElement | null>(null);
  let gridCanvas = $state<HTMLCanvasElement | null>(null);

  let gridW = $state(700);
  let gridH = $state(200);
  let pxPerTick = $state(0.11);
  let scrollX = $state(0);
  let scrollY = $state(Math.max(0, pitchToY(72, ROW_HEIGHT, 0)));
  let snapId = $state<'1/4' | '1/8' | '1/16' | '1/32' | 'free'>('1/16');

  let activeKeyPitch = $state<number | null>(null);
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

  $effect(() => {
    if (!bodyEl) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        gridW = Math.max(180, Math.floor(entry.contentRect.width - KEYBOARD_W));
        gridH = Math.max(96, Math.floor(entry.contentRect.height - VELOCITY_H));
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

  $effect(() => {
    const kCanvas = keysCanvas;
    const gCanvas = gridCanvas;
    const active = midiClip;
    if (!kCanvas || !gCanvas || !active) return;

    const kCtx = setupCanvas(kCanvas, KEYBOARD_W, gridH);
    if (kCtx) drawPianoKeysCanvas(kCtx, KEYBOARD_W, gridH, ROW_HEIGHT, scrollY, activeKeyPitch);

    const gCtx = setupCanvas(gCanvas, gridW, gridH);
    if (gCtx) {
      drawPianoGridCanvas({
        ctx: gCtx,
        width: gridW,
        height: gridH,
        clip: active.clip,
        pxPerTick,
        rowHeight: ROW_HEIGHT,
        scrollX,
        scrollY,
        snapTicks,
        barTicks,
        selectedNoteIds: daw.selectedNoteIds,
        dragPreview,
        playheadTick: telemetry.transportTick,
      });
    }
  });

  function playKeyAt(event: PointerEvent): void {
    const rect = keysCanvas?.getBoundingClientRect();
    if (!rect) return;
    const pitch = yToPitch(event.clientY - rect.top, ROW_HEIGHT, scrollY);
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
    const hit = hitTestNote(midiClip.clip.notes, x, y, pxPerTick, ROW_HEIGHT, scrollX, scrollY);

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
      const pitch = yToPitch(y, ROW_HEIGHT, scrollY);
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
      const nextPitch = clampPitch(yToPitch(event.clientY - rect.top, ROW_HEIGHT, scrollY));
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
      scrollY = Math.max(0, Math.min(Math.max(0, MIDI_COUNT * ROW_HEIGHT - gridH), scrollY + event.deltaY));
    }
  }
</script>

<section class="piano-roll">
  {#if !midiClip}
    <div class="empty-piano">{daw.t('piano.emptyHint')}</div>
  {:else}
    <div class="toolbar">
      <div class="left">
        <span class="badge midi">{midiClip.track.name}</span>
        <strong class="clip-title">{midiClip.clip.name}</strong>
        <span class="meta mono">{daw.t('piano.notesCount', { count: midiClip.clip.notes.length })}</span>
        {#if daw.keyboardPianoEnabled}
          <span class="badge ok">{daw.t('piano.keyboardActive')}</span>
        {/if}
      </div>

      <div class="right">
        <label class="snap-select">
          <span>{daw.t('piano.snap')}</span>
          <select class="mono" bind:value={snapId}>
            {#each SNAP_OPTIONS as opt}
              <option value={opt.id}>{opt.id === 'free' ? daw.t('piano.snap.free') : opt.id}</option>
            {/each}
          </select>
        </label>
        <button type="button" class="mini" title={daw.t('piano.zoomOut')} onclick={() => (pxPerTick = Math.max(0.03, pxPerTick * 0.8))}>−</button>
        <button type="button" class="mini" title={daw.t('piano.zoomIn')} onclick={() => (pxPerTick = Math.min(0.6, pxPerTick * 1.25))}>+</button>
      </div>
    </div>

    <div class="editor-body" bind:this={bodyEl}>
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

    <div class="piano-hint">{daw.t('piano.hint')}</div>
  {/if}
</section>

<style>
  .piano-roll { flex: 1; min-height: 0; display: flex; flex-direction: column; background: var(--bg-canvas); overflow: hidden; }
  .empty-piano { flex: 1; display: flex; align-items: center; justify-content: center; color: var(--text-muted); font-size: 12px; }
  .toolbar { height: 32px; padding: 0 10px; background: var(--bg-panel); border-bottom: 1px solid var(--border-hairline); display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-shrink: 0; }
  .left, .right { display: flex; align-items: center; gap: 8px; }
  .clip-title { font-size: 12px; }
  .meta { font-size: 11px; color: var(--text-muted); }
  .snap-select { display: inline-flex; align-items: center; gap: 5px; color: var(--text-secondary); font-size: 11px; }
  .mini { padding: 2px 7px; }
  .editor-body { flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
  .top-grid-row { display: flex; flex-shrink: 0; }
  .keys-canvas { border-right: 1px solid var(--border-hairline); cursor: pointer; flex-shrink: 0; }
  .grid-canvas { cursor: crosshair; }
  .piano-hint { height: 22px; padding: 0 10px; background: var(--bg-panel); border-top: 1px solid var(--border-hairline); display: flex; align-items: center; font-size: 10px; color: var(--text-muted); flex-shrink: 0; }
</style>
