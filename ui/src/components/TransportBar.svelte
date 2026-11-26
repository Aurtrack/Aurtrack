<script lang="ts">
  // 顶部录音室走带栏：工程菜单、走带控制、等宽时间码、速度/拍号、循环区间、撤销重做、设备与语言切换。

  import { daw } from '../lib/stores/daw.svelte';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import {
    formatBarBeatTick,
    formatTimecode,
    ticksPerBar,
  } from '../lib/math/timelineMath';

  let menuOpen = $state(false);
  let bpmDraft = $state('120');
  let loopStartBar = $state('1');
  let loopEndBar = $state('5');

  const project = $derived(daw.project);
  const history = $derived(daw.bootstrap?.history ?? null);
  const barTicks = $derived(
    project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840,
  );
  const bbtText = $derived(
    formatBarBeatTick(
      telemetry.transportTick,
      project?.time_sig_num ?? 4,
      project?.time_sig_den ?? 4,
    ),
  );
  const timecodeText = $derived(
    formatTimecode(telemetry.transportFrame, project?.sample_rate ?? 48_000),
  );

  $effect(() => {
    if (!project) return;
    bpmDraft = String(Math.round(project.tempo_bpm * 10) / 10);
    loopStartBar = String(Math.floor(project.loop_start_tick / barTicks) + 1);
    loopEndBar = String(Math.max(2, Math.round(project.loop_end_tick / barTicks) + 1));
  });

  function commitBpm(): void {
    const parsed = Number(bpmDraft);
    if (!Number.isFinite(parsed) || parsed < 20 || parsed > 999) {
      if (project) bpmDraft = String(project.tempo_bpm);
      return;
    }
    void daw.updateProject({ tempo: parsed });
  }

  function commitTimeSig(num: number, den: number): void {
    void daw.updateProject({ time_signature: { numerator: num, denominator: den } });
  }

  function commitLoopRange(): void {
    if (!project) return;
    const startIdx = Math.max(0, Math.floor(Number(loopStartBar) - 1));
    const endIdx = Math.max(startIdx + 1, Math.floor(Number(loopEndBar) - 1));
    const totalBars = Math.max(1, Math.round(project.length_ticks / barTicks));
    const patch: Record<string, unknown> = {
      loop_start: startIdx * barTicks,
      loop_end: endIdx * barTicks,
    };
    if (endIdx > totalBars) {
      patch.length_bars = endIdx;
    }
    void daw.updateProject(patch);
  }

  function handleNewProject(): void {
    menuOpen = false;
    const name = window.prompt(
      daw.t('transport.promptNewName'),
      daw.t('transport.defaultNewName'),
    );
    if (name !== null) {
      void daw.newProject(name);
    }
  }

  function handleDeviceChange(event: Event): void {
    const val = (event.currentTarget as HTMLSelectElement).value;
    void daw.selectAudioDevice(val === '__default__' ? null : val);
  }
</script>

