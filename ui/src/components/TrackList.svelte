<script lang="ts">
  // [02] 轨道独立模块化面板：新建 MIDI/音频轨、导入音频、轨道选择、内联重命名、静音/独奏与立体声电平表。

  import type { TrackDto } from '../lib/bindings';
  import { daw } from '../lib/stores/daw.svelte';
  import { isMidiTrack } from '../lib/stores/dawHelpers';
  import {
    duplicateTrack,
    reorderTrack,
    resolveTrackColorHex,
    setTrackColor,
  } from '../lib/stores/dawM9';
  import { toggleTrackFreeze } from '../lib/stores/dawMidiFreeze';
  import { recording } from '../lib/stores/recording.svelte';
  import { meterPercent, telemetry } from '../lib/stores/telemetry.svelte';
  import ColorSwatchMenu from './ColorSwatchMenu.svelte';

  let editingTrackId = $state<string | null>(null);
  let nameDraft = $state('');
  let freezingTrackId = $state<string | null>(null);
  let trackOpBusy = $state(false);

  const tracks = $derived(daw.project?.tracks ?? []);

  function beginRename(track: TrackDto): void {
    editingTrackId = track.id;
    nameDraft = track.name;
  }

  function commitRename(track: TrackDto): void {
    const trimmed = nameDraft.trim();
    editingTrackId = null;
    if (trimmed && trimmed !== track.name) {
      void daw.updateTrack(track.id, { name: trimmed });
    }
  }

  function meterWidth(level: number): string {
    return `${meterPercent(level).toFixed(1)}%`;
  }

  async function handleToggleFreeze(track: TrackDto): Promise<void> {
    if (freezingTrackId !== null) return;
    freezingTrackId = track.id;
    try {
      await toggleTrackFreeze(track.id, track.frozen);
    } finally {
      if (freezingTrackId === track.id) freezingTrackId = null;
    }
  }

  async function handleReorderTrack(trackId: string, toIndex: number): Promise<void> {
    if (trackOpBusy) return;
    trackOpBusy = true;
    try {
      await reorderTrack(trackId, toIndex);
    } finally {
      trackOpBusy = false;
    }
  }

  async function handleDuplicateTrack(trackId: string): Promise<void> {
    if (trackOpBusy) return;
    trackOpBusy = true;
    try {
      const res = await duplicateTrack(trackId, true);
      if (res?.track_id) daw.selectTrack(res.track_id);
    } finally {
      trackOpBusy = false;
    }
  }
</script>

