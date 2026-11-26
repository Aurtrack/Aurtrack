<script lang="ts">
  // 立体声 WAV 离线导出与客观音频体检报告弹窗：峰值、RMS、ITU-R BS.1770 LUFS、波峰因数、削波与三频段能量分布。

  import { dawApi, type AudioAnalysisDto } from '../lib/api';
  import { ticksPerBar } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';

  let outputPath = $state('');
  let startBar = $state(1);
  let endBar = $state(5);
  let sampleRateOverride = $state<string>('project');
  let analyze = $state(true);
  let exporting = $state(false);

  const project = $derived(daw.project);
  const barTicks = $derived(
    project ? ticksPerBar(project.time_sig_num, project.time_sig_den) : 3840,
  );

  $effect(() => {
    if (daw.renderModalOpen && project) {
      const totalBars = Math.max(1, Math.round(project.length_ticks / barTicks));
      startBar = 1;
      endBar = totalBars + 1;
    }
  });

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
    const startIdx = Math.max(0, Math.floor(startBar) - 1);
    const endIdx = Math.max(startIdx + 1, Math.floor(endBar) - 1);
    const args: {
      output_path: string;
      start_tick: number;
      end_tick: number;
      sample_rate?: number;
      analyze: boolean;
    } = {
      output_path: trimmed,
      start_tick: startIdx * barTicks,
      end_tick: endIdx * barTicks,
      analyze,
    };
    if (sampleRateOverride !== 'project') {
      args.sample_rate = Number(sampleRateOverride);
    }

    exporting = true;
    try {
      await daw.renderWav(args);
    } finally {
      exporting = false;
    }
  }

  function linearToDb(value: number): number {
    if (!Number.isFinite(value) || value <= 1e-6) return -120;
    return Math.max(-120, 20 * Math.log10(value));
  }

  function rmsDb(analysis: AudioAnalysisDto): number {
    const meanSq = (analysis.rms_left * analysis.rms_left + analysis.rms_right * analysis.rms_right) / 2;
    return linearToDb(Math.sqrt(meanSq));
  }

  function crestFactorDb(analysis: AudioAnalysisDto): number {
    const rms = rmsDb(analysis);
    if (rms <= -119.5 || analysis.peak_db <= -119.5) return 0;
    return Math.max(0, analysis.peak_db - rms);
  }

  function clippingCount(analysis: AudioAnalysisDto): number {
    if (typeof analysis.clipping_samples === 'number') return analysis.clipping_samples;
    return Math.max(analysis.peak_left, analysis.peak_right) >= 1.0 ? 1 : 0;
  }

  function pct(ratio: number): string {
    const clamped = Math.max(0, Math.min(1, Number.isFinite(ratio) ? ratio : 0));
    return `${(clamped * 100).toFixed(1)}%`;
  }
</script>

