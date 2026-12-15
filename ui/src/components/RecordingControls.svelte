<script lang="ts">
  // 录音、预备拍、节拍器、立体声输入微电平表与音频/MIDI 输入选择控制条（瑞士蓝图制图风格）。

  import { onMount } from 'svelte';
  import { daw } from '../lib/stores/daw.svelte';
  import { recording } from '../lib/stores/recording.svelte';
  import { meterPercent, telemetry } from '../lib/stores/telemetry.svelte';

  let gainDraft = $state<number | null>(null);
  let gainTimer: ReturnType<typeof setTimeout> | null = null;
  let refreshing = $state(false);

  const phase = $derived(recording.phase);
  const gainValue = $derived(gainDraft ?? recording.status.metronome_gain);
  const selectedAudio = $derived(recording.status.selected_input_device);
  const selectedMidi = $derived(recording.status.selected_midi_port);
  const hasSelectedAudio = $derived(
    selectedAudio !== null && recording.inputDevices.some((d) => d.name === selectedAudio),
  );
  const hasSelectedMidi = $derived(
    selectedMidi !== null && recording.midiInputs.some((p) => p.name === selectedMidi),
  );
  const leftWidth = $derived(`${meterPercent(telemetry.inputPeakLeft).toFixed(1)}%`);
  const rightWidth = $derived(`${meterPercent(telemetry.inputPeakRight).toFixed(1)}%`);

  onMount(() => {
    if (!recording.devicesLoaded) {
      void recording.refreshDevices();
    }
    return () => {
      if (gainTimer) clearTimeout(gainTimer);
    };
  });

  function handleCountInChange(event: Event): void {
    recording.setCountInBars(Number((event.currentTarget as HTMLSelectElement).value));
  }

  function handleGainInput(event: Event): void {
    const next = Number((event.currentTarget as HTMLInputElement).value);
    gainDraft = next;
    if (!gainTimer) {
      gainTimer = setTimeout(() => {
        gainTimer = null;
        if (gainDraft !== null) {
          void recording.setMetronome(recording.status.metronome_enabled, gainDraft, true);
        }
      }, 60);
    }
  }

  function handleGainCommit(event: Event): void {
    const next = Number((event.currentTarget as HTMLInputElement).value);
    if (gainTimer) {
      clearTimeout(gainTimer);
      gainTimer = null;
    }
    gainDraft = next;
    void recording.setMetronome(recording.status.metronome_enabled, next).finally(() => {
      if (gainDraft === next) gainDraft = null;
    });
  }

  async function handleRefreshDevices(): Promise<void> {
    if (refreshing) return;
    refreshing = true;
    try {
      await recording.refreshDevices();
    } finally {
      refreshing = false;
    }
  }

  async function handleAudioInputChange(event: Event): Promise<void> {
    const select = event.currentTarget as HTMLSelectElement;
    await recording.selectInputDevice(select.value === '__default__' ? null : select.value);
    select.value = recording.status.selected_input_device ?? '__default__';
  }

  async function handleMidiInputChange(event: Event): Promise<void> {
    const select = event.currentTarget as HTMLSelectElement;
    await recording.selectMidiPort(select.value === '__none__' ? null : select.value);
    select.value = recording.status.selected_midi_port ?? '__none__';
  }
</script>

