<script lang="ts">
  // 批量分轨 WAV 导出子标签页：目录选择、推子前开关、轨道/总线/主总线勾选与逐轨客观体检报告。

  import { untrack } from 'svelte';
  import {
    dawApi,
    type AudioAnalysisDto,
    type NormalizeMode,
    type RenderStemsArgs,
    type StemReportDto,
    type WavBitDepth,
  } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { daw } from '../lib/stores/daw.svelte';
  import { renderStems } from '../lib/stores/dawM6';

  interface Props {
    outputDir?: string;
    startTick: number;
    endTick: number;
    sampleRate: number | undefined;
    bitDepth: WavBitDepth;
    normalizeMode: NormalizeMode;
    normalizeTargetDb: number;
    analyze: boolean;
    exporting?: boolean;
  }

  let {
    outputDir = $bindable(''),
    startTick,
    endTick,
    sampleRate,
    bitDepth,
    normalizeMode,
    normalizeTargetDb,
    analyze,
    exporting = $bindable(false),
  }: Props = $props();

  let preFader = $state(false);
  let includeMaster = $state(true);
  let selectedTracks = $state<Record<string, boolean>>({});
  let selectedBuses = $state<Record<string, boolean>>({});
  let syncedProjectId = '';

  const project = $derived(daw.project);
  const tracks = $derived(project?.tracks ?? []);
  const buses = $derived(project?.buses ?? []);

  $effect(() => {
    const proj = daw.project;
    if (!proj) return;
    if (proj.id !== syncedProjectId) {
      syncedProjectId = proj.id;
      includeMaster = true;
      selectedTracks = Object.fromEntries(proj.tracks.map((t) => [t.id, true]));
      selectedBuses = Object.fromEntries(proj.buses.map((b) => [b.id, true]));
      return;
    }

    const prevTracks = untrack(() => selectedTracks);
    let trackDirty = false;
    const nextTracks = { ...prevTracks };
    for (const track of proj.tracks) {
      if (!(track.id in nextTracks)) {
        nextTracks[track.id] = true;
        trackDirty = true;
      }
    }
    if (trackDirty) selectedTracks = nextTracks;

    const prevBuses = untrack(() => selectedBuses);
    let busDirty = false;
    const nextBuses = { ...prevBuses };
    for (const bus of proj.buses) {
      if (!(bus.id in nextBuses)) {
        nextBuses[bus.id] = true;
        busDirty = true;
      }
    }
    if (busDirty) selectedBuses = nextBuses;
  });

  const selectedCount = $derived.by(() => {
    let count = includeMaster ? 1 : 0;
    for (const t of tracks) {
      if (selectedTracks[t.id]) count += 1;
    }
    for (const b of buses) {
      if (selectedBuses[b.id]) count += 1;
    }
    return count;
  });

  async function pickDirectory(): Promise<void> {
    const picked = await dawApi.pickExportDirectory().catch(() => null);
    if (picked) outputDir = picked;
  }

  function selectAll(): void {
    includeMaster = true;
    selectedTracks = Object.fromEntries(tracks.map((t) => [t.id, true]));
    selectedBuses = Object.fromEntries(buses.map((b) => [b.id, true]));
  }

  function selectNone(): void {
    includeMaster = false;
    selectedTracks = Object.fromEntries(tracks.map((t) => [t.id, false]));
    selectedBuses = Object.fromEntries(buses.map((b) => [b.id, false]));
  }

  function toggleTrack(trackId: string, checked: boolean): void {
    selectedTracks = { ...selectedTracks, [trackId]: checked };
  }

  function toggleBus(busId: string, checked: boolean): void {
    selectedBuses = { ...selectedBuses, [busId]: checked };
  }

  async function handleExportStems(): Promise<void> {
    const trimmedDir = outputDir.trim();
    if (!trimmedDir) {
      daw.showToast(daw.t('toast.needDir'), 'error');
      return;
    }
    const trackIds = tracks.filter((t) => Boolean(selectedTracks[t.id])).map((t) => t.id);
    const busIds = buses.filter((b) => Boolean(selectedBuses[b.id])).map((b) => b.id);
    if (trackIds.length === 0 && busIds.length === 0 && !includeMaster) {
      daw.showToast(daw.t('toast.needStemTarget'), 'error');
      return;
    }

    const args: RenderStemsArgs = {
      output_dir: trimmedDir,
      track_ids: trackIds,
      bus_ids: busIds,
      include_master: includeMaster,
      pre_fader: preFader,
      start_tick: startTick,
      end_tick: endTick,
      bit_depth: bitDepth,
      normalize_mode: normalizeMode,
      analyze,
    };
    if (sampleRate !== undefined) {
      args.sample_rate = sampleRate;
    }
    if (normalizeMode !== 'none' && Number.isFinite(normalizeTargetDb)) {
      args.normalize_target_db = normalizeTargetDb;
    }

    exporting = true;
    try {
      await renderStems(args);
    } finally {
      exporting = false;
    }
  }

  function stemKindKey(kind: StemReportDto['kind']): I18nKey {
    if (kind === 'master') return 'render.stemKind.master';
    if (kind === 'bus') return 'render.stemKind.bus';
    return 'render.stemKind.track';
  }

  function clippingCount(analysis: AudioAnalysisDto): number {
    if (typeof analysis.clipping_samples === 'number') return analysis.clipping_samples;
    return Math.max(analysis.peak_left, analysis.peak_right) >= 1.0 ? 1 : 0;
  }
