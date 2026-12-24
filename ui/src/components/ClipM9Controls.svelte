<script lang="ts">
  // M9.1 片段静音、循环周期、复制、并轨合并与音频适配小节蓝图控制卡。

  import type { ClipDto, TrackDto } from '../lib/bindings';
  import { PPQ, ticksPerBar, ticksPerBeat } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import {
    consolidateClips, duplicateClip, fitAudioClipToBars,
    toggleClipMute, updateClipPlayback, type ClipPlaybackPatch,
  } from '../lib/stores/dawM9';

  const LOOP_BAR_PRESETS = [1, 2, 4] as const;
  const FIT_BAR_PRESETS = [1, 2, 4, 8] as const;

  let { track, clip, isFrozen }: { track: TrackDto; clip: ClipDto; isFrozen: boolean } = $props();

  let busy = $state(false);
  let consolidating = $state(false);
  let errorText = $state<string | null>(null);

  const project = $derived(daw.project);
  const barTicks = $derived(project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840);
  const beatTicks = $derived(ticksPerBeat(project?.time_sig_den ?? 4));
  const controlsDisabled = $derived(isFrozen || busy || consolidating);
  const loopReadout = $derived(
    clip.loop_length_tick === null
      ? daw.t('clip.m9.loopAuto')
      : `${(clip.loop_length_tick / beatTicks).toFixed(2).replace(/\.?0+$/, '')} B`,
  );

  $effect(() => {
    void clip.id;
    errorText = null;
  });

  async function runGuarded(action: () => Promise<void>, isConsolidate = false): Promise<void> {
    if (controlsDisabled) return;
    busy = true;
    if (isConsolidate) consolidating = true;
    errorText = null;
    try {
      await action();
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      errorText = msg;
      daw.showToast(msg, 'error');
    } finally {
      busy = false;
      consolidating = false;
    }
  }

  function handleToggleMute(): void {
    void runGuarded(async () => { await toggleClipMute(track.id, clip.id, clip.muted); });
  }

  function handlePlaybackPatch(patch: ClipPlaybackPatch): void {
    void runGuarded(async () => { await updateClipPlayback(track.id, clip.id, patch); });
  }

  function handleDuplicate(): void {
    void runGuarded(async () => {
      const res = await duplicateClip(track.id, clip.id);
      if (!res?.clip_id) return;
      daw.selectClip(track.id, res.clip_id);
      daw.showToast(daw.t('clip.m9.toastDuplicated', { name: res.name }), 'success');
    });
  }

  function handleConsolidate(): void {
    void runGuarded(async () => {
      const res = await consolidateClips(track.id, [clip.id]);
      if (!res?.clip_id) return;
      daw.selectClip(track.id, res.clip_id);
      daw.showToast(daw.t('clip.m9.toastConsolidated', { name: res.name }), 'success');
    }, true);
  }

  function handleFitBars(bars: number): void {
    if (clip.kind !== 'audio' || !clip.asset_id) return;
    void runGuarded(async () => {
      const plan = await fitAudioClipToBars(track.id, clip, bars);
      if (!plan) return;
      const key = plan.clamped ? 'clip.m9.fitBarsClamped' : 'clip.m9.fitBarsDone';
      daw.showToast(daw.t(key, { bars, rate: plan.playback_rate.toFixed(2) }), plan.clamped ? 'info' : 'success');
    });
  }
</script>

