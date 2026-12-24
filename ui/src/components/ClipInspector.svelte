<script lang="ts">
  // [03] 片段检查器面板：查看与新建当前轨道的 MIDI/音频片段，用 Blender 风格 NumberField 编辑起止、素材偏移与增益。

  import type { SliceTransientsMode } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { midiToNoteName } from '../lib/math/pianoRollMath';
  import { formatBarBeatTick, ticksPerBar, ticksPerBeat } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { isAudioTrack, isMidiClip } from '../lib/stores/dawHelpers';
  import {
    FADE_CURVES, msToProjectFrames, normalizeFadeCurve, projectFramesToMs, updateClipFades,
    type FadeCurveName,
  } from '../lib/stores/dawMidiFreeze';
  import { splitSelectedClipAtPlayhead } from '../lib/stores/dawM5Editing';
  import { updateAudioClipEdit } from '../lib/stores/dawM7';
  import { sliceAudioTransients } from '../lib/stores/dawM8';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import ClipM9Controls from './ClipM9Controls.svelte';
  import NumberField from './NumberField.svelte';

  const RATE_PRESETS = [0.5, 1, 2] as const;

  const FADE_CURVE_KEYS: Record<FadeCurveName, I18nKey> = {
    linear: 'clips.fade.linear',
    equal_power: 'clips.fade.equalPower',
    exponential: 'clips.fade.exponential',
    logarithmic: 'clips.fade.logarithmic',
  };

  const project = $derived(daw.project);
  const track = $derived(daw.selectedTrack);
  const clips = $derived(track?.clips ?? []);
  const selectedClip = $derived(
    clips.find((c) => c.id === daw.selectedClipId) ?? clips[0] ?? null,
  );
  const beatTicks = $derived(ticksPerBeat(project?.time_sig_den ?? 4));
  const barTicks = $derived(
    project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840,
  );
  const sampleRate = $derived(project?.sample_rate ?? 48_000);

  let clipNameDraft = $state('');
  let pitchDraft = $state<number | null>(null);
  let sensitivity = $state(0.55);
  let minGapMs = $state(80);
  let slicingMode = $state<SliceTransientsMode | null>(null);
  let sliceStatus = $state<{ kind: 'info' | 'error'; text: string } | null>(null);
  const slicing = $derived(slicingMode !== null);

  $effect(() => {
    clipNameDraft = selectedClip?.name ?? '';
    pitchDraft = null;
  });

  $effect(() => {
    void selectedClip?.id;
    sliceStatus = null;
  });

  async function runTransientSlice(
    trackId: string,
    clipId: string,
    mode: SliceTransientsMode,
  ): Promise<void> {
    if (slicing) return;
    slicingMode = mode;
    sliceStatus = null;
    try {
      const res = await sliceAudioTransients({
        track_id: trackId,
        clip_id: clipId,
        sensitivity,
        min_gap_ms: minGapMs,
        mode,
      });
      if (!res) return;
      if (res.mode === 'split_clips') {
        const msg =
          res.created_clips === 0
            ? daw.t('clip.slice.noneFound')
            : daw.t('clip.slice.toastSplit', { count: res.created_clips });
        sliceStatus = { kind: 'info', text: msg };
        daw.showToast(msg, res.created_clips === 0 ? 'info' : 'success');
      } else if (res.note_count === 0) {
        const msg = daw.t('clip.slice.noneFound');
        sliceStatus = { kind: 'info', text: msg };
        daw.showToast(msg, 'info');
      } else {
        if (res.created_track_id && res.created_clip_id) {
          daw.selectClip(res.created_track_id, res.created_clip_id);
        }
        const msg = daw.t('clip.slice.toastGroove', { count: res.note_count });
        sliceStatus = { kind: 'info', text: msg };
        daw.showToast(msg, 'success');
      }
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      sliceStatus = { kind: 'error', text: msg };
      daw.showToast(msg, 'error');
    } finally {
      slicingMode = null;
    }
  }

  function formatPitch(st: number): string {
    if (!Number.isFinite(st) || Math.abs(st) < 0.05) return '0 st';
    return `${st > 0 ? '+' : ''}${st.toFixed(1)} st`;
  }

  function commitPitch(trackId: string, clipId: string, pitch_semitones: number): void {
    pitchDraft = null;
    void updateAudioClipEdit(trackId, clipId, { pitch_semitones });
  }

  function addClipOnTrack(): void {
    if (!track) return;
    const endOfLast = clips.reduce((acc, c) => Math.max(acc, c.start_tick + c.duration_tick), 0);
    void daw.createClip(track.id, endOfLast, barTicks);
  }

  function splitCurrentClip(): void {
    if (!track || !selectedClip || track.frozen) return;
    if (daw.selectedClipId !== selectedClip.id) daw.selectClip(track.id, selectedClip.id);
    void splitSelectedClipAtPlayhead(telemetry.transportTick);
  }

  function commitClipName(): void {
    if (!track || !selectedClip) return;
    const trimmed = clipNameDraft.trim();
    if (trimmed && trimmed !== selectedClip.name) {
      void daw.updateClip(track.id, selectedClip.id, { name: trimmed });
    } else {
      clipNameDraft = selectedClip.name;
    }
  }
