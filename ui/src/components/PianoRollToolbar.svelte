<script lang="ts">
  // 钢琴卷帘蓝图工具栏：网格吸附、调式高亮与吸附、量化/摇摆/人性化、移调/剪贴板与缩放/键盘试听控制。

  import type { I18nKey } from '../lib/i18n';
  import { SNAP_OPTIONS, type SnapOption } from '../lib/math/pianoRollMath';
  import { NOTE_ROOT_NAMES, SCALE_DEFINITIONS, type ScaleId } from '../lib/math/pianoScale';
  import { daw } from '../lib/stores/daw.svelte';

  const SCALE_LABEL_KEYS: Record<ScaleId, I18nKey> = {
    off: 'piano.scale.off',
    major: 'piano.scale.major',
    minor: 'piano.scale.minor',
    pentatonic_major: 'piano.scale.pentatonic_major',
    pentatonic_minor: 'piano.scale.pentatonic_minor',
    dorian: 'piano.scale.dorian',
    harmonic_minor: 'piano.scale.harmonic_minor',
    blues: 'piano.scale.blues',
  };

  const STRENGTH_OPTIONS = [
    { value: 0.5, label: '50%' },
    { value: 0.75, label: '75%' },
    { value: 1, label: '100%' },
  ] as const;

  const SWING_OPTIONS = [
    { value: 0, label: '0%' },
    { value: 0.2, label: '20%' },
    { value: 0.35, label: '35%' },
    { value: 0.5, label: '50%' },
  ] as const;

  interface Props {
    snapId: SnapOption['id'];
    rowHeight: number;
    pxPerTick: number;
    scaleRoot: number;
    scaleId: ScaleId;
    scaleSnap: boolean;
    quantizeStrength: number;
    quantizeSwing: number;
    disabled: boolean;
    hasNotes: boolean;
    selectedCount: number;
    clipboardCount: number;
    onSnapChange: (id: SnapOption['id']) => void;
    onRowHeightChange: (next: number) => void;
    onPxPerTickChange: (next: number) => void;
    onScaleRootChange: (root: number) => void;
    onScaleIdChange: (id: ScaleId) => void;
    onToggleScaleSnap: () => void;
    onStrengthChange: (strength: number) => void;
    onSwingChange: (swing: number) => void;
    onQuantize: () => void;
    onHumanize: () => void;
    onTranspose: (semitones: number) => void;
    onCopy: () => void;
    onPaste: () => void;
    onDuplicate: () => void;
  }

  let {
    snapId, rowHeight, pxPerTick, scaleRoot, scaleId, scaleSnap,
    quantizeStrength, quantizeSwing, disabled, hasNotes, selectedCount, clipboardCount,
    onSnapChange, onRowHeightChange, onPxPerTickChange,
    onScaleRootChange, onScaleIdChange, onToggleScaleSnap,
    onStrengthChange, onSwingChange, onQuantize, onHumanize,
    onTranspose, onCopy, onPaste, onDuplicate,
  }: Props = $props();

  const scaleActive = $derived(scaleId !== 'off');
</script>

