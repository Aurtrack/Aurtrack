<script lang="ts">
  // Aurtrack Studio 主工作区外壳：顶部走带栏、中央立体声时间线、可拖拽调高的底部工作舱与全局快捷键。

  import { onMount } from 'svelte';
  import DeviceChainView from './components/DeviceChainView.svelte';
  import MixerView from './components/MixerView.svelte';
  import PianoRollCanvas from './components/PianoRollCanvas.svelte';
  import PluginBrowserModal from './components/PluginBrowserModal.svelte';
  import RenderModal from './components/RenderModal.svelte';
  import TimelineCanvas from './components/TimelineCanvas.svelte';
  import TrackList from './components/TrackList.svelte';
  import TransportBar from './components/TransportBar.svelte';
  import { attachGlobalShortcuts } from './lib/shortcuts';
  import { daw } from './lib/stores/daw.svelte';

  const TRACK_ROW_HEIGHT = 76;
  const RULER_HEIGHT = 28;

  let timelineScrollY = $state(0);
  let dockHeight = $state(310);
  let resizingDock = $state(false);

  onMount(() => {
    let unlistenEvents: (() => void) | null = null;
    void daw.init().then((fn) => {
      unlistenEvents = fn;
    });

    const detachShortcuts = attachGlobalShortcuts({
      isKeyboardPianoEnabled: () => daw.keyboardPianoEnabled,
      getPianoOctave: () => daw.pianoOctave,
      setPianoOctave: (oct) => daw.setPianoOctave(oct),
      togglePlayback: () => daw.togglePlayback(),
      undo: () => daw.undo(),
      redo: () => daw.redo(),
      saveProject: () => daw.saveProject(false),
      toggleLoop: () => daw.toggleLoop(),
      deleteSelection: () => daw.deleteSelection(),
      auditionSelectedTrack: (pitch, on) => daw.auditionSelectedTrack(pitch, on),
    });

    return () => {
      detachShortcuts();
      unlistenEvents?.();
    };
  });

  function beginDockResize(event: PointerEvent): void {
    resizingDock = true;
    const startY = event.clientY;
    const startH = dockHeight;

    const onMove = (moveEvent: PointerEvent): void => {
      const delta = startY - moveEvent.clientY;
      const maxH = Math.max(220, window.innerHeight - 210);
      dockHeight = Math.max(180, Math.min(maxH, startH + delta));
    };

    const onUp = (): void => {
      resizingDock = false;
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  }
</script>

<main class="studio-shell" class:resizing={resizingDock}>
  <TransportBar />

  {#if daw.previewMode}
    <div class="preview-banner">{daw.t('app.previewBanner')}</div>
  {/if}

  <section class="arrangement-area">
    <TrackList
      rowHeight={TRACK_ROW_HEIGHT}
      rulerHeight={RULER_HEIGHT}
      scrollY={timelineScrollY}
      onScrollY={(next) => (timelineScrollY = next)}
    />
    <TimelineCanvas
      rowHeight={TRACK_ROW_HEIGHT}
      rulerHeight={RULER_HEIGHT}
      scrollY={timelineScrollY}
      onScrollY={(next) => (timelineScrollY = next)}
    />
  </section>

  <div
    class="split-handle"
    role="separator"
    aria-orientation="horizontal"
    aria-valuenow={dockHeight}
    aria-valuemin={180}
    aria-valuemax={600}
    onpointerdown={beginDockResize}
  ></div>

  <section class="bottom-dock" style:height={`${dockHeight}px`}>
    <nav class="dock-tabs" aria-label="Workspace Tabs">
      <div class="tabs-left">
        <button
          type="button"
          class="tab-btn"
          class:active={daw.activeTab === 'piano-roll'}
          onclick={() => (daw.activeTab = 'piano-roll')}
        >
          {daw.t('app.tab.pianoRoll')}
        </button>
        <button
          type="button"
          class="tab-btn"
          class:active={daw.activeTab === 'mixer'}
          onclick={() => (daw.activeTab = 'mixer')}
        >
          {daw.t('app.tab.mixer')}
        </button>
        <button
          type="button"
          class="tab-btn"
          class:active={daw.activeTab === 'devices'}
          onclick={() => (daw.activeTab = 'devices')}
        >
          {daw.t('app.tab.devices')}
        </button>
      </div>

      <div class="status-right">
        <span class="badge" class:ok={daw.bootstrap?.audio_output_active}>
          {daw.bootstrap?.audio_output_active ? daw.t('app.audio.active') : daw.t('app.audio.inactive')}
        </span>
        {#if daw.project}
          <span class="mono status-meta">
            {daw.project.sample_rate / 1000} kHz · Rev {daw.bootstrap?.revision ?? 0}
          </span>
        {/if}
      </div>
    </nav>

    <div class="dock-content">
      {#if daw.activeTab === 'piano-roll'}
        <PianoRollCanvas />
      {:else if daw.activeTab === 'mixer'}
        <MixerView />
      {:else}
        <DeviceChainView />
      {/if}
    </div>
  </section>

  <PluginBrowserModal />
  <RenderModal />

  {#if daw.toast}
    <div
      class="toast"
      class:toast-error={daw.toast.kind === 'error'}
      class:toast-success={daw.toast.kind === 'success'}
      role="status"
    >
      {daw.toast.text}
    </div>
  {/if}
</main>

<style>
  .studio-shell {
    width: 100vw;
    height: 100vh;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg-canvas);
  }

  .studio-shell.resizing {
    cursor: row-resize;
  }

  .preview-banner {
    padding: 4px 12px;
    background: rgba(240, 165, 0, 0.16);
    border-bottom: 1px solid rgba(240, 165, 0, 0.35);
    color: var(--accent-amber);
    font-size: 11px;
    text-align: center;
    flex-shrink: 0;
  }

  .arrangement-area {
    flex: 1;
    min-height: 150px;
    display: flex;
    overflow: hidden;
  }

  .split-handle {
    height: 5px;
    background: var(--bg-elevated);
    border-top: 1px solid var(--border-hairline);
    border-bottom: 1px solid var(--border-hairline);
    cursor: row-resize;
    flex-shrink: 0;
    transition: background-color 0.12s ease;
  }

  .split-handle:hover {
    background: var(--accent-amber-dim);
  }

  .bottom-dock {
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    background: var(--bg-panel);
    overflow: hidden;
  }

  .dock-tabs {
    height: 32px;
    padding: 0 10px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-shrink: 0;
  }

  .tabs-left,
  .status-right {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .tab-btn {
    background: transparent;
    border-color: transparent;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    height: 32px;
    padding: 0 12px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .tab-btn.active {
    background: transparent;
    border-color: transparent;
    border-bottom-color: var(--accent-amber);
    color: var(--accent-amber);
  }

  .status-meta {
    font-size: 10px;
    color: var(--text-muted);
  }

  .dock-content {
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .toast {
    position: fixed;
    right: 16px;
    bottom: 16px;
    max-width: 420px;
    padding: 9px 14px;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    box-shadow: 0 12px 30px rgba(0, 0, 0, 0.5);
    color: var(--text-primary);
    z-index: 80;
  }

  .toast-success {
    border-color: rgba(34, 197, 94, 0.55);
    color: #bbf7d0;
  }

  .toast-error {
    border-color: rgba(239, 68, 68, 0.6);
    background: #2b1719;
    color: #fecaca;
  }
</style>
