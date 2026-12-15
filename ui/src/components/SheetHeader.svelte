<script lang="ts">
  // 顶部 34px 蓝图顶栏：左侧主菜单、中左工作区预设标签、右侧紧凑走带快捷条与音频/IPC 状态徽标。

  import { formatCompactBbt } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { layout, WORKSPACES } from '../lib/stores/layout.svelte';
  import { recording } from '../lib/stores/recording.svelte';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import MenuBar from './MenuBar.svelte';

  const project = $derived(daw.project);
  const history = $derived(daw.bootstrap?.history ?? null);
  const recPhase = $derived(recording.phase);
  const bbtText = $derived(
    formatCompactBbt(
      telemetry.transportTick,
      project?.time_sig_num ?? 4,
      project?.time_sig_den ?? 4,
    ),
  );
  const formattedRate = $derived(
    (project?.sample_rate ?? 48_000).toLocaleString('en-US'),
  );
</script>

<header class="sheet-head">
  <MenuBar />

  <nav class="workspace-tabs" aria-label={daw.t('workspace.label')}>
    {#each WORKSPACES as ws}
      <button
        type="button"
        class="workspace-tab"
        class:active={layout.activeWorkspace === ws.id}
        onclick={() => layout.setWorkspace(ws.id)}
      >
        {daw.t(ws.labelKey)}
      </button>
    {/each}
  </nav>

  <div class="quick-strip">
    <div class="transport-mini">
      <button
        type="button"
        class="icon-btn"
        title={daw.t('transport.rewind')}
        onclick={() => void daw.stop(true).finally(() => void recording.refreshStatus())}
      >
        ⏮
      </button>
      <button
        type="button"
        class="icon-btn"
        class:primary={telemetry.isPlaying || recording.isActive}
        title={telemetry.isPlaying || recording.isActive ? daw.t('transport.stop') : daw.t('transport.play')}
        onclick={() => void (recording.isActive ? recording.toggleRecord() : daw.togglePlayback())}
      >
        {telemetry.isPlaying || recording.isActive ? '■' : '▶'}
      </button>
      <button
        type="button"
        class="mini-pill rec-pill"
        class:is-recording={recPhase === 'recording'}
        class:is-countin={recPhase === 'counting_in'}
        disabled={recording.busy}
        aria-pressed={recording.isActive}
        title={recording.isActive ? daw.t('recording.stop') : daw.t('recording.start')}
        onclick={() => void recording.toggleRecord()}
      >
        {recPhase === 'counting_in' ? `● ${Math.max(1, recording.countInBeats)}` : '● REC'}
      </button>
      <span class="bbt-readout mono" title={project?.name ?? ''}>{bbtText}</span>
      <button
        type="button"
        class="mini-pill"
        class:active={project?.loop_enabled}
        title={daw.t('transport.loop')}
        onclick={() => void daw.toggleLoop()}
      >
        LOOP
      </button>
      <button
        type="button"
        class="mini-pill"
        class:active={recording.status.metronome_enabled}
        aria-pressed={recording.status.metronome_enabled}
        title={daw.t('metronome.label')}
        onclick={() => void recording.setMetronome(!recording.status.metronome_enabled)}
      >
        {daw.t('metronome.short')}
      </button>
    </div>

    <div class="divider"></div>

    <button
      type="button"
      class="mini-pill"
      class:active={daw.keyboardPianoEnabled}
      title={daw.t('transport.keyboardPiano')}
      onclick={() => (daw.keyboardPianoEnabled = !daw.keyboardPianoEnabled)}
    >
      🎹 C{daw.pianoOctave}
    </button>

    <div class="undo-mini">
      <button
        type="button"
        class="icon-btn"
        disabled={!history?.can_undo}
        title={history?.last_undo_label ?? daw.t('transport.undo')}
        onclick={() => void daw.undo()}
      >
        ↶
      </button>
      <button
        type="button"
        class="icon-btn"
        disabled={!history?.can_redo}
        title={history?.last_redo_label ?? daw.t('transport.redo')}
        onclick={() => void daw.redo()}
      >
        ↷
      </button>
    </div>

    <div class="divider"></div>

    <span
      class="audio-meta mono"
      class:audio-on={daw.bootstrap?.audio_output_active}
      title={daw.bootstrap?.active_audio_device ?? daw.t('app.audio.inactive')}
    >
      {daw.t('header.audioRate', { rate: formattedRate })}
    </span>

    <span
      class="tag"
      class:tag-ok={Boolean(daw.bootstrap?.ipc_session_file)}
      title={daw.bootstrap?.ipc_session_file ?? daw.t('app.ipc.offline')}
    >
      {daw.previewMode
        ? daw.t('header.preview')
        : daw.bootstrap?.ipc_session_file
          ? daw.t('header.ipc')
          : daw.t('header.noAudio')}
    </span>
  </div>
</header>

<style>
  .quick-strip {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .transport-mini,
  .undo-mini {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  .icon-btn {
    height: 22px;
    min-width: 24px;
    padding: 0 5px;
    font-size: 10px;
    line-height: 1;
  }

  .mini-pill {
    height: 22px;
    padding: 0 6px;
    font-size: 9px;
    letter-spacing: 0.05em;
  }

  .rec-pill {
    color: var(--danger);
    border-color: rgba(220, 38, 38, 0.55);
    background: var(--danger-tint);
    font-weight: 700;
  }

  .rec-pill:hover:not(:disabled) {
    background: rgba(220, 38, 38, 0.2);
    border-color: var(--danger);
    color: #b91c1c;
  }

  .rec-pill.is-countin {
    background: var(--solo-tint);
    border-color: var(--solo);
    color: #b45309;
    animation: header-rec-pulse 0.7s ease-in-out infinite;
  }

  .rec-pill.is-recording {
    background: var(--danger);
    border-color: #b91c1c;
    color: #ffffff;
    animation: header-rec-pulse 0.9s ease-in-out infinite;
  }

  @keyframes header-rec-pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.65; }
  }

  .bbt-readout {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 7px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    color: var(--blue-dark);
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.04em;
  }

  .divider {
    width: 1px;
    height: 16px;
    background: var(--line);
  }

  .audio-meta {
    font-size: 10px;
    color: var(--muted);
    white-space: nowrap;
  }

  .audio-meta.audio-on {
    color: var(--ink);
  }

  .tag-ok {
    border-color: var(--audio-accent);
    color: var(--audio-accent);
    background: var(--audio-tint);
  }
</style>
