<script lang="ts">
  // Aurtrack Studio 主蓝图外壳：单行 34px 制图顶栏、Blender 风格递归二分多面板工作区、全局快捷键与模态弹窗。

  import { onMount } from 'svelte';
  import CommandPaletteModal from './components/CommandPaletteModal.svelte';
  import LayoutNodeView from './components/layout/LayoutNodeView.svelte';
  import PluginBrowserModal from './components/PluginBrowserModal.svelte';
  import PresetBrowserModal from './components/PresetBrowserModal.svelte';
  import RenderModal from './components/RenderModal.svelte';
  import SheetHeader from './components/SheetHeader.svelte';
  import { attachGlobalShortcuts } from './lib/shortcuts';
  import { daw } from './lib/stores/daw.svelte';
  import { extensionsStore } from './lib/stores/extensions.svelte';
  import { layout } from './lib/stores/layout.svelte';
  import { recording } from './lib/stores/recording.svelte';
  import { telemetry, type RecordingPhase } from './lib/stores/telemetry.svelte';

  let prevRecordingPhase: RecordingPhase = 'idle';

  $effect(() => {
    if (daw.bootstrap) {
      void recording.refreshStatus();
    }
  });

  $effect(() => {
    const phase = telemetry.recordingPhase;
    if (prevRecordingPhase !== 'idle' && phase === 'idle') {
      recording.handleTelemetryIdle();
    }
    prevRecordingPhase = phase;
  });

  onMount(() => {
    let unlistenEvents: (() => void) | null = null;
    void daw.init().then((fn) => {
      unlistenEvents = fn;
    });

    const detachShortcuts = attachGlobalShortcuts({
      isKeyboardPianoEnabled: () => daw.keyboardPianoEnabled,
      getPianoOctave: () => daw.pianoOctave,
      setPianoOctave: (oct) => daw.setPianoOctave(oct),
      togglePlayback: () => (recording.isActive ? recording.toggleRecord() : daw.togglePlayback()),
      undo: () => daw.undo(),
      redo: () => daw.redo(),
      saveProject: () => daw.saveProject(false),
      toggleLoop: () => daw.toggleLoop(),
      deleteSelection: () => daw.deleteSelection(),
      auditionSelectedTrack: (pitch, on) => daw.auditionSelectedTrack(pitch, on),
      togglePalette: () => extensionsStore.togglePalette(),
    });

    return () => {
      detachShortcuts();
      unlistenEvents?.();
    };
  });
</script>

<main class="sheet">
  <SheetHeader />

  {#if daw.previewMode}
    <div class="preview-banner mono">{daw.t('app.previewBanner')}</div>
  {/if}

  <div class="layout-root">
    <LayoutNodeView node={layout.root} />
  </div>

  <PresetBrowserModal />
  <PluginBrowserModal />
  <RenderModal />
  <CommandPaletteModal />

  {#if daw.toast}
    <div
      class="toast mono"
      class:toast-error={daw.toast.kind === 'error'}
      class:toast-success={daw.toast.kind === 'success'}
      role="status"
    >
      {daw.toast.text}
    </div>
  {/if}
</main>

<style>
  .preview-banner {
    padding: 3px 12px;
    background: var(--selected-tint);
    border-bottom: 1px solid var(--line);
    color: var(--blue-dark);
    font-size: 10px;
    text-align: center;
    flex-shrink: 0;
  }

  .toast {
    position: fixed;
    right: 14px;
    bottom: 14px;
    max-width: 420px;
    padding: 8px 13px;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    box-shadow: 0 8px 24px rgba(27, 31, 38, 0.16);
    color: var(--ink);
    font-size: 11px;
    z-index: 100;
  }

  .toast-success {
    border-color: var(--audio-accent);
    background: #eefaf7;
    color: var(--audio-accent);
  }

  .toast-error {
    border-color: var(--danger);
    background: #fef2f2;
    color: var(--danger);
  }
</style>
