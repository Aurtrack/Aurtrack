<script lang="ts">
  // [06] 走带面板：大号播放/停止/复位按钮、全宽可拖拽进度条、Blender 风格数值参数网格、音频设备与 WAV 导出。

  import { onMount } from 'svelte';
  import {
    formatCompactBbt,
    formatTimecode,
    tickToFrame,
    ticksPerBar,
  } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { resetLoudnessMeter } from '../lib/stores/dawM5Editing';
  import { recording } from '../lib/stores/recording.svelte';
  import { formatLufs, telemetry } from '../lib/stores/telemetry.svelte';
  import NumberField from './NumberField.svelte';
  import ProgressScrubber from './ProgressScrubber.svelte';
  import RecordingControls from './RecordingControls.svelte';

  onMount(() => {
    void recording.refreshStatus();
  });

  const project = $derived(daw.project);
  const barTicks = $derived(
    project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840,
  );
  const lengthBars = $derived(
    project ? Math.max(1, Math.round(project.length_ticks / barTicks)) : 4,
  );
  const loopStartBar = $derived(
    project ? Math.max(1, project.loop_start_tick / barTicks + 1) : 1,
  );
  const loopEndBar = $derived(
    project ? Math.max(2, project.loop_end_tick / barTicks + 1) : 5,
  );
  const totalFrames = $derived(
    project
      ? tickToFrame(project.length_ticks, project.tempo_bpm, project.sample_rate)
      : 48_000 * 8,
  );
  const totalSeconds = $derived(totalFrames / (project?.sample_rate ?? 48_000));
  const currentBbt = $derived(
    formatCompactBbt(
      telemetry.transportTick,
      project?.time_sig_num ?? 4,
      project?.time_sig_den ?? 4,
    ),
  );
  const endBbt = $derived(
    formatCompactBbt(
      project?.length_ticks ?? 3840 * 4,
      project?.time_sig_num ?? 4,
      project?.time_sig_den ?? 4,
    ),
  );
  const currentClock = $derived(
    formatTimecode(telemetry.transportFrame, project?.sample_rate ?? 48_000),
  );
  const endClock = $derived(formatTimecode(totalFrames, project?.sample_rate ?? 48_000));
  const signature = $derived(
    project ? `${project.time_sig_num}/${project.time_sig_den}` : '4/4',
  );
  const hasTempoMap = $derived(
    Boolean(project && (project.tempo_events.length > 0 || project.time_sig_events.length > 0)),
  );
  const lufsHot = $derived(telemetry.lufsIntegrated > -9);
  const lufsTarget = $derived(telemetry.lufsIntegrated >= -16 && telemetry.lufsIntegrated <= -12);

  function handleSignatureChange(event: Event): void {
    const [numerator, denominator] = (event.currentTarget as HTMLSelectElement).value
      .split('/')
      .map(Number);
    if (numerator && denominator) {
      void daw.updateProject({ time_signature: { numerator, denominator } });
    }
  }

  function commitLoopStart(bar: number): void {
    if (!project) return;
    const startTick = Math.max(0, Math.round((bar - 1) * barTicks));
    const endTick = Math.max(startTick + Math.round(barTicks / 4), project.loop_end_tick);
    void daw.updateProject({ loop_start: startTick, loop_end: endTick });
  }

  function commitLoopEnd(bar: number): void {
    if (!project) return;
    const endTick = Math.max(project.loop_start_tick + Math.round(barTicks / 4), Math.round((bar - 1) * barTicks));
    const patch: Record<string, unknown> = { loop_end: endTick };
    const neededBars = Math.ceil(endTick / barTicks);
    if (neededBars > lengthBars) {
      patch.length_bars = neededBars;
    }
    void daw.updateProject(patch);
  }

  function handleDeviceChange(event: Event): void {
    const val = (event.currentTarget as HTMLSelectElement).value;
    void daw.selectAudioDevice(val === '__default__' ? null : val);
  }
</script>