</script>

<section class="clips-panel">
  <div class="section-head">
    <span class="index">03</span>
    <span class="title">{daw.t('clips.title')}</span>
    <span class="rule"></span>
    <span class="meta">{daw.t('clips.total', { count: clips.length })}</span>
  </div>

  {#if !track}
    <div class="empty-msg">{daw.t('clips.noTrack')}</div>
  {:else}
    <div class="clips-toolbar">
      <span class="badge" class:midi={!isAudioTrack(track)} class:audio={isAudioTrack(track)}>
        {track.name}
      </span>
      <span class="spacer"></span>
      <button
        type="button"
        class="mini"
        disabled={!selectedClip || track.frozen}
        title={daw.t('timeline.splitTitle')}
        onclick={splitCurrentClip}
      >
        {daw.t('timeline.split')}
      </button>
      <button type="button" class="mini primary" onclick={addClipOnTrack}>
        {isAudioTrack(track) ? daw.t('clips.addAudio') : daw.t('clips.addMidi')}
      </button>
    </div>

    <div class="clips-scroll">
      {#if clips.length === 0}
        <div class="empty-msg">{daw.t('clips.empty')}</div>
      {:else}
        <div class="clip-list">
          {#each clips as clip (clip.id)}
            {@const active = clip.id === selectedClip?.id}
            <div class="clip-row" class:selected={active}>
              <button
                type="button"
                class="clip-pick"
                onclick={() => daw.selectClip(track.id, clip.id)}
              >
                <span class="clip-name">{clip.name}</span>
                <span class="clip-meta mono">
                  {formatBarBeatTick(clip.start_tick, project?.time_sig_num ?? 4, project?.time_sig_den ?? 4)}
                  · {(clip.duration_tick / beatTicks).toFixed(2)}B
                  {#if isMidiClip(clip)}· {clip.notes.length}N{/if}
                </span>
              </button>
              <button
                type="button"
                class="ghost del-btn"
                title={daw.t('clips.delete')}
                onclick={() => void daw.deleteClip(track.id, clip.id)}
              >
                ×
              </button>
            </div>
          {/each}
        </div>
      {/if}

      {#if selectedClip}
        {@const clip = selectedClip}
        <div class="inspector-card">
          <label class="field">
            <span class="field-label">{daw.t('clips.name')}</span>
            <input
              type="text"
              bind:value={clipNameDraft}
              onblur={commitClipName}
              onkeydown={(e) => {
                if (e.key === 'Enter') commitClipName();
              }}
            />
          </label>

          <div class="grid-2">
            <div class="field">
              <span class="field-label">{daw.t('clips.start')}</span>
              <NumberField
                value={clip.start_tick / beatTicks}
                min={0}
                step={0.25}
                precision={2}
                onchange={(beats) =>
                  void daw.updateClip(track.id, clip.id, {
                    start: Math.max(0, Math.round(beats * beatTicks)),
                  })}
              />
            </div>

            <div class="field">
              <span class="field-label">{daw.t('clips.duration')}</span>
              <NumberField
                value={clip.duration_tick / beatTicks}
                min={0.25}
                step={0.25}
                precision={2}
                onchange={(beats) =>
                  void daw.updateClip(track.id, clip.id, {
                    duration: Math.max(240, Math.round(beats * beatTicks)),
                  })}
              />
            </div>

            {#if !isMidiClip(clip)}
              <div class="field">
                <span class="field-label">{daw.t('clips.sourceOffset')}</span>
                <NumberField
                  value={clip.source_offset_frames ?? 0}
                  min={0}
                  step={480}
                  precision={0}
                  onchange={(frames) =>
                    void daw.updateClip(track.id, clip.id, {
                      source_offset_frames: Math.max(0, Math.round(frames)),
                    })}
                />
              </div>

              <div class="field">
                <span class="field-label">{daw.t('clips.gain')}</span>
                <NumberField
                  value={clip.gain ?? 1}
                  min={0}
                  max={2}
                  step={0.05}
                  precision={2}
                  onchange={(gain) => void daw.updateClip(track.id, clip.id, { gain })}
                />
              </div>
            {/if}
          </div>

          <ClipM9Controls {track} {clip} isFrozen={track.frozen} />

          {#if !isMidiClip(clip)}
            {#key clip.id}
              <div class="fade-section">
                <div class="grid-2">
                  <div class="field">
                    <span class="field-label">{daw.t('clips.fadeIn')}</span>
                    <NumberField
                      value={projectFramesToMs(clip.fade_in_frames ?? 0, sampleRate)}
                      min={0} step={10} precision={1} suffix=" ms" disabled={track.frozen}
                      onchange={(ms) => void updateClipFades(clip.id, { fade_in_frames: msToProjectFrames(ms, sampleRate) }, track.id)}
                    />
                  </div>
                  <label class="field">
                    <span class="field-label">{daw.t('clips.fadeCurve')}</span>
                    <select
                      class="curve-select" value={normalizeFadeCurve(clip.fade_in_curve)} disabled={track.frozen}
                      onchange={(e) => void updateClipFades(clip.id, { fade_in_curve: normalizeFadeCurve(e.currentTarget.value) }, track.id)}
                    >
                      {#each FADE_CURVES as curve}<option value={curve}>{daw.t(FADE_CURVE_KEYS[curve])}</option>{/each}
                    </select>
                  </label>
                  <div class="field">
                    <span class="field-label">{daw.t('clips.fadeOut')}</span>
                    <NumberField
                      value={projectFramesToMs(clip.fade_out_frames ?? 0, sampleRate)}
                      min={0} step={10} precision={1} suffix=" ms" disabled={track.frozen}
                      onchange={(ms) => void updateClipFades(clip.id, { fade_out_frames: msToProjectFrames(ms, sampleRate) }, track.id)}
                    />
                  </div>
                  <label class="field">
                    <span class="field-label">{daw.t('clips.fadeCurve')}</span>
                    <select
                      class="curve-select" value={normalizeFadeCurve(clip.fade_out_curve)} disabled={track.frozen}
                      onchange={(e) => void updateClipFades(clip.id, { fade_out_curve: normalizeFadeCurve(e.currentTarget.value) }, track.id)}
                    >
                      {#each FADE_CURVES as curve}<option value={curve}>{daw.t(FADE_CURVE_KEYS[curve])}</option>{/each}
                    </select>
                  </label>
                </div>
                {#if track.frozen}<div class="frozen-hint">{daw.t('clips.fade.frozenHint')}</div>{/if}
              </div>

              {@const pitchVal = pitchDraft ?? (clip.pitch_semitones ?? 0)}
              {@const rateVal = clip.playback_rate ?? 1}
              <div class="warp-section">
                <div class="warp-toggles">
                  <button
                    type="button" class="mini warp-rev" class:active={clip.reversed}
                    aria-pressed={clip.reversed} disabled={track.frozen}
                    onclick={() => void updateAudioClipEdit(track.id, clip.id, { reversed: !clip.reversed })}
                  >⇄ {daw.t('clip.reverse')}</button>
                  <label class="warp-check" title={daw.t('clip.preservePitchHint')}>
                    <input
                      type="checkbox" checked={clip.preserve_pitch} disabled={track.frozen}
                      onchange={() => void updateAudioClipEdit(track.id, clip.id, { preserve_pitch: !clip.preserve_pitch })}
                    />
                    <span>{daw.t('clip.preservePitch')}</span>
                  </label>
                </div>

                <div class="field">
                  <span class="field-label">{daw.t('clip.playbackRate')}</span>
                  <div class="rate-row">
                    <NumberField
                      value={rateVal} min={0.25} max={4} step={0.05} precision={2} suffix="×" disabled={track.frozen}
                      onchange={(playback_rate) => void updateAudioClipEdit(track.id, clip.id, { playback_rate })}
                    />
                    <div class="rate-presets">
                      {#each RATE_PRESETS as preset (preset)}
                        <button
                          type="button" class="mini preset-btn" class:active={Math.abs(rateVal - preset) < 0.005}
                          disabled={track.frozen}
                          onclick={() => void updateAudioClipEdit(track.id, clip.id, { playback_rate: preset })}
                        >{preset}×</button>
                      {/each}
                    </div>
                  </div>
                </div>

                <div class="field">
                  <div class="pitch-head">
                    <span class="field-label">{daw.t('clip.pitchSemitones')}</span>
                    <div class="pitch-actions">
                      <span class="pitch-readout mono">{formatPitch(pitchVal)}</span>
                      <button
                        type="button" class="mini pitch-reset"
                        disabled={track.frozen || Math.abs(pitchVal) < 0.05}
                        onclick={() => commitPitch(track.id, clip.id, 0)}
                      >0</button>
                    </div>
                  </div>
                  <input
                    type="range" class="pitch-slider" min={-24} max={24} step={0.5}
                    value={pitchVal} disabled={track.frozen}
                    oninput={(e) => { pitchDraft = Number((e.currentTarget as HTMLInputElement).value); }}
                    onchange={(e) => commitPitch(track.id, clip.id, Number((e.currentTarget as HTMLInputElement).value))}
                    ondblclick={() => { if (!track.frozen) commitPitch(track.id, clip.id, 0); }}
                  />
                </div>
              </div>

              {#if clip.kind === 'audio'}
                <div class="slice-card">
                  <div class="slice-title mono">{daw.t('clip.slice.title')}</div>
                  <div class="field">
                    <div class="pitch-head">
                      <span class="field-label">{daw.t('clip.slice.sensitivity')}</span>
                      <span class="pitch-readout mono">{Math.round(sensitivity * 100)}%</span>
                    </div>
                    <input
                      type="range" class="pitch-slider" min={0.05} max={0.95} step={0.05}
                      bind:value={sensitivity} disabled={track.frozen || slicing}
                    />
                  </div>
                  <div class="field">
                    <div class="pitch-head">
                      <span class="field-label">{daw.t('clip.slice.minGap')}</span>
                      <span class="pitch-readout mono">{minGapMs} ms</span>
                    </div>
                    <input
                      type="range" class="pitch-slider" min={20} max={300} step={10}
                      bind:value={minGapMs} disabled={track.frozen || slicing}
                    />
                  </div>
                  {#if track.frozen}<div class="frozen-hint">{daw.t('clip.slice.frozenHint')}</div>{/if}
                  <div class="slice-actions">
                    <button
                      type="button" class="mini accent-audio slice-btn" disabled={track.frozen || slicing}
                      onclick={() => void runTransientSlice(track.id, clip.id, 'split_clips')}
                    >
                      {slicingMode === 'split_clips' ? daw.t('clip.slice.running') : daw.t('clip.slice.splitBtn')}
                    </button>
                    <button
                      type="button" class="mini slice-btn" disabled={track.frozen || slicing}
                      onclick={() => void runTransientSlice(track.id, clip.id, 'create_midi_groove')}
                    >
                      {slicingMode === 'create_midi_groove' ? daw.t('clip.slice.running') : daw.t('clip.slice.grooveBtn')}
                    </button>
                  </div>
                  {#if sliceStatus}
                    <div class="slice-status mono" class:err={sliceStatus.kind === 'error'}>{sliceStatus.text}</div>
                  {/if}
                </div>
              {/if}
            {/key}
          {/if}

          {#if isMidiClip(clip)}
            <div class="notes-summary">
              <div class="notes-head mono">
                {daw.t('clips.notesSummary', { count: clip.notes.length })}
              </div>
              {#if clip.notes.length === 0}
                <div class="notes-empty">{daw.t('clips.noNotes')}</div>
              {:else}
                <div class="notes-list">
                  {#each clip.notes as note (note.id)}
                    <div
                      class="note-chip mono"
                      class:selected={daw.selectedNoteIds.includes(note.id)}
                    >
                      <button
                        type="button"
                        class="note-pick"
                        onclick={() => (daw.selectedNoteIds = [note.id])}
                      >
                        <span class="pitch">{midiToNoteName(note.pitch)}</span>
                        <span class="pos">
                          {(note.start_tick / beatTicks).toFixed(2)}B · {(note.duration_tick / beatTicks).toFixed(2)}B · {Math.round(note.velocity * 100)}%
                        </span>
                      </button>
                      <button
                        type="button"
                        class="ghost del-note"
                        onclick={() => void daw.deleteNotes(track.id, clip.id, [note.id])}
                      >
                        ×
                      </button>
                    </div>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {:else if clips.length > 0}
        <div class="empty-msg">{daw.t('clips.noClip')}</div>
      {/if}
    </div>
  {/if}
</section>

<style>
  .clips-panel {
    flex: 1; min-height: 0; display: flex; flex-direction: column;
    background: var(--sheet); overflow: hidden;
  }
  .clips-toolbar {
    display: flex; align-items: center; gap: 6px; padding: 5px 10px;
    border-bottom: 1px solid var(--line); background: var(--pane-head); flex-shrink: 0;
  }
  .spacer { flex: 1; }
  .mini { padding: 2px 7px; font-size: 10px; }
  .clips-scroll { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; }
  .empty-msg {
    padding: 18px 12px; color: var(--muted); font-family: var(--font-mono);
    font-size: 10px; text-align: center;
  }
  .clip-list { border-bottom: 1px solid var(--line); background: var(--surface); }
  .clip-row { display: flex; align-items: center; border-bottom: 1px solid #e6e9ef; }
  .clip-row.selected { background: var(--selected-tint); }
  .clip-pick {
    flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: flex-start;
    gap: 1px; padding: 5px 10px; border: 0; border-radius: 0; background: transparent; text-align: left;
  }
  .clip-pick:hover { background: rgba(47, 95, 208, 0.06); border: 0; }
  .clip-name { font-family: var(--font-sans); font-size: 11px; font-weight: 600; color: var(--ink); }
  .clip-meta { font-size: 9px; color: var(--muted); }
  .del-btn { padding: 2px 7px; color: var(--muted); }
  .del-btn:hover { color: var(--danger); border-color: var(--danger); background: var(--danger-tint); }
  .inspector-card { padding: 10px 12px; display: flex; flex-direction: column; gap: 8px; }
  .grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .field { display: flex; flex-direction: column; gap: 3px; min-width: 0; }
  .field-label { font-family: var(--font-mono); font-size: 9px; color: var(--muted); }
  .fade-section {
    padding-top: 8px; border-top: 1px dashed var(--line);
    display: flex; flex-direction: column; gap: 6px;
  }
  .curve-select {
    height: 24px; padding: 0 5px; font-size: 10px; font-family: var(--font-mono);
    border: 1px solid var(--line); border-radius: var(--radius-sm);
    background: var(--surface); color: var(--ink);
  }
  .curve-select:disabled { opacity: 0.45; cursor: not-allowed; }
  .frozen-hint {
    padding: 3px 6px; font-size: 9px; color: #0369a1;
    background: rgba(2, 132, 199, 0.08); border: 1px solid rgba(2, 132, 199, 0.35);
  }
  .warp-section {
    padding-top: 8px; border-top: 1px dashed var(--line);
    display: flex; flex-direction: column; gap: 7px;
  }
  .warp-toggles { display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap; }
  .warp-rev.active { border-color: var(--solo); background: var(--solo-tint); color: #92400e; }
  .warp-check {
    display: inline-flex; align-items: center; gap: 5px;
    font-family: var(--font-mono); font-size: 10px; color: var(--ink); cursor: pointer;
  }
  .warp-check input[type='checkbox'] { margin: 0; accent-color: var(--audio-accent); }
  .rate-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 6px; align-items: center; }
  .rate-presets { display: flex; align-items: center; gap: 3px; }
  .preset-btn { padding: 2px 5px; font-size: 9px; min-width: 28px; }
  .pitch-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .pitch-actions { display: flex; align-items: center; gap: 5px; }
  .pitch-readout { font-size: 10px; font-weight: 600; color: var(--blue-dark); }
  .pitch-reset { padding: 0 5px; font-size: 9px; line-height: 16px; }
  .pitch-slider { width: 100%; margin: 0; }
  .slice-card {
    padding: 7px 8px; border: 1px solid var(--line); border-radius: var(--radius-sm);
    background: var(--surface); display: flex; flex-direction: column; gap: 6px;
  }
  .slice-title {
    font-size: 9.5px; font-weight: 700; letter-spacing: 0.04em; color: var(--audio-accent);
    padding-bottom: 4px; border-bottom: 1px dashed var(--line);
  }
  .slice-actions { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 5px; }
  .slice-btn { width: 100%; font-size: 9.5px; padding: 3px 5px; overflow: hidden; text-overflow: ellipsis; }
  .slice-status {
    padding: 3px 6px; font-size: 9px; color: var(--blue-dark);
    background: var(--blue-tint); border: 1px solid rgba(47, 95, 208, 0.35);
  }
  .slice-status.err { color: var(--danger); background: var(--danger-tint); border-color: rgba(220, 38, 38, 0.4); }
  .notes-summary { border: 1px solid var(--line); background: var(--surface); }
  .notes-head {
    padding: 4px 8px; background: var(--pane-head); border-bottom: 1px solid var(--line);
    font-size: 9px; color: var(--muted);
  }
  .notes-empty { padding: 10px; font-size: 10px; color: var(--muted); text-align: center; }
  .notes-list { max-height: 150px; overflow-y: auto; }
  .note-chip { display: flex; align-items: center; border-bottom: 1px solid #eef0f4; font-size: 10px; }
  .note-chip.selected { background: var(--selected-tint); }
  .note-pick {
    flex: 1; display: flex; justify-content: space-between; border: 0; border-radius: 0;
    background: transparent; padding: 3px 8px; font-size: 10px;
  }
  .note-pick:hover { background: rgba(47, 95, 208, 0.06); border: 0; }
  .pitch { color: var(--blue-dark); font-weight: 700; }
  .pos { color: var(--muted); font-size: 9px; }
  .del-note { padding: 0 5px; font-size: 10px; }
</style>
