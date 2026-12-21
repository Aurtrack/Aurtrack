<script lang="ts">
  // 主总线实时频谱与 ITU-R BS.1770 响度分析模块：24 段 ISO 对数频谱画布、M/S/I LUFS 读数与立体声相位相关条。

  import { daw } from '../lib/stores/daw.svelte';
  import { resetLoudnessMeter } from '../lib/stores/dawM5Editing';
  import { SPECTRUM_BANDS, formatLufs, telemetry } from '../lib/stores/telemetry.svelte';

  const SPECTRUM_H = 112;
  const SPECTRUM_FLOOR_DB = 72;
  const MIN_HZ = 28;
  const MAX_HZ = 18_000;
  const LOG_SPAN = Math.log(MAX_HZ / MIN_HZ);
  const DB_LINES = [-12, -24, -48] as const;
  const FREQ_TICKS = [
    { hz: 63, label: '63' },
    { hz: 250, label: '250' },
    { hz: 1000, label: '1k' },
    { hz: 4000, label: '4k' },
    { hz: 16000, label: '16k' },
  ] as const;
  const MONO_FONT = '"Cascadia Mono", Consolas, "Microsoft YaHei", monospace';

  let frameEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let canvasW = $state(230);

  const lufsHot = $derived(telemetry.lufsIntegrated > -9);
  const lufsTarget = $derived(telemetry.lufsIntegrated >= -16 && telemetry.lufsIntegrated <= -12);
  const corr = $derived(
    Number.isFinite(telemetry.stereoCorrelation)
      ? Math.max(-1, Math.min(1, telemetry.stereoCorrelation))
      : 0,
  );
  const corrOutOfPhase = $derived(corr < 0);
  const corrPct = $derived(((corr + 1) / 2) * 100);
  const corrFillLeft = $derived(Math.min(50, corrPct));
  const corrFillWidth = $derived(Math.abs(corrPct - 50));
  const corrLabel = $derived(`${corr > 0.005 ? '+' : ''}${corr.toFixed(2)}`);

  $effect(() => {
    if (!frameEl) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        canvasW = Math.max(120, Math.floor(entry.contentRect.width));
      }
    });
    ro.observe(frameEl);
    return () => ro.disconnect();
  });

  $effect(() => {
    const canvas = canvasEl;
    const bands = telemetry.spectrumBands;
    const holds = telemetry.spectrumHolds;
    const w = canvasW;
    if (!canvas) return;

    const dpr = window.devicePixelRatio || 1;
    const tw = Math.round(w * dpr);
    const th = Math.round(SPECTRUM_H * dpr);
    if (canvas.width !== tw || canvas.height !== th) {
      canvas.width = tw;
      canvas.height = th;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const padTop = 6;
    const padBottom = 16;
    const padX = 5;
    const plotW = Math.max(40, w - padX * 2);
    const plotH = SPECTRUM_H - padTop - padBottom;

    ctx.clearRect(0, 0, w, SPECTRUM_H);
    ctx.fillStyle = '#f8f9fa';
    ctx.fillRect(0, 0, w, SPECTRUM_H);

    // 水平 dB 标线（-12 / -24 / -48 dB，对应后端 -72..0 dB 范围）。
    ctx.font = `600 8px ${MONO_FONT}`;
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'right';
    for (const db of DB_LINES) {
      const y = Math.round(padTop + (Math.abs(db) / SPECTRUM_FLOOR_DB) * plotH) + 0.5;
      ctx.strokeStyle = '#dde2ea';
      ctx.lineWidth = 1;
      ctx.setLineDash([2, 2]);
      ctx.beginPath();
      ctx.moveTo(padX, y);
      ctx.lineTo(w - padX, y);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = '#8d98a8';
      ctx.fillText(`${db}`, w - padX - 1, y - 5);
    }

    const gap = 2;
    const barW = Math.max(2, (plotW - gap * (SPECTRUM_BANDS - 1)) / SPECTRUM_BANDS);
    const grad = ctx.createLinearGradient(0, padTop + plotH, 0, padTop);
    grad.addColorStop(0, '#0f766e');
    grad.addColorStop(0.58, '#2f5fd0');
    grad.addColorStop(0.84, '#d97706');
    grad.addColorStop(1, '#c9382b');

    for (let i = 0; i < SPECTRUM_BANDS; i += 1) {
      const x = padX + i * (barW + gap);
      ctx.fillStyle = 'rgba(184, 192, 203, 0.22)';
      ctx.fillRect(x, padTop, barW, plotH);

      const level = Math.max(0, Math.min(1, bands[i] ?? 0));
      const barH = Math.round(level * plotH);
      if (barH > 0) {
        ctx.fillStyle = grad;
        ctx.fillRect(x, padTop + plotH - barH, barW, barH);
      }

      const hold = Math.max(0, Math.min(1, holds[i] ?? 0));
      if (hold > 0.005) {
        const capY = Math.max(padTop, padTop + plotH - Math.round(hold * plotH) - 1);
        ctx.fillStyle = hold >= 0.88 ? '#c9382b' : '#1e3f8f';
        ctx.fillRect(x, capY, barW, 2);
      }
    }

    // 底部频率坐标轴（63 / 250 / 1k / 4k / 16k）。
    const axisY = padTop + plotH + 0.5;
    ctx.strokeStyle = '#b8c0cb';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(padX, axisY);
    ctx.lineTo(w - padX, axisY);
    ctx.stroke();

    ctx.fillStyle = '#5f6878';
    ctx.textBaseline = 'top';
    for (const tick of FREQ_TICKS) {
      const ratio = Math.max(0, Math.min(1, Math.log(tick.hz / MIN_HZ) / LOG_SPAN));
      const tx = padX + ratio * plotW;
      ctx.textAlign = ratio < 0.08 ? 'left' : ratio > 0.9 ? 'right' : 'center';
      ctx.fillText(tick.label, tx, padTop + plotH + 4);
    }
  });
</script>

<aside class="meter-panel" aria-label={daw.t('meter.title')}>
  <div class="meter-head">
    <span class="badge midi">BS.1770</span>
    <span class="meter-title mono">{daw.t('meter.title')}</span>
    <button
      type="button"
      class="tiny"
      title={daw.t('meter.resetTitle')}
      onclick={() => void resetLoudnessMeter()}
    >
      {daw.t('meter.reset')}
    </button>
  </div>

  <div class="meter-block">
    <span class="block-label mono">{daw.t('meter.spectrum')}</span>
    <div class="spectrum-frame" bind:this={frameEl}>
      <canvas
        bind:this={canvasEl}
        class="spectrum-canvas"
        aria-label={daw.t('meter.spectrum')}
        style:width={`${canvasW}px`}
        style:height={`${SPECTRUM_H}px`}
      ></canvas>
    </div>
  </div>

  <div class="meter-block">
    <div class="block-row">
      <span class="block-label mono">LUFS</span>
      <span class="target-hint mono">{daw.t('meter.targetHint')}</span>
    </div>
    <div class="lufs-grid">
      <div class="lufs-cell">
        <span class="cell-key mono">{daw.t('meter.momentary')}</span>
        <span class="cell-val mono">{formatLufs(telemetry.lufsMomentary)}</span>
      </div>
      <div class="lufs-cell">
        <span class="cell-key mono">{daw.t('meter.shortTerm')}</span>
        <span class="cell-val mono">{formatLufs(telemetry.lufsShortTerm)}</span>
      </div>
      <div class="lufs-cell" class:is-target={lufsTarget && !lufsHot} class:is-hot={lufsHot}>
        <span class="cell-key mono">{daw.t('meter.integrated')}</span>
        <span class="cell-val mono">{formatLufs(telemetry.lufsIntegrated)}</span>
      </div>
    </div>
  </div>

  <div class="meter-block">
    <div class="block-row">
      <span class="block-label mono">{daw.t('meter.correlation')}</span>
      <span class="corr-val mono" class:is-neg={corrOutOfPhase}>{corrLabel}</span>
    </div>
    <div class="corr-track" role="meter" aria-valuemin={-1} aria-valuemax={1} aria-valuenow={Number(corr.toFixed(2))}>
      <div
        class="corr-fill"
        class:is-neg={corrOutOfPhase}
        style:left={`${corrFillLeft}%`}
        style:width={`${corrFillWidth}%`}
      ></div>
      <div class="corr-zero"></div>
      <div class="corr-marker" class:is-neg={corrOutOfPhase} style:left={`${corrPct}%`}></div>
    </div>
    <div class="corr-axis mono">
      <span>-1</span>
      <span>0</span>
      <span>+1</span>
    </div>
  </div>
</aside>

<style>
  .meter-panel { width: 248px; flex-shrink: 0; background: var(--surface); border: 1px solid var(--line-strong); border-radius: var(--radius-md); padding: 8px; display: flex; flex-direction: column; gap: 8px; }
  .meter-head { display: flex; align-items: center; gap: 5px; }
  .meter-title { flex: 1; font-size: 10px; font-weight: 700; color: var(--ink); letter-spacing: 0.04em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tiny { padding: 1px 6px; font-size: 9px; height: 19px; }
  .meter-block { display: flex; flex-direction: column; gap: 4px; }
  .block-row { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .block-label { font-size: 9px; color: var(--muted); letter-spacing: 0.03em; }
  .target-hint { font-size: 9px; color: var(--blue-dark); }
  .spectrum-frame { border: 1px solid var(--line); border-radius: var(--radius-sm); background: #f8f9fa; overflow: hidden; }
  .spectrum-canvas { display: block; }
  .lufs-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 4px; }
  .lufs-cell { display: flex; flex-direction: column; align-items: center; gap: 2px; padding: 4px 3px; background: var(--pane-head); border: 1px solid var(--line); border-radius: var(--radius-sm); }
  .lufs-cell.is-target { border-color: var(--blue); background: var(--blue-tint); }
  .lufs-cell.is-hot { border-color: var(--danger); background: var(--danger-tint); }
  .cell-key { font-size: 8.5px; color: var(--muted); }
  .cell-val { font-size: 12px; font-weight: 700; color: var(--ink); }
  .lufs-cell.is-target .cell-val { color: var(--blue-dark); }
  .lufs-cell.is-hot .cell-val { color: var(--danger); }
  .corr-val { font-size: 10px; font-weight: 700; color: var(--audio-accent); }
  .corr-val.is-neg { color: #c9382b; }
  .corr-track { position: relative; height: 12px; background: var(--pane-head); border: 1px solid var(--line); border-radius: var(--radius-sm); overflow: hidden; }
  .corr-fill { position: absolute; top: 1px; bottom: 1px; background: rgba(15, 118, 110, 0.28); }
  .corr-fill.is-neg { background: rgba(201, 56, 43, 0.28); }
  .corr-zero { position: absolute; top: 0; bottom: 0; left: 50%; width: 1px; background: var(--line-strong); }
  .corr-marker { position: absolute; top: 0; bottom: 0; width: 3px; transform: translateX(-50%); background: var(--blue); }
  .corr-marker.is-neg { background: #c9382b; }
  .corr-axis { display: flex; justify-content: space-between; font-size: 8.5px; color: var(--muted); }
</style>