{#if daw.renderModalOpen}
  <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label={daw.t('render.title')}>
    <div class="modal-panel">
      <header class="modal-header">
        <h2>{daw.t('render.title')}</h2>
        <button type="button" class="ghost" onclick={() => (daw.renderModalOpen = false)}>
          ✕
        </button>
      </header>

      <div class="modal-body">
        <div class="form-row">
          <label for="wav-path-input">{daw.t('render.outputPath')}</label>
          <div class="path-line">
            <input
              id="wav-path-input"
              type="text"
              class="mono"
              placeholder="output.wav"
              bind:value={outputPath}
            />
            <button type="button" onclick={browseOutputPath}>
              {daw.t('render.browse')}
            </button>
          </div>
        </div>

        <div class="grid-3">
          <label class="form-row">
            <span>{daw.t('render.startBar')}</span>
            <input type="number" class="mono" min="1" max="512" bind:value={startBar} />
          </label>
          <label class="form-row">
            <span>{daw.t('render.endBar')}</span>
            <input type="number" class="mono" min="2" max="513" bind:value={endBar} />
          </label>
          <label class="form-row">
            <span>{daw.t('render.sampleRate')}</span>
            <select class="mono" bind:value={sampleRateOverride}>
              <option value="project">
                {daw.t('render.projectRate', { rate: project?.sample_rate ?? 48_000 })}
              </option>
              <option value="44100">44100 Hz</option>
              <option value="48000">48000 Hz</option>
              <option value="96000">96000 Hz</option>
            </select>
          </label>
        </div>

        <label class="check-row">
          <input type="checkbox" bind:checked={analyze} />
          <span>{daw.t('render.analyze')}</span>
        </label>

        {#if daw.renderReport}
          {@const report = daw.renderReport}
          {@const analysis = report.analysis}
          <section class="report-card">
            <div class="report-head">
              <strong>{daw.t('render.reportTitle')}</strong>
              <span class="mono muted">{report.output_path}</span>
            </div>

            {#if analysis}
              {@const clips = clippingCount(analysis)}
              <div class="metrics-grid">
                <div class="metric">
                  <span class="label">{daw.t('render.metric.peak')}</span>
                  <span class="value mono">{analysis.peak_db.toFixed(2)} dBFS</span>
                  <span class="sub mono">
                    L {linearToDb(analysis.peak_left).toFixed(1)} / R {linearToDb(analysis.peak_right).toFixed(1)}
                  </span>
                </div>
                <div class="metric">
                  <span class="label">{daw.t('render.metric.rms')}</span>
                  <span class="value mono">{rmsDb(analysis).toFixed(2)} dBFS</span>
                  <span class="sub mono">
                    L {linearToDb(analysis.rms_left).toFixed(1)} / R {linearToDb(analysis.rms_right).toFixed(1)}
                  </span>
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
                    {clips === 0
                      ? daw.t('render.metric.clippingClean')
                      : daw.t('render.metric.clippingDetected', { count: clips })}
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
                <div class="band-row">
                  <span>{daw.t('render.bands.low')}</span>
                  <div class="band-track">
                    <div class="band-bar low" style:width={pct(analysis.bands.low)}></div>
                  </div>
                  <span class="mono band-pct">{pct(analysis.bands.low)}</span>
                </div>
                <div class="band-row">
                  <span>{daw.t('render.bands.mid')}</span>
                  <div class="band-track">
                    <div class="band-bar mid" style:width={pct(analysis.bands.mid)}></div>
                  </div>
                  <span class="mono band-pct">{pct(analysis.bands.mid)}</span>
                </div>
                <div class="band-row">
                  <span>{daw.t('render.bands.high')}</span>
                  <div class="band-track">
                    <div class="band-bar high" style:width={pct(analysis.bands.high)}></div>
                  </div>
                  <span class="mono band-pct">{pct(analysis.bands.high)}</span>
                </div>
              </div>
            {/if}
          </section>
        {/if}
      </div>

      <footer class="modal-footer">
        <button type="button" onclick={() => (daw.renderModalOpen = false)}>
          {daw.t('render.close')}
        </button>
        <button type="button" class="primary" disabled={exporting} onclick={handleExport}>
          {exporting ? daw.t('render.exporting') : daw.t('render.export')}
        </button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .form-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11px;
    color: var(--text-secondary);
  }

  .path-line {
    display: flex;
    gap: 8px;
  }

  .path-line input {
    flex: 1;
    min-width: 0;
  }

  .grid-3 {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .check-row {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    color: var(--text-primary);
    cursor: pointer;
  }

  .report-card {
    background: var(--bg-canvas);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-md);
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .report-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .muted {
    color: var(--text-muted);
    font-size: 10px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .metrics-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  .metric {
    background: var(--bg-panel);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-sm);
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .metric .label {
    font-size: 10px;
    color: var(--text-muted);
  }

  .metric .value {
    font-size: 14px;
    font-weight: 700;
    color: var(--text-primary);
  }

  .metric .sub {
    font-size: 10px;
    color: var(--text-secondary);
  }

  .ok-text {
    color: #4ade80 !important;
  }

  .warn-text {
    color: #f87171 !important;
  }

  .bands-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .bands-title {
    font-size: 11px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .band-row {
    display: grid;
    grid-template-columns: 148px 1fr 48px;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    color: var(--text-secondary);
  }

  .band-track {
    height: 10px;
    background: var(--bg-input);
    border: 1px solid var(--border-hairline);
    border-radius: 999px;
    overflow: hidden;
  }

  .band-bar {
    height: 100%;
    border-radius: 999px;
  }

  .band-bar.low {
    background: var(--accent-amber);
  }

  .band-bar.mid {
    background: var(--meter-green);
  }

  .band-bar.high {
    background: var(--accent-cyan);
  }

  .band-pct {
    text-align: right;
    color: var(--text-primary);
  }
</style>
