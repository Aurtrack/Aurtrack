<script lang="ts">
  // Aurtrack Studio 主蓝图外壳：单行 34px 制图顶栏、Blender 风格递归二分多面板工作区、全局快捷键与模态弹窗。

  import { onMount } from 'svelte';
  import CommandPaletteModal from './components/CommandPaletteModal.svelte';
  import LayoutNodeView from './components/layout/LayoutNodeView.svelte';
  import PluginBrowserModal from './components/PluginBrowserModal.svelte';
  import PresetBrowserModal from './components/PresetBrowserModal.svelte';
  import RenderModal from './components/RenderModal.svelte';
  import SheetHeader from './components/SheetHeader.svelte';
  import ShortcutHelpModal from './components/ShortcutHelpModal.svelte';
  import TemplatePickerModal from './components/TemplatePickerModal.svelte';
  import { attachGlobalShortcuts } from './lib/shortcuts';
  import { daw } from './lib/stores/daw.svelte';
  import { discardAutosaveSnapshot, recoverAutosaveProject } from './lib/stores/dawM8';
  import { extensionsStore } from './lib/stores/extensions.svelte';
  import { layout } from './lib/stores/layout.svelte';
  import { recording } from './lib/stores/recording.svelte';
  import { telemetry, type RecordingPhase } from './lib/stores/telemetry.svelte';

  let prevRecordingPhase: RecordingPhase = 'idle';
  let recoveryBusy = $state<'recover' | 'discard' | null>(null);
  let recoveryError = $state<string | null>(null);
  const recoverySnapshot = $derived(daw.bootstrap?.recovery_snapshot ?? null);

  $effect(() => {
    if (!recoverySnapshot) recoveryError = null;
  });

  function formatRecoveryTime(unixMs: number): string {
    if (!Number.isFinite(unixMs) || unixMs <= 0) return '--:--';
    const date = new Date(unixMs);
    if (Number.isNaN(date.getTime())) return '--:--';
    return date.toLocaleString(daw.locale === 'en' ? 'en-US' : 'zh-CN', {
      month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false,
    });
  }

  async function runRecoveryAction(action: 'recover' | 'discard'): Promise<void> {
    if (recoveryBusy) return;
    recoveryBusy = action;
    recoveryError = null;
    try {
      const ok = action === 'recover' ? Boolean(await recoverAutosaveProject()) : await discardAutosaveSnapshot();
      if (!ok) {
        const last = daw.commandLog[0];
        recoveryError = daw.toast?.kind === 'error' ? daw.toast.text : last && !last.ok ? last.detail : daw.t('recovery.bannerTitle');
      }
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      recoveryError = msg;
      daw.showToast(msg, 'error');
    } finally {
      recoveryBusy = null;
    }
  }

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

  {#if recoverySnapshot}
    <div class="recovery-banner" role="alert">
      <div class="recovery-copy">
        <span class="recovery-tag mono" aria-hidden="true">!</span>
        <strong class="recovery-title">{daw.t('recovery.bannerTitle')}</strong>
        <span class="recovery-detail mono">
          {daw.t('recovery.bannerDetail', {
            name: recoverySnapshot.project_name,
            revision: recoverySnapshot.revision,
            time: formatRecoveryTime(recoverySnapshot.saved_at_unix_ms),
          })}
        </span>
        {#if recoveryError}
          <span class="recovery-error mono">{recoveryError}</span>
        {/if}
      </div>
      <div class="recovery-actions">
        <button type="button" class="primary" disabled={recoveryBusy !== null} onclick={() => void runRecoveryAction('recover')}>
          {recoveryBusy === 'recover' ? daw.t('recovery.recovering') : daw.t('recovery.recover')}
        </button>
        <button type="button" class="recovery-discard" disabled={recoveryBusy !== null} onclick={() => void runRecoveryAction('discard')}>
          {daw.t('recovery.discard')}
        </button>
      </div>
    </div>
  {/if}

  {#if daw.previewMode}
    <div class="preview-banner mono">{daw.t('app.previewBanner')}</div>
  {/if}

  <div class="layout-root">
    <LayoutNodeView node={layout.root} />
  </div>

  <TemplatePickerModal />
  <ShortcutHelpModal />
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
  .recovery-banner { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 14px; padding: 6px 12px; background: #fef8e7; border-bottom: 1px solid var(--solo); border-left: 3px solid var(--solo); color: var(--ink); flex-shrink: 0; }
  .recovery-copy { display: flex; align-items: center; flex-wrap: wrap; gap: 6px 10px; min-width: 0; }
  .recovery-tag { display: inline-flex; align-items: center; justify-content: center; width: 16px; height: 16px; background: var(--solo); color: #ffffff; font-size: 10px; font-weight: 700; border-radius: var(--radius-sm); flex-shrink: 0; }
  .recovery-title { font-size: 11px; color: #92400e; letter-spacing: 0.02em; }
  .recovery-detail { font-size: 10px; color: #78350f; }
  .recovery-error { font-size: 10px; color: var(--danger); font-weight: 600; }
  .recovery-actions { display: inline-flex; align-items: center; gap: 6px; flex-shrink: 0; }
  .recovery-discard { background: transparent; border-color: rgba(146, 64, 14, 0.35); color: #78350f; }
  .recovery-discard:hover:not(:disabled) { background: rgba(217, 119, 6, 0.14); border-color: var(--solo); color: #78350f; }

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