<section class="tracks-panel">
  <div class="section-head">
    <span class="index">02</span>
    <span class="title">{daw.t('tracks.title')}</span>
    <span class="rule"></span>
    <span class="meta">{tracks.length}</span>
  </div>

  <div class="tracks-toolbar">
    <button type="button" class="mini-btn primary" onclick={() => void daw.createTrack('midi')}>
      {daw.t('tracks.addMidi')}
    </button>
    <button type="button" class="mini-btn accent-audio" onclick={() => void daw.createTrack('audio')}>
      {daw.t('tracks.addAudio')}
    </button>
    <button type="button" class="mini-btn" onclick={() => void daw.importAudioFile()}>
      {daw.t('tracks.importAudio')}
    </button>
  </div>

  <div class="track-rows">
    {#if tracks.length === 0}
      <div class="empty-state">{daw.t('tracks.empty')}</div>
    {/if}

    {#each tracks as track, idx (track.id)}
      {@const selected = daw.selectedTrackId === track.id}
      {@const armed = recording.status.armed_track_id === track.id}
      {@const inputPeak = armed ? Math.max(telemetry.inputPeakLeft, telemetry.inputPeakRight) : 0}
      {@const midi = isMidiTrack(track)}
      {@const peak = telemetry.trackHolds[idx]}
      {@const colorHex = resolveTrackColorHex(track.color)}
      <div
        class="track-card"
        class:selected
        class:armed
        class:frozen={track.frozen}
        class:midi-accent={midi}
        class:audio-accent={!midi}
        style:border-left-color={colorHex ?? undefined}
        role="button"
        tabindex="0"
        onclick={() => daw.selectTrack(track.id)}
        onkeydown={(e) => {
          if (e.key === 'Enter' && e.target === e.currentTarget) daw.selectTrack(track.id);
        }}
      >
        <div class="top-row">
          <ColorSwatchMenu color={track.color} onSelect={(c) => void setTrackColor(track.id, c)} />
          <span class="badge" class:midi class:audio={!midi}>
            {midi ? daw.t('tracks.kind.midi') : daw.t('tracks.kind.audio')}
          </span>
          {#if track.frozen}
            <span class="badge frozen-badge">{daw.t('tracks.frozenBadge')}</span>
          {/if}

          {#if editingTrackId === track.id}
            <input
              type="text"
              class="rename-input"
              bind:value={nameDraft}
              onblur={() => commitRename(track)}
              onkeydown={(e) => {
                if (e.key === 'Enter') commitRename(track);
                if (e.key === 'Escape') editingTrackId = null;
              }}
            />
          {:else}
            <button
              type="button"
              class="track-name"
              title={daw.t('tracks.renameHint')}
              onclick={(e) => {
                e.stopPropagation();
                daw.selectTrack(track.id);
              }}
              ondblclick={(e) => {
                e.stopPropagation();
                beginRename(track);
              }}
            >
              {track.name}
            </button>
          {/if}

          <div class="row-actions">
            <button
              type="button"
              class="ghost icon-act"
              title={daw.t('track.moveUp')}
              aria-label={daw.t('track.moveUp')}
              disabled={idx === 0 || trackOpBusy}
              onclick={(e) => {
                e.stopPropagation();
                void handleReorderTrack(track.id, idx - 1);
              }}
            >↑</button>
            <button
              type="button"
              class="ghost icon-act"
              title={daw.t('track.moveDown')}
              aria-label={daw.t('track.moveDown')}
              disabled={idx === tracks.length - 1 || trackOpBusy}
              onclick={(e) => {
                e.stopPropagation();
                void handleReorderTrack(track.id, idx + 1);
              }}
            >↓</button>
            <button
              type="button"
              class="ghost icon-act"
              title={daw.t('track.duplicate')}
              aria-label={daw.t('track.duplicate')}
              disabled={trackOpBusy}
              onclick={(e) => {
                e.stopPropagation();
                void handleDuplicateTrack(track.id);
              }}
            >⧉</button>
            <button
              type="button"
              class="ghost icon-del"
              title={daw.t('tracks.delete')}
              aria-label={daw.t('tracks.delete')}
              onclick={(e) => {
                e.stopPropagation();
                void daw.deleteTrack(track.id);
              }}
            >×</button>
          </div>
        </div>

        <div class="bottom-row">
          <div class="ms-group">
            <button
              type="button"
              class="ms-btn"
              class:is-mute={track.mixer.muted}
              title={daw.t('tracks.mute')}
              onclick={(e) => {
                e.stopPropagation();
                void daw.updateTrack(track.id, { muted: !track.mixer.muted });
              }}
            >
              M
            </button>
            <button
              type="button"
              class="ms-btn"
              class:is-solo={track.mixer.solo}
              title={daw.t('tracks.solo')}
              onclick={(e) => {
                e.stopPropagation();
                void daw.updateTrack(track.id, { solo: !track.mixer.solo });
              }}
            >
              S
            </button>
            <button
              type="button"
              class="ms-btn"
              class:is-arm={armed}
              aria-pressed={armed}
              disabled={track.frozen}
              title={armed ? daw.t('tracks.disarm') : daw.t('tracks.arm')}
              onclick={(e) => {
                e.stopPropagation();
                void recording.toggleArmTrack(track.id);
              }}
            >
              R
            </button>
            <button
              type="button"
              class="ms-btn"
              class:is-frozen={track.frozen}
              aria-pressed={track.frozen}
              disabled={freezingTrackId === track.id}
              title={track.frozen ? daw.t('tracks.unfreeze') : daw.t('tracks.freeze')}
              onclick={(e) => {
                e.stopPropagation();
                void handleToggleFreeze(track);
              }}
            >
              F
            </button>
            <span class="meta mono">
              {daw.t('tracks.clipsCount', { count: track.clips.length })} ·
              {daw.t('tracks.devicesCount', { count: track.devices.length })}
            </span>
          </div>

          <div class="mini-meters" aria-label="Stereo peak meter">
            <div class="meter-track">
              <div
                class="meter-fill"
                class:clip={(peak?.left ?? 0) >= 0.99}
                style:width={meterWidth(peak?.left ?? 0)}
              ></div>
            </div>
            <div class="meter-track">
              <div
                class="meter-fill"
                class:clip={(peak?.right ?? 0) >= 0.99}
                style:width={meterWidth(peak?.right ?? 0)}
              ></div>
            </div>
          </div>
        </div>
        {#if armed && inputPeak > 0.002}
          <div class="arm-input-hairline" aria-hidden="true">
            <div class="arm-input-fill" style:width={meterWidth(inputPeak)}></div>
          </div>
        {/if}
      </div>
    {/each}
  </div>
</section>

<style>
  .tracks-panel {
    flex: 1;
    min-height: 0;
    background: var(--sheet);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .tracks-toolbar {
    padding: 5px 10px;
    background: var(--pane-head);
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .mini-btn {
    padding: 2px 7px;
    font-size: 10px;
  }

  .track-rows {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overflow-x: hidden;
    background: var(--surface);
  }

  .empty-state {
    padding: 18px 12px;
    color: var(--muted);
    text-align: center;
    font-family: var(--font-mono);
    font-size: 10px;
  }

  .track-card {
    position: relative;
    padding: 7px 10px;
    border-bottom: 1px solid var(--line);
    border-left: 3px solid transparent;
    display: flex;
    flex-direction: column;
    gap: 6px;
    cursor: pointer;
    background: var(--surface);
  }

  .track-card.midi-accent {
    border-left-color: rgba(47, 95, 208, 0.45);
  }

  .track-card.audio-accent {
    border-left-color: rgba(15, 118, 110, 0.45);
  }

  .track-card:hover {
    background: #f5f7fb;
  }

  .track-card.selected {
    background: var(--selected-tint);
    border-left-color: var(--blue);
  }

  .track-card.selected.audio-accent {
    border-left-color: var(--audio-accent);
  }

  .track-card.armed {
    border-left-color: #dc2626;
  }

  .track-card.frozen {
    border-left-color: #0284c7;
    background: rgba(2, 132, 199, 0.04);
  }

  .track-card.frozen.selected {
    border-left-color: #0284c7;
    background: rgba(2, 132, 199, 0.1);
  }

  .frozen-badge {
    background: rgba(2, 132, 199, 0.12);
    border-color: #0284c7;
    color: #0369a1;
  }

  .top-row,
  .bottom-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .track-name {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    background: transparent;
    border: 0;
    padding: 0 2px;
    font-family: var(--font-sans);
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .track-name:hover {
    background: transparent;
    border: 0;
    color: var(--blue-dark);
  }

  .rename-input {
    flex: 1;
    min-width: 0;
    padding: 1px 5px;
    font-size: 11px;
  }

  .row-actions { display: inline-flex; align-items: center; gap: 1px; flex-shrink: 0; }
  .icon-act { min-width: 17px; height: 17px; padding: 0 3px; font-size: 10px; line-height: 1; color: var(--muted); }
  .icon-act:hover:not(:disabled) { color: var(--blue-dark); border-color: var(--blue); background: var(--selected-tint); }
  .icon-del { min-width: 17px; height: 17px; padding: 0 4px; font-size: 12px; line-height: 1; color: var(--muted); }

  .icon-del:hover {
    color: var(--danger);
    border-color: var(--danger);
    background: var(--danger-tint);
  }

  .ms-group {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .ms-btn {
    width: 20px;
    height: 18px;
    padding: 0;
    font-size: 10px;
    font-weight: 700;
  }

  .ms-btn.is-mute {
    background: var(--mute-tint);
    border-color: var(--mute);
    color: var(--mute);
  }

  .ms-btn.is-solo {
    background: var(--solo-tint);
    border-color: var(--solo);
    color: var(--solo);
  }

  .ms-btn.is-arm {
    background: #dc2626;
    border-color: #b91c1c;
    color: #ffffff;
    box-shadow: 0 0 6px rgba(220, 38, 38, 0.48);
  }

  .ms-btn.is-arm:hover:not(:disabled) {
    background: #b91c1c;
    border-color: #991b1b;
    color: #ffffff;
  }

  .ms-btn.is-frozen {
    background: #0284c7;
    border-color: #0284c7;
    color: #ffffff;
  }

  .ms-btn.is-frozen:hover:not(:disabled) {
    background: #0369a1;
    border-color: #0369a1;
    color: #ffffff;
  }

  .ms-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .arm-input-hairline {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background: rgba(220, 38, 38, 0.14);
    pointer-events: none;
    overflow: hidden;
  }

  .arm-input-fill {
    height: 100%;
    background: #dc2626;
    transition: width 30ms linear;
  }

  .meta {
    font-size: 9px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mini-meters {
    width: 58px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex-shrink: 0;
  }

  .meter-track {
    height: 4px;
    background: #dfe4ec;
    border: 1px solid var(--line);
    overflow: hidden;
  }

  .meter-fill {
    height: 100%;
    background: linear-gradient(90deg, var(--meter-green), var(--meter-amber) 82%, var(--meter-red));
    transition: width 30ms linear;
  }

  .meter-fill.clip {
    background: var(--meter-red);
  }
</style>
