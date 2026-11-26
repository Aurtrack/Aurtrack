<script lang="ts">
  // 时间线左侧轨道头列表：新增 MIDI/音频轨、导入音频、轨道选择、内联重命名、静音/独奏与迷你立体声电平表。

  import type { TrackDto } from '../lib/bindings';
  import { daw } from '../lib/stores/daw.svelte';
  import { isMidiTrack } from '../lib/stores/dawHelpers';
  import { telemetry } from '../lib/stores/telemetry.svelte';

  interface Props {
    rowHeight: number;
    rulerHeight: number;
    scrollY: number;
    onScrollY: (next: number) => void;
  }

  let { rowHeight, rulerHeight, scrollY, onScrollY }: Props = $props();

  let editingTrackId = $state<string | null>(null);
  let nameDraft = $state('');
  let listEl = $state<HTMLDivElement | null>(null);

  const tracks = $derived(daw.project?.tracks ?? []);

  $effect(() => {
    if (listEl && Math.abs(listEl.scrollTop - scrollY) > 1) {
      listEl.scrollTop = scrollY;
    }
  });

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
    if (!Number.isFinite(level) || level <= 0.001) return '0%';
    const db = 20 * Math.log10(level);
    const pct = Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
    return `${pct.toFixed(1)}%`;
  }
</script>

<aside class="track-list-pane">
  <div class="list-header" style:height={`${rulerHeight}px`}>
    <span class="section-title">{daw.t('tracks.title')}</span>
    <div class="actions">
      <button type="button" class="mini-btn" onclick={() => void daw.createTrack('midi')}>
        {daw.t('tracks.addMidi')}
      </button>
      <button type="button" class="mini-btn accent-cyan" onclick={() => void daw.createTrack('audio')}>
        {daw.t('tracks.addAudio')}
      </button>
      <button type="button" class="mini-btn" onclick={() => void daw.importAudioFile()}>
        {daw.t('tracks.importAudio')}
      </button>
    </div>
  </div>

  <div
    class="track-rows"
    bind:this={listEl}
    onscroll={(e) => onScrollY((e.currentTarget as HTMLDivElement).scrollTop)}
  >
    {#if tracks.length === 0}
      <div class="empty-state">{daw.t('tracks.empty')}</div>
    {/if}

    {#each tracks as track, idx (track.id)}
      {@const selected = daw.selectedTrackId === track.id}
      {@const midi = isMidiTrack(track)}
      {@const peak = telemetry.trackHolds[idx]}
      <div
        class="track-card"
        class:selected
        class:midi-accent={midi}
        class:audio-accent={!midi}
        style:height={`${rowHeight}px`}
        role="button"
        tabindex="0"
        onclick={() => daw.selectTrack(track.id)}
        onkeydown={(e) => {
          if (e.key === 'Enter') daw.selectTrack(track.id);
        }}
      >
        <div class="top-row">
          <span class="badge" class:midi class:audio={!midi}>
            {midi ? daw.t('tracks.kind.midi') : daw.t('tracks.kind.audio')}
          </span>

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

          <button
            type="button"
            class="ghost icon-del"
            title={daw.t('tracks.delete')}
            onclick={(e) => {
              e.stopPropagation();
              void daw.deleteTrack(track.id);
            }}
          >
            ✕
          </button>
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
            <span class="meta mono">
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
      </div>
    {/each}
  </div>
</aside>

<style>
  .track-list-pane {
    width: 248px;
    flex-shrink: 0;
    background: var(--bg-panel);
    border-right: 1px solid var(--border-hairline);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .list-header {
    padding: 0 8px;
    background: var(--bg-elevated);
    border-bottom: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    flex-shrink: 0;
  }

  .section-title {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .actions {
    display: flex;
    gap: 3px;
  }

  .mini-btn {
    padding: 2px 6px;
    font-size: 10px;
  }

  .track-rows {
    flex: 1;
    overflow-y: auto;
    overflow-x: hidden;
  }

  .empty-state {
    padding: 20px 12px;
    color: var(--text-muted);
    text-align: center;
    font-size: 11px;
  }

  .track-card {
    padding: 7px 8px 7px 10px;
    border-bottom: 1px solid var(--border-hairline);
    border-left: 3px solid transparent;
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    cursor: pointer;
    background: var(--bg-panel);
    transition: background-color 0.1s ease;
  }

  .track-card.midi-accent {
    border-left-color: rgba(240, 165, 0, 0.55);
  }

  .track-card.audio-accent {
    border-left-color: rgba(56, 189, 248, 0.55);
  }

  .track-card:hover {
    background: var(--bg-elevated);
  }

  .track-card.selected {
    background: #252b36;
    border-left-color: var(--accent-amber);
  }

  .track-card.selected.audio-accent {
    border-left-color: var(--accent-cyan);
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
    border-color: transparent;
    padding: 0 2px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .track-name:hover {
    background: transparent;
    border-color: transparent;
  }

  .rename-input {
    flex: 1;
    min-width: 0;
    padding: 2px 5px;
    font-size: 11px;
  }

  .icon-del {
    padding: 1px 4px;
    font-size: 10px;
    color: var(--text-muted);
  }

  .icon-del:hover {
    color: #fca5a5;
  }

  .ms-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .ms-btn {
    width: 21px;
    height: 19px;
    padding: 0;
    font-size: 10px;
    font-weight: 700;
  }

  .ms-btn.is-mute {
    background: rgba(249, 115, 22, 0.25);
    border-color: var(--mute);
    color: #fdba74;
  }

  .ms-btn.is-solo {
    background: rgba(234, 179, 8, 0.25);
    border-color: var(--solo);
    color: #fde047;
  }

  .meta {
    font-size: 10px;
    color: var(--text-muted);
  }

  .mini-meters {
    width: 68px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .meter-track {
    height: 4px;
    background: var(--bg-input);
    border-radius: 2px;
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