<div class="toolbar">
  <label class="tool-group">
    <span class="tool-label">{daw.t('piano.snap')}</span>
    <select
      class="mono"
      value={snapId}
      onchange={(e) => onSnapChange((e.currentTarget as HTMLSelectElement).value as SnapOption['id'])}
    >
      {#each SNAP_OPTIONS as opt}
        <option value={opt.id}>{opt.id === 'free' ? daw.t('piano.snap.free') : opt.id}</option>
      {/each}
    </select>
  </label>

  <span class="tool-sep" aria-hidden="true"></span>

  <div class="tool-group">
    <span class="tool-label">{daw.t('piano.scale')}</span>
    <select
      class="mono root-sel"
      aria-label={daw.t('piano.scale')}
      value={String(scaleRoot)}
      onchange={(e) => onScaleRootChange(Number((e.currentTarget as HTMLSelectElement).value))}
    >
      {#each NOTE_ROOT_NAMES as name, idx}
        <option value={String(idx)}>{name}</option>
      {/each}
    </select>
    <select
      class="mono"
      aria-label={daw.t('piano.scale')}
      value={scaleId}
      onchange={(e) => onScaleIdChange((e.currentTarget as HTMLSelectElement).value as ScaleId)}
    >
      {#each SCALE_DEFINITIONS as def}
        <option value={def.id}>{daw.t(SCALE_LABEL_KEYS[def.id])}</option>
      {/each}
    </select>
    <button type="button" class="mini" class:active={scaleSnap && scaleActive} disabled={!scaleActive} onclick={onToggleScaleSnap}>
      {daw.t('piano.scaleSnap')}
    </button>
  </div>

  <span class="tool-sep" aria-hidden="true"></span>

  <div class="tool-group">
    <label class="tool-group">
      <span class="tool-label">{daw.t('piano.strength')}</span>
      <select
        class="mono pct-sel"
        value={String(quantizeStrength)}
        disabled={disabled}
        onchange={(e) => onStrengthChange(Number((e.currentTarget as HTMLSelectElement).value))}
      >
        {#each STRENGTH_OPTIONS as opt}
          <option value={String(opt.value)}>{opt.label}</option>
        {/each}
      </select>
    </label>
    <label class="tool-group">
      <span class="tool-label">{daw.t('piano.swing')}</span>
      <select
        class="mono pct-sel"
        value={String(quantizeSwing)}
        disabled={disabled}
        onchange={(e) => onSwingChange(Number((e.currentTarget as HTMLSelectElement).value))}
      >
        {#each SWING_OPTIONS as opt}
          <option value={String(opt.value)}>{opt.label}</option>
        {/each}
      </select>
    </label>
    <button type="button" class="mini" title={daw.t('piano.quantizeTitle')} disabled={disabled || !hasNotes} onclick={onQuantize}>
      {daw.t('piano.quantize')}
    </button>
    <button type="button" class="mini" title={daw.t('piano.humanizeTitle')} disabled={disabled || !hasNotes} onclick={onHumanize}>
      {daw.t('piano.humanize')}
    </button>
  </div>

  <span class="tool-sep" aria-hidden="true"></span>

  <div class="tool-group">
    <button type="button" class="mini" disabled={disabled || !hasNotes} onclick={() => onTranspose(-12)}>{daw.t('piano.transposeDown')}</button>
    <button type="button" class="mini" disabled={disabled || !hasNotes} onclick={() => onTranspose(12)}>{daw.t('piano.transposeUp')}</button>
    <button type="button" class="mini" disabled={disabled || selectedCount === 0} onclick={onCopy}>{daw.t('piano.copy')}</button>
    <button type="button" class="mini" disabled={disabled || clipboardCount === 0} onclick={onPaste}>{daw.t('piano.paste')}</button>
    <button type="button" class="mini" disabled={disabled || selectedCount === 0} onclick={onDuplicate}>{daw.t('piano.duplicate')}</button>
  </div>

  <span class="spacer"></span>

  <div class="tool-group">
    <span class="tool-label">{daw.t('piano.keyHeight')}</span>
    <button type="button" class="mini" onclick={() => onRowHeightChange(Math.max(10, rowHeight - 2))}>−</button>
    <span class="mono readout">{rowHeight}px</span>
    <button type="button" class="mini" onclick={() => onRowHeightChange(Math.min(28, rowHeight + 2))}>+</button>
  </div>

  <div class="tool-group">
    <span class="tool-label">{daw.t('piano.timeZoom')}</span>
    <button type="button" class="mini" title={daw.t('piano.zoomOut')} onclick={() => onPxPerTickChange(Math.max(0.03, pxPerTick * 0.8))}>−</button>
    <span class="mono readout">{Math.round(pxPerTick * 1000)}%</span>
    <button type="button" class="mini" title={daw.t('piano.zoomIn')} onclick={() => onPxPerTickChange(Math.min(0.6, pxPerTick * 1.25))}>+</button>
  </div>

  <div class="tool-group">
    <button type="button" class="mini" class:active={daw.keyboardPianoEnabled} title={daw.t('piano.keyboardActive')} onclick={() => (daw.keyboardPianoEnabled = !daw.keyboardPianoEnabled)}>
      🎹
    </button>
    {#each [3, 4, 5] as oct}
      <button type="button" class="mini" class:active={daw.pianoOctave === oct} onclick={() => daw.setPianoOctave(oct)}>C{oct}</button>
    {/each}
  </div>
</div>

<style>
  .toolbar { padding: 4px 10px; background: var(--pane-head); border-bottom: 1px solid var(--line); display: flex; align-items: center; flex-wrap: wrap; gap: 6px 8px; flex-shrink: 0; }
  .tool-group { display: inline-flex; align-items: center; gap: 4px; }
  .tool-sep { width: 1px; height: 14px; background: var(--line); flex-shrink: 0; }
  .tool-label { font-family: var(--font-mono); font-size: 9px; color: var(--muted); white-space: nowrap; }
  .toolbar select { height: 20px; padding: 0 4px; font-size: 10px; }
  .root-sel { min-width: 40px; }
  .pct-sel { min-width: 50px; }
  .mini { height: 20px; padding: 0 6px; font-size: 10px; }
  .readout { min-width: 34px; text-align: center; font-size: 9px; color: var(--muted); }
  .spacer { flex: 1; min-width: 8px; }
</style>