</script>

<div class="stems-section">
  <div class="form-row">
    <label for="stems-dir-input">{daw.t('render.outputDir')}</label>
    <div class="path-line">
      <input
        id="stems-dir-input"
        type="text"
        class="mono"
        placeholder="stems/"
        bind:value={outputDir}
      />
      <button type="button" onclick={() => void pickDirectory()}>
        {daw.t('render.pickDir')}
      </button>
    </div>
  </div>

  <label class="check-row">
    <input type="checkbox" bind:checked={preFader} />
    <span>{daw.t('render.preFader')}</span>
  </label>

  <div class="targets-card">
    <div class="targets-head">
      <span class="targets-title mono">
        {daw.t('render.stemTargets')} ({selectedCount})
      </span>
      <div class="targets-actions">
        <button type="button" class="mini-btn" onclick={selectAll}>
          {daw.t('render.selectAll')}
        </button>
        <button type="button" class="mini-btn" onclick={selectNone}>
          {daw.t('render.selectNone')}
        </button>
      </div>
    </div>

    <div class="targets-body">
      <label class="target-item master-item">
        <input type="checkbox" bind:checked={includeMaster} />
        <span class="badge midi">{daw.t('render.stemKind.master')}</span>
        <span class="target-name">{daw.t('render.includeMaster')}</span>
      </label>

      {#if tracks.length > 0}
        <div class="target-group-label mono">{daw.t('render.stemTracks')}</div>
        <div class="target-grid">
          {#each tracks as track (track.id)}
            <label class="target-item">
              <input
                type="checkbox"
                checked={Boolean(selectedTracks[track.id])}
                onchange={(e) => toggleTrack(track.id, e.currentTarget.checked)}
              />
              <span class="badge" class:midi={track.kind === 'midi'} class:audio={track.kind === 'audio'}>
                {track.kind === 'midi' ? 'MIDI' : 'AUD'}
              </span>
              <span class="target-name" title={track.name}>{track.name}</span>
            </label>
          {/each}
        </div>
      {/if}

      {#if buses.length > 0}
        <div class="target-group-label mono">{daw.t('render.stemBuses')}</div>
        <div class="target-grid">
          {#each buses as bus (bus.id)}
            <label class="target-item">
              <input
                type="checkbox"
                checked={Boolean(selectedBuses[bus.id])}
                onchange={(e) => toggleBus(bus.id, e.currentTarget.checked)}
              />
              <span class="badge audio">{daw.t('render.stemKind.bus')}</span>
              <span class="target-name" title={bus.name}>{bus.name}</span>
            </label>
          {/each}
        </div>
      {/if}
    </div>
  </div>

  <div class="export-bar">
    <button
      type="button"
      class="primary"
      disabled={exporting}
      onclick={() => void handleExportStems()}
    >
      {exporting ? daw.t('render.exportingStems') : daw.t('render.exportStems')}
    </button>
  </div>

  {#if daw.stemsReport}
    {@const report = daw.stemsReport}
    <section class="report-card">
      <div class="report-head">
        <strong>{daw.t('render.stemsReportTitle', { count: report.stems.length })}</strong>
        <div class="report-badges">
          <span class="badge mono">{report.bit_depth.toUpperCase()}</span>
          <span class="badge mono">{report.sample_rate} Hz</span>
        </div>
      </div>

      <div class="stem-list">
        {#each report.stems as stem (`${stem.kind}:${stem.id}:${stem.output_path}`)}
          {@const analysis = stem.analysis}
          {@const clips = analysis ? clippingCount(analysis) : 0}
          <div class="stem-row">
            <div class="stem-main">
              <span
                class="badge"
                class:midi={stem.kind === 'master'}
                class:audio={stem.kind === 'bus'}
              >
                {daw.t(stemKindKey(stem.kind))}
              </span>
              <strong class="stem-name">{stem.name}</strong>
              <span class="stem-path mono" title={stem.output_path}>{stem.output_path}</span>
            </div>
            <div class="stem-metrics mono">
              {#if analysis}
                <span>Peak {analysis.peak_db.toFixed(1)} dBFS</span>
                <span>{analysis.integrated_lufs.toFixed(1)} LUFS</span>
                <span class:warn-text={clips > 0} class:ok-text={clips === 0}>
                  {clips === 0
                    ? daw.t('render.metric.clippingClean')
                    : daw.t('render.metric.clippingDetected', { count: clips })}
                </span>
              {:else}
                <span class="muted">{stem.duration_seconds.toFixed(2)} s</span>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </section>
  {/if}
</div>

<style>
  .stems-section { display: flex; flex-direction: column; gap: 10px; }
  .form-row { display: flex; flex-direction: column; gap: 4px; font-family: var(--font-mono); font-size: 10px; color: var(--muted); }
  .path-line { display: flex; gap: 8px; }
  .path-line input { flex: 1; min-width: 0; }
  .check-row { display: inline-flex; align-items: center; gap: 7px; color: var(--ink); cursor: pointer; font-size: 11px; }

  .targets-card { background: var(--surface); border: 1px solid var(--line); display: flex; flex-direction: column; }
  .targets-head { display: flex; align-items: center; justify-content: space-between; padding: 6px 10px; background: var(--pane-head); border-bottom: 1px solid var(--line); }
  .targets-title { font-size: 10px; font-weight: 700; color: var(--ink); }
  .targets-actions { display: flex; gap: 6px; }
  .mini-btn { padding: 2px 7px; font-size: 10px; }

  .targets-body { padding: 8px 10px; display: flex; flex-direction: column; gap: 7px; max-height: 170px; overflow-y: auto; }
  .target-group-label { font-size: 9px; font-weight: 700; color: var(--muted); letter-spacing: 0.06em; margin-top: 2px; }
  .target-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 5px 10px; }
  .target-item { display: inline-flex; align-items: center; gap: 6px; font-size: 11px; color: var(--ink); cursor: pointer; min-width: 0; }
  .master-item { padding-bottom: 5px; border-bottom: 1px dashed var(--line); }
  .target-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .export-bar { display: flex; justify-content: flex-end; }
  .report-card { background: var(--surface); border: 1px solid var(--line); padding: 10px; display: flex; flex-direction: column; gap: 8px; }
  .report-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; color: var(--ink); }
  .report-badges { display: inline-flex; gap: 5px; }

  .stem-list { display: flex; flex-direction: column; gap: 6px; max-height: 200px; overflow-y: auto; }
  .stem-row { background: var(--sheet); border: 1px solid var(--line); padding: 7px 9px; display: flex; flex-direction: column; gap: 4px; }
  .stem-main { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .stem-name { font-size: 11px; color: var(--ink); flex-shrink: 0; }
  .stem-path { font-size: 10px; color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; margin-left: auto; user-select: text; }
  .stem-metrics { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; font-size: 10px; color: var(--ink); }
  .muted { color: var(--muted); }
  .ok-text { color: var(--meter-green); font-weight: 600; }
  .warn-text { color: var(--danger); font-weight: 700; }
</style>