<div class="rec-strip">
  <div class="rec-row">
    <button
      type="button"
      class="rec-btn"
      class:is-recording={phase === 'recording'}
      class:is-countin={phase === 'counting_in'}
      disabled={recording.busy}
      aria-pressed={recording.isActive}
      onclick={() => void recording.toggleRecord()}
    >
      <span class="rec-dot" aria-hidden="true">●</span>
      {#if phase === 'recording'}
        {daw.t('recording.stop')}
      {:else if phase === 'counting_in'}
        {daw.t('recording.countInActive', { count: Math.max(1, recording.countInBeats) })}
      {:else}
        {daw.t('recording.start')}
      {/if}
    </button>
    <select
      class="countin-select mono"
      aria-label={daw.t('recording.countIn')}
      title={daw.t('recording.countIn')}
      value={String(recording.countInBars)}
      disabled={recording.isActive || recording.busy}
      onchange={handleCountInChange}
    >
      <option value="0">{daw.t('recording.countInOff')}</option>
      <option value="1">{daw.t('recording.countIn1')}</option>
      <option value="2">{daw.t('recording.countIn2')}</option>
    </select>
  </div>

  <div class="metro-row">
    <button
      type="button"
      class="metro-btn"
      class:active={recording.status.metronome_enabled}
      aria-pressed={recording.status.metronome_enabled}
      onclick={() => void recording.setMetronome(!recording.status.metronome_enabled)}
    >
      <span class="metro-mark" aria-hidden="true"></span>
      {daw.t('metronome.label')}
    </button>
    <input
      type="range"
      class="metro-gain"
      min="0"
      max="1"
      step="0.05"
      value={gainValue}
      aria-label={daw.t('metronome.gain')}
      oninput={handleGainInput}
      onchange={handleGainCommit}
    />
    <span class="gain-readout mono">{Math.round(gainValue * 100)}%</span>
  </div>

  <div class="meter-row" aria-label={daw.t('recording.inputMeter')}>
    <span class="tiny-label mono">IN</span>
    <div class="meter-pair">
      <div class="meter-bar">
        <div class="meter-fill" class:clip={telemetry.inputPeakLeft >= 0.99} style:width={leftWidth}></div>
      </div>
      <div class="meter-bar">
        <div class="meter-fill" class:clip={telemetry.inputPeakRight >= 0.99} style:width={rightWidth}></div>
      </div>
    </div>
  </div>

  <div class="io-head">
    <span class="tiny-label mono">{daw.t('recording.inputs')}</span>
    <button
      type="button"
      class="ghost refresh-btn"
      disabled={refreshing}
      title={daw.t('recording.refreshDevices')}
      onclick={() => void handleRefreshDevices()}
    >
      ↻
    </button>
  </div>

  <label class="io-field">
    <span class="tiny-label mono">{daw.t('recording.audioInput')}</span>
    <select class="io-select" value={selectedAudio ?? '__default__'} onchange={handleAudioInputChange}>
      <option value="__default__">{daw.t('recording.defaultInput')}</option>
      {#if selectedAudio && !hasSelectedAudio}
        <option value={selectedAudio}>{selectedAudio}</option>
      {/if}
      {#each recording.inputDevices as dev, idx (`${idx}:${dev.name}`)}
        <option value={dev.name}>{dev.name} ({Math.round(dev.default_sample_rate / 100) / 10} kHz)</option>
      {/each}
    </select>
    {#if recording.deviceError}
      <span class="io-hint io-error">{recording.deviceError}</span>
    {:else if recording.devicesLoaded && recording.inputDevices.length === 0}
      <span class="io-hint">{daw.t('recording.noAudioInputs')}</span>
    {/if}
  </label>

  <label class="io-field">
    <span class="tiny-label mono">{daw.t('recording.midiInput')}</span>
    <select class="io-select" value={selectedMidi ?? '__none__'} onchange={handleMidiInputChange}>
      <option value="__none__">{daw.t('recording.midiDisconnected')}</option>
      {#if selectedMidi && !hasSelectedMidi}
        <option value={selectedMidi}>{selectedMidi}</option>
      {/if}
      {#each recording.midiInputs as port (`${port.index}:${port.name}`)}
        <option value={port.name}>{port.name}</option>
      {/each}
    </select>
    {#if recording.midiError}
      <span class="io-hint io-error">{recording.midiError}</span>
    {:else if recording.devicesLoaded && recording.midiInputs.length === 0}
      <span class="io-hint">{daw.t('recording.noMidiInputs')}</span>
    {/if}
  </label>
</div>

<style>
  .rec-strip { display: flex; flex-direction: column; gap: 7px; padding: 8px; background: var(--pane-head); border: 1px solid var(--line); border-radius: var(--radius-sm); }
  .rec-row, .metro-row, .meter-row, .io-head { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .rec-btn { flex: 1; height: 26px; font-size: 11px; font-weight: 700; border-color: rgba(220, 38, 38, 0.65); background: var(--danger-tint); color: var(--danger); }
  .rec-btn:hover:not(:disabled) { background: rgba(220, 38, 38, 0.2); border-color: var(--danger); color: #b91c1c; }
  .rec-btn.is-countin { background: var(--solo-tint); border-color: var(--solo); color: #b45309; animation: rec-pulse 0.7s ease-in-out infinite; }
  .rec-btn.is-recording { background: var(--danger); border-color: #b91c1c; color: #ffffff; animation: rec-pulse 0.9s ease-in-out infinite; }
  .rec-dot { font-size: 10px; line-height: 1; }
  .countin-select { width: 72px; height: 26px; padding: 0 4px; font-size: 10px; flex-shrink: 0; }
  .metro-btn { height: 22px; padding: 0 7px; font-size: 10px; flex-shrink: 0; }
  .metro-mark { width: 5px; height: 5px; transform: rotate(45deg); border: 1px solid currentColor; display: inline-block; }
  .metro-btn.active .metro-mark { background: currentColor; }
  .metro-gain { flex: 1; min-width: 0; height: 14px; margin: 0; }
  .gain-readout { width: 28px; text-align: right; font-size: 9px; color: var(--muted); flex-shrink: 0; }
  .tiny-label { font-size: 9px; color: var(--muted); letter-spacing: 0.04em; }
  .meter-pair { flex: 1; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .meter-bar { height: 4px; background: #dfe4ec; border: 1px solid var(--line); overflow: hidden; }
  .meter-fill { height: 100%; background: linear-gradient(90deg, var(--meter-green), var(--meter-amber) 82%, var(--meter-red)); transition: width 30ms linear; }
  .meter-fill.clip { background: var(--meter-red); }
  .io-head { justify-content: space-between; margin-top: 1px; border-top: 1px dashed var(--line); padding-top: 5px; }
  .refresh-btn { width: 20px; height: 18px; padding: 0; font-size: 11px; color: var(--muted); }
  .io-field { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .io-select { width: 100%; height: 23px; padding: 0 5px; font-size: 10px; text-overflow: ellipsis; }
  .io-hint { font-size: 9px; color: var(--muted); line-height: 1.3; word-break: break-word; }
  .io-error { color: var(--danger); }
  @keyframes rec-pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.68; } }
</style>