<section class="transport-panel">
  <div class="section-head">
    <span class="index">06</span>
    <span class="title">{daw.t('transport.title')}</span>
    <span class="rule"></span>
    <span class="meta">{daw.t('transport.commands', { count: daw.commandLog.length })}</span>
  </div>

  <div class="transport-scroll">
    <div class="action-bar">
      <button
        type="button"
        class="play-btn"
        class:primary={!telemetry.isPlaying}
        onclick={() => void daw.play()}
      >
        ▶ {daw.t('transport.play')}
      </button>
      <button
        type="button"
        class="stop-btn"
        class:primary={telemetry.isPlaying || recording.isActive}
        onclick={() => void (recording.isActive ? recording.toggleRecord() : daw.stop(false))}
      >
        ■ {daw.t('transport.stop')}
      </button>
      <button
        type="button"
        title={daw.t('transport.rewind')}
        onclick={() => void daw.stop(true).finally(() => void recording.refreshStatus())}
      >
        ⏮
      </button>
    </div>

    <div class="progress-block">
      <ProgressScrubber />
      <div class="time-row mono">
        <span class="bbt">{currentBbt} / {endBbt}</span>
        <span class="clock">{currentClock} / {endClock}</span>
      </div>
    </div>

    <button
      type="button"
      class="lufs-badge mono"
      class:is-target={lufsTarget && !lufsHot}
      class:is-hot={lufsHot}
      title={daw.t('meter.resetTitle')}
      onclick={() => void resetLoudnessMeter()}
    >
      <span class="lufs-tag">LUFS</span>
      <span class="lufs-pair"><em>M</em> {formatLufs(telemetry.lufsMomentary)}</span>
      <span class="lufs-sep" aria-hidden="true">|</span>
      <span class="lufs-pair"><em>I</em> {formatLufs(telemetry.lufsIntegrated)}</span>
    </button>

    <RecordingControls />

    <div class="param-grid">
      <div class="field">
        <span class="field-label">{daw.t('transport.bpm')}</span>
        <NumberField
          value={project?.tempo_bpm ?? 120}
          min={20}
          max={300}
          step={1}
          precision={1}
          onchange={(bpm) => void daw.updateProject({ tempo: bpm })}
        />
      </div>

      <label class="field">
        <span class="field-label">{daw.t('transport.timeSig')}</span>
        <select class="mono" value={signature} onchange={handleSignatureChange}>
          <option value="4/4">4/4</option>
          <option value="3/4">3/4</option>
          <option value="6/8">6/8</option>
          <option value="2/4">2/4</option>
          <option value="5/4">5/4</option>
          <option value="7/8">7/8</option>
        </select>
      </label>

      {#if hasTempoMap}
        <div class="tempo-live-badge mono" title={daw.t('tempo.laneTitle')}>
          <span class="tempo-live-tag">{daw.t('tempo.toggle')}</span>
          <span class="tempo-live-val">
            {telemetry.currentBpm.toFixed(1)} {daw.t('tempo.bpm')}
            <span class="tempo-live-sep" aria-hidden="true">|</span>
            {telemetry.currentTimeSigNum}/{telemetry.currentTimeSigDen}
          </span>
        </div>
      {/if}

      <div class="field">
        <span class="field-label">{daw.t('transport.bars')}</span>
        <NumberField
          value={lengthBars}
          min={1}
          max={512}
          step={1}
          precision={0}
          onchange={(bars) => void daw.updateProject({ length_bars: Math.round(bars) })}
        />
      </div>

      <div class="field">
        <span class="field-label">{daw.t('transport.total')}</span>
        <div class="static-box mono">
          {daw.t('transport.seconds', { value: totalSeconds.toFixed(2) })}
        </div>
      </div>

      <div class="field">
        <span class="field-label">{daw.t('transport.loopStart')}</span>
        <NumberField
          value={loopStartBar}
          min={1}
          max={lengthBars}
          step={0.25}
          precision={2}
          onchange={commitLoopStart}
        />
      </div>

      <div class="field">
        <span class="field-label">{daw.t('transport.loopEnd')}</span>
        <NumberField
          value={loopEndBar}
          min={1.25}
          max={lengthBars + 1}
          step={0.25}
          precision={2}
          onchange={commitLoopEnd}
        />
      </div>
    </div>

    <div class="loop-export-row">
      <button
        type="button"
        class="flex-btn"
        class:active={project?.loop_enabled}
        onclick={() => void daw.toggleLoop()}
      >
        ⟳ {daw.t('transport.loop')}
      </button>
      <button
        type="button"
        class="flex-btn accent-audio"
        onclick={() => (daw.renderModalOpen = true)}
      >
        {daw.t('transport.exportWav')}
      </button>
    </div>

    <label class="field">
      <span class="field-label">{daw.t('transport.audioDevice')}</span>
      <select
        class="device-select"
        value={daw.bootstrap?.active_audio_device ?? '__default__'}
        onchange={handleDeviceChange}
      >
        <option value="__default__">{daw.t('transport.defaultDevice')}</option>
        {#each daw.audioDevices as dev}
          <option value={dev.name}>{dev.name} ({dev.sample_rate / 1000} kHz)</option>
        {/each}
      </select>
    </label>
  </div>
</section>

<style>
  .transport-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
  }

  .transport-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .action-bar {
    display: flex;
    gap: 6px;
  }

  .play-btn,
  .stop-btn {
    flex: 1;
    height: 28px;
    font-size: 11px;
  }

  .progress-block {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .time-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 10px;
  }

  .bbt {
    color: var(--blue-dark);
    font-weight: 700;
  }

  .clock {
    color: var(--muted);
  }

  .param-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .field-label {
    font-family: var(--font-mono);
    font-size: 9px;
    color: var(--muted);
    letter-spacing: 0.04em;
  }

  .field select {
    height: 24px;
    padding: 0 5px;
    font-size: 10px;
  }

  .static-box {
    height: 24px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--pane-head);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    font-size: 10px;
    color: var(--ink);
  }

  .loop-export-row {
    display: flex;
    gap: 6px;
  }

  .flex-btn {
    flex: 1;
    height: 25px;
    font-size: 10px;
  }

  .device-select {
    width: 100%;
    text-overflow: ellipsis;
  }

  .lufs-badge { width: 100%; height: 23px; padding: 0 8px; justify-content: space-between; background: var(--pane-head); border: 1px solid var(--line); font-size: 10px; color: var(--ink); }
  .lufs-badge.is-target { border-color: var(--blue); background: var(--blue-tint); color: var(--blue-dark); }
  .lufs-badge.is-hot { border-color: var(--danger); background: var(--danger-tint); color: var(--danger); }
  .lufs-tag { font-size: 9px; font-weight: 700; letter-spacing: 0.06em; color: var(--muted); }
  .lufs-pair { font-weight: 600; }
  .lufs-pair em { font-style: normal; color: var(--muted); font-weight: 400; margin-right: 2px; }
  .lufs-sep { color: var(--line-strong); }
  .tempo-live-badge { grid-column: 1 / -1; display: flex; align-items: center; justify-content: space-between; height: 22px; padding: 0 8px; background: var(--blue-tint); border: 1px solid var(--blue); border-radius: var(--radius-sm); font-size: 10px; color: var(--blue-dark); }
  .tempo-live-tag { font-size: 9px; font-weight: 700; letter-spacing: 0.05em; }
  .tempo-live-val { display: inline-flex; align-items: center; gap: 6px; font-weight: 700; }
  .tempo-live-sep { color: var(--blue); opacity: 0.5; font-weight: 400; }
</style>
