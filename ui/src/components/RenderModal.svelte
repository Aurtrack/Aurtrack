<script lang="ts">
  // 立体声 WAV 离线导出与批量分轨导出弹窗（蓝图浅色主题）：支持 16/24/32-bit 位深、Peak/LUFS 归一化、快捷区间与客观体检报告。

  import { dawApi, type AudioAnalysisDto, type NormalizeMode, type WavBitDepth } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { ticksPerBar } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import RenderStemsTab from './RenderStemsTab.svelte';

  type RenderTab = 'mix' | 'stems';
  const BAND_ROWS: readonly { key: 'low' | 'mid' | 'high'; labelKey: I18nKey }[] = [
    { key: 'low', labelKey: 'render.bands.low' },
    { key: 'mid', labelKey: 'render.bands.mid' },
    { key: 'high', labelKey: 'render.bands.high' },
  ];

  let activeTab = $state<RenderTab>('mix');
  let outputPath = $state('');
  let stemsOutputDir = $state('');
  let startBar = $state(1);
  let endBar = $state(5);
  let sampleRateOverride = $state<string>('project');
  let bitDepth = $state<WavBitDepth>('i16');
  let normalizeMode = $state<NormalizeMode>('none');
  let normalizeTargetDb = $state(-1.0);
  let analyze = $state(true);
  let exporting = $state(false);
  let stemsExporting = $state(false);
  let prevModalOpen = false;

  const project = $derived(daw.project);
  const barTicks = $derived(project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840);
  const totalBars = $derived(project ? Math.max(1, Math.ceil(project.length_ticks / barTicks)) : 4);
  const hasLoopRange = $derived(Boolean(project && project.loop_end_tick > project.loop_start_tick));
  const sortedMarkers = $derived(project ? [...project.markers].sort((a, b) => a.tick - b.tick) : []);
  const startTick = $derived(Math.max(0, Math.floor(startBar) - 1) * barTicks);
  const endTick = $derived(
    Math.max(Math.max(0, Math.floor(startBar) - 1) + 1, Math.floor(endBar) - 1) * barTicks,
  );
  const sampleRateValue = $derived(sampleRateOverride === 'project' ? undefined : Number(sampleRateOverride));
  const anyExporting = $derived(exporting || stemsExporting);

  $effect(() => {
    const open = daw.renderModalOpen;
    if (open && !prevModalOpen && project) {
      startBar = 1;
      endBar = totalBars + 1;
    }
    prevModalOpen = open;
  });

  function applyFullRange(): void {
    startBar = 1;
    endBar = totalBars + 1;
  }

  function applyLoopRange(): void {
    if (!project || project.loop_end_tick <= project.loop_start_tick) return;
    startBar = Math.max(1, Math.floor(project.loop_start_tick / barTicks) + 1);
    endBar = Math.max(startBar + 1, Math.ceil(project.loop_end_tick / barTicks) + 1);
  }

  function applyMarkerRange(event: Event): void {
    const select = event.currentTarget as HTMLSelectElement;
    if (!select.value || !project) return;
    const idx = Number(select.value);
    const marker = sortedMarkers[idx];
    if (!marker) return;
    const nextTick = sortedMarkers[idx + 1]?.tick ?? project.length_ticks;
    startBar = Math.max(1, Math.floor(marker.tick / barTicks) + 1);
    endBar = Math.max(startBar + 1, Math.ceil(nextTick / barTicks) + 1);
    select.value = '';
  }

  function handleNormalizeChange(event: Event): void {
    const next = (event.currentTarget as HTMLSelectElement).value as NormalizeMode;
    normalizeMode = next;
    if (next === 'peak') normalizeTargetDb = -1.0;
    else if (next === 'lufs') normalizeTargetDb = -14.0;
  }

  const closeModal = (): void => { if (!anyExporting) daw.renderModalOpen = false; };
  const handleWindowKeydown = (event: KeyboardEvent): void => {
    if (daw.renderModalOpen && event.key === 'Escape' && !anyExporting) { event.preventDefault(); closeModal(); }
  };
  const handleBackdropPointerDown = (event: PointerEvent): void => {
    if (event.button === 0 && event.target === event.currentTarget) closeModal();
  };
  async function browseOutputPath(): Promise<void> {
    const picked = await dawApi.pickSaveWavPath().catch(() => null);
    if (picked) outputPath = picked;
  }

  async function handleExport(): Promise<void> {
    const trimmed = outputPath.trim();
    if (!trimmed) {
      daw.showToast(daw.t('toast.needPath'), 'error');
      return;
    }
    const args: Parameters<typeof daw.renderWav>[0] = {
      output_path: trimmed,
      start_tick: startTick,
      end_tick: endTick,
      bit_depth: bitDepth,
      normalize_mode: normalizeMode,
      analyze,
    };
    if (sampleRateValue !== undefined) args.sample_rate = sampleRateValue;
    if (normalizeMode !== 'none' && Number.isFinite(normalizeTargetDb)) {
      args.normalize_target_db = normalizeTargetDb;
    }
    exporting = true;
    try {
      await daw.renderWav(args);
    } finally {
      exporting = false;
    }
  }

  const linearToDb = (v: number): number =>
    !Number.isFinite(v) || v <= 1e-6 ? -120 : Math.max(-120, 20 * Math.log10(v));
  const formatGainDb = (gain: number): string => {
    if (!Number.isFinite(gain) || gain <= 1e-6) return '-∞ dB';
    const db = 20 * Math.log10(gain);
    return `${db >= 0 ? '+' : ''}${db.toFixed(2)} dB`;
  };
  const rmsDb = (a: AudioAnalysisDto): number =>
    linearToDb(Math.sqrt((a.rms_left * a.rms_left + a.rms_right * a.rms_right) / 2));
  const crestFactorDb = (a: AudioAnalysisDto): number => {
    const rms = rmsDb(a);
    return rms <= -119.5 || a.peak_db <= -119.5 ? 0 : Math.max(0, a.peak_db - rms);
  };
  const clippingCount = (a: AudioAnalysisDto): number =>
    typeof a.clipping_samples === 'number'
      ? a.clipping_samples
      : Math.max(a.peak_left, a.peak_right) >= 1.0 ? 1 : 0;
  const pct = (r: number): string =>
    `${(Math.max(0, Math.min(1, Number.isFinite(r) ? r : 0)) * 100).toFixed(1)}%`;
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if daw.renderModalOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onpointerdown={handleBackdropPointerDown}>
    <div class="modal-panel render-panel" role="dialog" aria-modal="true" aria-label={daw.t('render.title')}>
      <header class="modal-header">
        <h2>{daw.t('render.title')}</h2>
        <button type="button" class="ghost" disabled={anyExporting} onclick={closeModal}>×</button>
      </header>

      <div class="modal-body">
        <div class="tab-bar" role="tablist" aria-label={daw.t('render.title')}>
          <button type="button" role="tab" class="tab-btn" class:active={activeTab === 'mix'} aria-selected={activeTab === 'mix'} disabled={anyExporting} onclick={() => (activeTab = 'mix')}>
            {daw.t('render.tabMix')}
          </button>
          <button type="button" role="tab" class="tab-btn" class:active={activeTab === 'stems'} aria-selected={activeTab === 'stems'} disabled={anyExporting} onclick={() => (activeTab = 'stems')}>
            {daw.t('render.tabStems')}
          </button>
        </div>

        <div class="preset-row">
          <span class="preset-label mono">{daw.t('render.rangePreset')}</span>
          <button type="button" class="mini-btn" onclick={applyFullRange}>{daw.t('render.rangeFull')}</button>
          <button type="button" class="mini-btn" disabled={!hasLoopRange} onclick={applyLoopRange}>
            {daw.t('render.rangeLoop')}
          </button>
          {#if sortedMarkers.length > 0}
            <select class="mono marker-select" aria-label={daw.t('render.rangeMarker')} onchange={applyMarkerRange}>
              <option value="">{daw.t('render.rangeMarker')}</option>
              {#each sortedMarkers as marker, idx (marker.id)}
                <option value={String(idx)}>{marker.name} (Bar {Math.floor(marker.tick / barTicks) + 1})</option>
              {/each}
            </select>
          {/if}
        </div>

        <div class="grid-3">
          <label class="form-row">
            <span>{daw.t('render.startBar')}</span>
            <input type="number" class="mono" min="1" max={Math.max(512, totalBars)} bind:value={startBar} />
          </label>
          <label class="form-row">
            <span>{daw.t('render.endBar')}</span>
            <input type="number" class="mono" min="2" max={Math.max(513, totalBars + 1)} bind:value={endBar} />
          </label>
          <label class="form-row">
            <span>{daw.t('render.sampleRate')}</span>
            <select class="mono" bind:value={sampleRateOverride}>
              <option value="project">{daw.t('render.projectRate', { rate: project?.sample_rate ?? 48_000 })}</option>
              <option value="44100">44100 Hz</option>
              <option value="48000">48000 Hz</option>
              <option value="96000">96000 Hz</option>
            </select>
          </label>
        </div>

        <div class="grid-encode" class:with-target={normalizeMode !== 'none'}>
          <label class="form-row">
            <span>{daw.t('render.bitDepth')}</span>
            <select class="mono" bind:value={bitDepth}>
              <option value="i16">{daw.t('render.bitDepth.i16')}</option>
              <option value="i24">{daw.t('render.bitDepth.i24')}</option>
              <option value="f32">{daw.t('render.bitDepth.f32')}</option>
            </select>
          </label>
          <label class="form-row">
            <span>{daw.t('render.normalize')}</span>
            <select class="mono" value={normalizeMode} onchange={handleNormalizeChange}>
              <option value="none">{daw.t('render.normalize.none')}</option>
              <option value="peak">{daw.t('render.normalize.peak')}</option>
              <option value="lufs">{daw.t('render.normalize.lufs')}</option>
            </select>
          </label>
          {#if normalizeMode !== 'none'}
            <label class="form-row">
              <span>{daw.t('render.normalizeTarget', { unit: normalizeMode === 'lufs' ? 'LUFS' : 'dBFS' })}</span>
              <input type="number" class="mono" min="-60" max="0" step="0.5" bind:value={normalizeTargetDb} />
            </label>
          {/if}
        </div>

        <label class="check-row">
          <input type="checkbox" bind:checked={analyze} />
          <span>{daw.t('render.analyze')}</span>
        </label>

        {#if activeTab === 'mix'}
          <div class="form-row">
            <label for="wav-path-input">{daw.t('render.outputPath')}</label>
            <div class="path-line">
              <input id="wav-path-input" type="text" class="mono" placeholder="output.wav" bind:value={outputPath} />
              <button type="button" onclick={() => void browseOutputPath()}>{daw.t('render.browse')}</button>
            </div>
          </div>

          {#if daw.renderReport}
            {@const report = daw.renderReport}
            {@const analysis = report.analysis}
            <section class="report-card">
              <div class="report-head">
                <div class="report-meta">
                  <strong>{daw.t('render.reportTitle')}</strong>
                  {#if report.bit_depth}
                    <span class="badge mono">{report.bit_depth.toUpperCase()}</span>
                  {/if}
                  {#if typeof report.applied_gain === 'number' && Math.abs(report.applied_gain - 1) > 1e-4}
                    <span class="badge audio mono">{daw.t('render.appliedGain')} {formatGainDb(report.applied_gain)}</span>
                  {/if}
                </div>
                <span class="mono muted" title={report.output_path}>{report.output_path}</span>
              </div>

              {#if analysis}
                {@const clips = clippingCount(analysis)}
                <div class="metrics-grid">
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.peak')}</span>
                    <span class="value mono">{analysis.peak_db.toFixed(2)} dBFS</span>
                    <span class="sub mono">L {linearToDb(analysis.peak_left).toFixed(1)} / R {linearToDb(analysis.peak_right).toFixed(1)}</span>
                  </div>
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.rms')}</span>
                    <span class="value mono">{rmsDb(analysis).toFixed(2)} dBFS</span>
                    <span class="sub mono">L {linearToDb(analysis.rms_left).toFixed(1)} / R {linearToDb(analysis.rms_right).toFixed(1)}</span>
                  </div>
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.lufs')}</span>
                    <span class="value mono">{analysis.integrated_lufs.toFixed(2)} LUFS</span>
                  </div>
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.crest')}</span>
                    <span class="value mono">{crestFactorDb(analysis).toFixed(2)} dB</span>
                  </div>
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.clipping')}</span>
                    <span class="value mono" class:warn-text={clips > 0} class:ok-text={clips === 0}>
                      {clips === 0 ? daw.t('render.metric.clippingClean') : daw.t('render.metric.clippingDetected', { count: clips })}
                    </span>
                  </div>
                  <div class="metric">
                    <span class="label">{daw.t('render.metric.duration')}</span>
                    <span class="value mono">{report.duration_seconds.toFixed(2)} s</span>
                    <span class="sub mono">{report.frames} @ {report.sample_rate} Hz</span>
                  </div>
                </div>

                <div class="bands-card">
                  <div class="bands-title">{daw.t('render.bands.title')}</div>
                  {#each BAND_ROWS as band (band.key)}
                    <div class="band-row">
                      <span>{daw.t(band.labelKey)}</span>
                      <div class="band-track"><div class={`band-bar ${band.key}`} style:width={pct(analysis.bands[band.key])}></div></div>
                      <span class="mono band-pct">{pct(analysis.bands[band.key])}</span>
                    </div>
                  {/each}
                </div>
              {/if}
            </section>
          {/if}
        {:else}
          <RenderStemsTab bind:outputDir={stemsOutputDir} {startTick} {endTick} sampleRate={sampleRateValue} {bitDepth} {normalizeMode} {normalizeTargetDb} {analyze} bind:exporting={stemsExporting} />
        {/if}
      </div>

      <footer class="modal-footer">
        <button type="button" disabled={anyExporting} onclick={closeModal}>{daw.t('render.close')}</button>
        {#if activeTab === 'mix'}
          <button type="button" class="primary" disabled={exporting} onclick={() => void handleExport()}>
            {exporting ? daw.t('render.exporting') : daw.t('render.export')}
          </button>
        {/if}
      </footer>
    </div>
  </div>
{/if}

<style>
  .render-panel { width: min(720px, 94vw); }
  .tab-bar { display: flex; gap: 4px; border-bottom: 1px solid var(--line); padding-bottom: 8px; }
  .tab-btn { padding: 4px 12px; font-size: 11px; }
  .preset-row { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; padding: 6px 8px; background: var(--pane-head); border: 1px solid var(--line); }
  .preset-label { font-size: 10px; font-weight: 700; color: var(--muted); margin-right: 2px; }
  .mini-btn { padding: 2px 8px; font-size: 10px; }
  .marker-select { max-width: 220px; padding: 2px 6px; font-size: 10px; }
  .form-row { display: flex; flex-direction: column; gap: 4px; font-family: var(--font-mono); font-size: 10px; color: var(--muted); }
  .path-line { display: flex; gap: 8px; }
  .path-line input { flex: 1; min-width: 0; }
  .grid-3, .grid-encode.with-target { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; }
  .grid-encode { display: grid; grid-template-columns: repeat(2, 1fr); gap: 10px; }
  .check-row { display: inline-flex; align-items: center; gap: 7px; color: var(--ink); cursor: pointer; font-size: 11px; }
  .report-card { background: var(--surface); border: 1px solid var(--line); padding: 12px; display: flex; flex-direction: column; gap: 12px; }
  .report-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; color: var(--ink); flex-wrap: wrap; }
  .report-meta { display: inline-flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .muted { color: var(--muted); font-size: 10px; overflow: hidden; text-overflow: ellipsis; max-width: 260px; white-space: nowrap; }
  .metrics-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }
  .metric { background: var(--sheet); border: 1px solid var(--line); padding: 8px; display: flex; flex-direction: column; gap: 2px; }
  .metric .label { font-family: var(--font-mono); font-size: 9px; color: var(--muted); }
  .metric .value { font-size: 13px; font-weight: 700; color: var(--ink); }
  .metric .sub { font-size: 10px; color: var(--muted); }
  .ok-text { color: var(--meter-green) !important; }
  .warn-text { color: var(--danger) !important; }
  .bands-card { display: flex; flex-direction: column; gap: 6px; }
  .bands-title { font-family: var(--font-mono); font-size: 10px; font-weight: 700; color: var(--ink); }
  .band-row { display: grid; grid-template-columns: 148px 1fr 48px; align-items: center; gap: 8px; font-size: 11px; color: var(--muted); }
  .band-track { height: 9px; background: var(--pane-head); border: 1px solid var(--line); overflow: hidden; }
  .band-bar { height: 100%; }
  .band-bar.low { background: var(--blue-dark); }
  .band-bar.mid { background: var(--blue); }
  .band-bar.high { background: var(--audio-accent); }
  .band-pct { text-align: right; color: var(--ink); }
</style>