<div class="m9-card">
  <div class="m9-head">
    <span class="m9-title mono">{daw.t('clip.m9.title')}</span>
    {#if clip.muted}<span class="m9-muted-pill mono">{daw.t('clip.m9.muted')}</span>{/if}
  </div>

  <div class="m9-row-2">
    <button
      type="button" class="m9-btn" class:is-muted={clip.muted} aria-pressed={clip.muted}
      disabled={controlsDisabled} onclick={handleToggleMute}
    >{clip.muted ? daw.t('clip.m9.unmute') : daw.t('clip.m9.mute')}</button>
    <button
      type="button" class="m9-btn" class:is-loop={clip.loop_enabled} aria-pressed={clip.loop_enabled}
      disabled={controlsDisabled} onclick={() => handlePlaybackPatch({ loop_enabled: !clip.loop_enabled })}
    >{daw.t('clip.m9.loop')}</button>
  </div>

  {#if clip.loop_enabled}
    <div class="m9-sub">
      <div class="m9-sub-head">
        <span class="m9-label mono">{daw.t('clip.m9.loopLength')}</span>
        <span class="m9-readout mono">{loopReadout}</span>
      </div>
      <div class="m9-presets">
        <button
          type="button" class="m9-chip" class:active={clip.loop_length_tick === null}
          disabled={controlsDisabled} onclick={() => handlePlaybackPatch({ clear_loop_length: true })}
        >{daw.t('clip.m9.loopAuto')}</button>
        <button
          type="button" class="m9-chip" class:active={clip.loop_length_tick === PPQ}
          disabled={controlsDisabled} onclick={() => handlePlaybackPatch({ loop_length: PPQ })}
        >{daw.t('clip.m9.loopBeat')}</button>
        {#each LOOP_BAR_PRESETS as bars (bars)}
          {@const targetTicks = bars * barTicks}
          <button
            type="button" class="m9-chip" class:active={clip.loop_length_tick === targetTicks}
            disabled={controlsDisabled} onclick={() => handlePlaybackPatch({ loop_length: targetTicks })}
          >{daw.t('clip.m9.loopBars', { bars })}</button>
        {/each}
      </div>
    </div>
  {/if}

  <div class="m9-row-2">
    <button type="button" class="m9-btn" disabled={controlsDisabled} onclick={handleDuplicate}>
      {daw.t('clip.m9.duplicate')}
    </button>
    <button type="button" class="m9-btn" disabled={controlsDisabled} onclick={handleConsolidate}>
      {consolidating ? daw.t('clip.m9.consolidating') : daw.t('clip.m9.consolidate')}
    </button>
  </div>

  {#if clip.kind === 'audio'}
    <div class="m9-fit-row">
      <span class="m9-label mono">{daw.t('clip.m9.fitBars')}</span>
      <div class="m9-fit-btns">
        {#each FIT_BAR_PRESETS as bars (bars)}
          <button
            type="button" class="m9-chip accent-audio" disabled={controlsDisabled || !clip.asset_id}
            onclick={() => handleFitBars(bars)}
          >{bars}</button>
        {/each}
      </div>
    </div>
  {/if}

  {#if errorText}<div class="m9-err mono">{errorText}</div>{/if}
</div>

<style>
  .m9-card {
    padding: 7px 8px; border: 1px solid var(--line); border-radius: var(--radius-sm);
    background: var(--surface); display: flex; flex-direction: column; gap: 6px;
  }
  .m9-head {
    display: flex; align-items: center; justify-content: space-between; gap: 6px;
    padding-bottom: 4px; border-bottom: 1px dashed var(--line);
  }
  .m9-title { font-size: 9.5px; font-weight: 700; letter-spacing: 0.04em; color: var(--blue-dark); }
  .m9-muted-pill {
    padding: 0 5px; font-size: 8.5px; font-weight: 700; line-height: 14px;
    color: var(--mute); background: var(--mute-tint); border: 1px solid var(--mute); border-radius: var(--radius-sm);
  }
  .m9-row-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 5px; }
  .m9-btn { width: 100%; font-size: 9.5px; padding: 3px 6px; overflow: hidden; text-overflow: ellipsis; }
  .m9-btn.is-muted { border-color: var(--mute); background: var(--mute-tint); color: #c2410c; font-weight: 600; }
  .m9-btn.is-loop { border-color: var(--blue); background: var(--blue-tint); color: var(--blue-dark); font-weight: 600; }
  .m9-sub { display: flex; flex-direction: column; gap: 4px; padding-top: 2px; }
  .m9-sub-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .m9-label { font-size: 9px; color: var(--muted); }
  .m9-readout { font-size: 9px; font-weight: 600; color: var(--blue-dark); }
  .m9-presets { display: flex; flex-wrap: wrap; gap: 4px; }
  .m9-chip { padding: 2px 6px; font-size: 9px; line-height: 1.3; }
  .m9-chip.active { border-color: var(--blue); background: var(--blue-tint); color: var(--blue-dark); font-weight: 600; }
  .m9-fit-row {
    display: flex; align-items: center; justify-content: space-between; gap: 6px;
    padding-top: 5px; border-top: 1px dashed var(--line);
  }
  .m9-fit-btns { display: inline-flex; align-items: center; gap: 3px; }
  .m9-err {
    padding: 3px 6px; font-size: 9px; color: var(--danger);
    background: var(--danger-tint); border: 1px solid rgba(220, 38, 38, 0.4);
  }
</style>