<header class="transport-bar">
  <div class="group brand-group">
    <div class="brand-mark">AT</div>
    <div class="menu-wrap">
      <button
        type="button"
        class="project-btn"
        onclick={() => (menuOpen = !menuOpen)}
      >
        <span class="project-name">{project?.name ?? daw.t('transport.project')}</span>
        <span class="caret">▾</span>
      </button>
      {#if menuOpen}
        <div class="dropdown" role="menu">
          <button type="button" onclick={handleNewProject}>
            {daw.t('transport.newProject')}
          </button>
          <button type="button" onclick={() => { menuOpen = false; void daw.openProjectFolder(); }}>
            {daw.t('transport.openFolder')}
          </button>
          <button type="button" onclick={() => { menuOpen = false; void daw.saveProject(false); }}>
            {daw.t('transport.save')}
          </button>
          <button type="button" onclick={() => { menuOpen = false; void daw.saveProject(true); }}>
            {daw.t('transport.saveAs')}
          </button>
          <div class="sep"></div>
          <button type="button" onclick={() => { menuOpen = false; void daw.exportArchive(); }}>
            {daw.t('transport.exportArchive')}
          </button>
          <button type="button" onclick={() => { menuOpen = false; void daw.importArchive(); }}>
            {daw.t('transport.importArchive')}
          </button>
          <div class="sep"></div>
          <button
            type="button"
            class="highlight-item"
            onclick={() => { menuOpen = false; daw.renderModalOpen = true; }}
          >
            {daw.t('transport.exportWav')}
          </button>
        </div>
      {/if}
    </div>
  </div>

  <div class="group transport-controls">
    <button
      type="button"
      title={daw.t('transport.rewind')}
      onclick={() => void daw.stop(true)}
    >
      ⏮
    </button>
    <button
      type="button"
      class:primary={telemetry.isPlaying}
      title={daw.t('transport.play')}
      onclick={() => void daw.togglePlayback()}
    >
      {telemetry.isPlaying ? '⏸' : '▶'}
    </button>
    <button
      type="button"
      title={daw.t('transport.stop')}
      onclick={() => void daw.stop(false)}
    >
      ⏹
    </button>

    <div class="time-display mono">
      <span class="bbt">{bbtText}</span>
      <span class="clock">{timecodeText}</span>
    </div>
  </div>

  <div class="group timing-group">
    <label class="field">
      <span>{daw.t('transport.bpm')}</span>
      <input
        type="number"
        class="mono bpm-input"
        min="20"
        max="999"
        step="1"
        bind:value={bpmDraft}
        onchange={commitBpm}
      />
    </label>

    <label class="field">
      <span>{daw.t('transport.timeSig')}</span>
      <select
        class="mono"
        aria-label={daw.t('transport.timeSig')}
        value={`${project?.time_sig_num ?? 4}/${project?.time_sig_den ?? 4}`}
        onchange={(e) => {
          const [n, d] = (e.currentTarget as HTMLSelectElement).value.split('/').map(Number);
          commitTimeSig(n, d);
        }}
      >
        <option value="4/4">4/4</option>
        <option value="3/4">3/4</option>
        <option value="6/8">6/8</option>
        <option value="5/4">5/4</option>
        <option value="7/8">7/8</option>
      </select>
    </label>

    <button
      type="button"
      class:active={project?.loop_enabled}
      onclick={() => void daw.toggleLoop()}
    >
      ⟳ {daw.t('transport.loop')}
    </button>

    <div class="loop-range mono">
      <input
        type="number"
        min="1"
        max="512"
        title={daw.t('transport.loopStart')}
        bind:value={loopStartBar}
        onchange={commitLoopRange}
      />
      <span>–</span>
      <input
        type="number"
        min="2"
        max="513"
        title={daw.t('transport.loopEnd')}
        bind:value={loopEndBar}
        onchange={commitLoopRange}
      />
    </div>
  </div>

  <div class="group history-group">
    <button
      type="button"
      disabled={!history?.can_undo}
      title={history?.last_undo_label ?? daw.t('transport.undo')}
      onclick={() => void daw.undo()}
    >
      ↶ {daw.t('transport.undo')}
      <span class="count mono">{history?.undo_depth ?? 0}</span>
    </button>
    <button
      type="button"
      disabled={!history?.can_redo}
      title={history?.last_redo_label ?? daw.t('transport.redo')}
      onclick={() => void daw.redo()}
    >
      ↷ {daw.t('transport.redo')}
      <span class="count mono">{history?.redo_depth ?? 0}</span>
    </button>
  </div>

  <div class="group right-group">
    <select
      class="device-select"
      aria-label={daw.t('transport.audioDevice')}
      value={daw.bootstrap?.active_audio_device ?? '__default__'}
      onchange={handleDeviceChange}
    >
      <option value="__default__">{daw.t('transport.defaultDevice')}</option>
      {#each daw.audioDevices as dev}
        <option value={dev.name}>{dev.name} ({dev.sample_rate / 1000}kHz)</option>
      {/each}
    </select>

    <button
      type="button"
      class:active={daw.keyboardPianoEnabled}
      title={daw.t('transport.keyboardPiano')}
      onclick={() => (daw.keyboardPianoEnabled = !daw.keyboardPianoEnabled)}
    >
      ⌨ C{daw.pianoOctave}
    </button>

    <button
      type="button"
      class="accent-cyan"
      onclick={() => (daw.renderModalOpen = true)}
    >
      WAV
    </button>

    <button type="button" onclick={() => daw.toggleLocale()}>
      {daw.t('transport.localeSwitch')}
    </button>

    <span
      class="badge"
      class:ok={Boolean(daw.bootstrap?.ipc_session_file)}
      title={daw.bootstrap?.ipc_session_file ?? daw.t('app.ipc.offline')}
    >
      ● {daw.bootstrap?.ipc_session_file ? daw.t('app.ipc.connected') : daw.t('app.ipc.offline')}
    </span>
  </div>
</header>

<style>
  .transport-bar {
    height: 46px;
    padding: 0 10px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-shrink: 0;
    position: relative;
    z-index: 30;
  }

  .group {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .brand-mark {
    width: 24px;
    height: 24px;
    border-radius: 5px;
    background: linear-gradient(135deg, var(--accent-amber), #d97706);
    color: #111317;
    font-weight: 800;
    font-size: 11px;
    display: flex;
    align-items: center;
    justify-content: center;
    letter-spacing: 0.04em;
  }

  .menu-wrap {
    position: relative;
  }

  .project-btn {
    max-width: 170px;
    font-weight: 600;
  }

  .project-name {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dropdown {
    position: absolute;
    top: calc(100% + 5px);
    left: 0;
    min-width: 196px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-md);
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    z-index: 50;
  }

  .dropdown button {
    justify-content: flex-start;
    background: transparent;
    border-color: transparent;
    padding: 6px 10px;
  }

  .dropdown button:hover {
    background: var(--bg-hover);
  }

  .dropdown .highlight-item {
    color: var(--accent-cyan);
  }

  .sep {
    height: 1px;
    background: var(--border-hairline);
    margin: 3px 4px;
  }

  .time-display {
    display: flex;
    align-items: baseline;
    gap: 8px;
    background: var(--bg-input);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-sm);
    padding: 3px 10px;
  }

  .bbt {
    font-size: 14px;
    font-weight: 700;
    color: var(--accent-amber);
  }

  .clock {
    font-size: 11px;
    color: var(--text-secondary);
  }

  .field {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-secondary);
    font-size: 11px;
  }

  .bpm-input {
    width: 58px;
    text-align: right;
  }

  .loop-range {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  .loop-range input {
    width: 44px;
    text-align: center;
    padding: 3px 4px;
  }

  .count {
    font-size: 10px;
    color: var(--text-muted);
  }

  .device-select {
    max-width: 155px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
