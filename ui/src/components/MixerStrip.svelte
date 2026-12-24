<script lang="ts">
  // 单个蓝图风格立体声混音通道条：统一复用轨道、自定义总线与主总线的推子手势、声像、M/S、表头与发送路由。

  import type { BusDto, BusSendDto, MixerDto } from '../lib/bindings';
  import { GestureSession } from '../lib/gesture';
  import { formatDb, formatPan } from '../lib/math/timelineMath';
  import { daw } from '../lib/stores/daw.svelte';
  import { MASTER_BUS_ID } from '../lib/stores/dawHelpers';
  import { resolveTrackColorHex, setBusColor, setTrackColor } from '../lib/stores/dawM9';
  import { telemetry, type StereoPeakHold } from '../lib/stores/telemetry.svelte';
  import ColorSwatchMenu from './ColorSwatchMenu.svelte';

  interface Props {
    stripKind: 'midi' | 'audio' | 'bus' | 'master';
    name: string;
    mixer: MixerDto;
    color?: string | null;
    selected?: boolean;
    peakHold?: StereoPeakHold;
    buses?: BusDto[];
    allBuses?: BusDto[];
    outputBusId?: string | null;
    sends?: BusSendDto[];
    deviceCount?: number;
    onSelect?: () => void;
    onPreview: (gain: number, pan: number) => Promise<void>;
    onCommitMixer: (patch: { gain?: number; pan?: number; muted?: boolean; solo?: boolean }, gestureId?: string) => Promise<unknown>;
    onOutputBusChange?: (busId: string) => void;
    onSetSend?: (targetBus: string, opts: { gain?: number; pre_fader?: boolean; remove?: boolean }) => void;
    onColorChange?: (color: string | null) => void;
    onDelete?: () => void;
  }

  let {
    stripKind,
    name,
    mixer,
    color,
    selected = false,
    peakHold,
    buses = [],
    allBuses,
    outputBusId = MASTER_BUS_ID,
    sends = [],
    deviceCount = 0,
    onSelect,
    onPreview,
    onCommitMixer,
    onOutputBusChange,
    onSetSend,
    onColorChange,
    onDelete,
  }: Props = $props();

  let liveVal = $state<{ gain: number; pan: number } | null>(null);
  let activeGesture: GestureSession<{ gain: number; pan: number }> | null = null;

  const displayed = $derived(liveVal ?? { gain: mixer.gain, pan: mixer.pan });
  const isTrack = $derived(stripKind === 'midi' || stripKind === 'audio');
  const canRoute = $derived(isTrack || stripKind === 'bus');
  const resolvedTrack = $derived.by(() => {
    if (!isTrack) return null;
    const list = daw.project?.tracks ?? [];
    return list.find((t) => t.mixer === mixer) ?? list.find((t) => t.sends === sends && t.name === name) ?? list.find((t) => t.name === name) ?? null;
  });
  const resolvedBus = $derived.by(() => {
    if (stripKind !== 'bus') return null;
    const list = allBuses ?? daw.project?.buses ?? [];
    return list.find((b) => b.mixer === mixer) ?? list.find((b) => b.sends === sends && b.name === name) ?? list.find((b) => b.name === name) ?? null;
  });
  const resolvedColor = $derived(
    stripKind === 'master' ? null : color !== undefined ? color : isTrack ? (resolvedTrack?.color ?? null) : (resolvedBus?.color ?? null),
  );
  const colorHex = $derived(resolveTrackColorHex(resolvedColor));
  const canEditColor = $derived(
    stripKind !== 'master'
      && (Boolean(onColorChange) || (isTrack && resolvedTrack !== null) || (stripKind === 'bus' && resolvedBus !== null && resolvedBus.id !== MASTER_BUS_ID)),
  );
  const availableBuses = $derived.by(() => {
    const used = new Set(sends.map((s) => s.target_bus_id));
    return buses.filter((b) => !used.has(b.id));
  });

  function sendTargetLabel(targetBusId: string): string {
    if (targetBusId === MASTER_BUS_ID) return daw.t('mixer.master');
    return (allBuses ?? buses).find((b) => b.id === targetBusId)?.name ?? targetBusId;
  }

  function badgeText(): string {
    if (stripKind === 'midi') return 'MIDI';
    if (stripKind === 'audio') return 'AUD';
    if (stripKind === 'bus') return 'BUS';
    return 'MST';
  }

  function meterPct(level: number): number {
    if (!Number.isFinite(level) || level <= 0.001) return 0;
    const db = 20 * Math.log10(level);
    return Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
  }

  function handleSliderInput(field: 'gain' | 'pan', value: number): void {
    const nextVal = { ...displayed, [field]: value };
    if (!activeGesture || !activeGesture.isActive) {
      activeGesture = new GestureSession(
        { gain: mixer.gain, pan: mixer.pan },
        {
          onPreview: (v) => {
            liveVal = v;
            return onPreview(v.gain, v.pan);
          },
          onCommit: async (v, gestureId) => {
            await onCommitMixer({ gain: v.gain, pan: v.pan }, gestureId);
            liveVal = null;
          },
        },
        'mixer',
      );
    }
    activeGesture.update(nextVal);
  }

  function handleSliderRelease(): void {
    if (!activeGesture) return;
    const session = activeGesture;
    activeGesture = null;
    void session.commit();
  }

  function handleColorSelect(nextColor: string | null): void {
    if (onColorChange) {
      onColorChange(nextColor);
      return;
    }
    if (isTrack && resolvedTrack) {
      void setTrackColor(resolvedTrack.id, nextColor);
    } else if (stripKind === 'bus' && resolvedBus && resolvedBus.id !== MASTER_BUS_ID) {
      void setBusColor(resolvedBus.id, nextColor);
    }
  }

  function handleStripClick(event: MouseEvent): void {
    const target = event.target as HTMLElement | null;
    if (target?.closest('input, select, button')) return;
    onSelect?.();
  }
</script>

<div
  class="strip"
  class:selected
  class:has-color={Boolean(colorHex)}
  class:bus-strip={stripKind === 'bus'}
  class:master-strip={stripKind === 'master'}
  style:border-top-color={colorHex ?? undefined}
  role="button"
  tabindex="0"
  onclick={handleStripClick}
  onkeydown={(e) => {
    if (e.key === 'Enter' && e.target === e.currentTarget) onSelect?.();
  }}
>
  <div class="strip-head">
    {#if canEditColor}
      <ColorSwatchMenu color={resolvedColor} onSelect={handleColorSelect} />
    {/if}
    <span class="badge" class:midi={stripKind === 'midi' || stripKind === 'master'} class:audio={stripKind === 'audio' || stripKind === 'bus'}>
      {badgeText()}
    </span>
    <span class="strip-name" title={name}>{name}</span>
    {#if onDelete}
      <button
        type="button"
        class="tiny ghost"
        title={daw.t('mixer.deleteBus')}
        onclick={onDelete}
      >
        ×
      </button>
    {/if}
  </div>

  {#if stripKind === 'master' && deviceCount > 0}
    <div class="master-fx-row">
      <span class="badge midi mono master-fx-badge">
        {daw.t('mixer.masterDevices', { count: deviceCount })}
      </span>
    </div>
  {/if}

  {#if canRoute && onOutputBusChange}
    <label class="routing-row">
      <span class="routing-label">
        {stripKind === 'bus' ? daw.t('mixer.busRoute') : daw.t('mixer.output')}
      </span>
      <select
        value={outputBusId || MASTER_BUS_ID}
        onchange={(e) => onOutputBusChange((e.currentTarget as HTMLSelectElement).value)}
      >
        <option value={MASTER_BUS_ID}>Master</option>
        {#each buses as bus (bus.id)}
          <option value={bus.id}>{bus.name}</option>
        {/each}
      </select>
    </label>
  {/if}

  {#if canRoute && onSetSend}
    <div class="sends-box" role="group" aria-label={daw.t('mixer.sends')}>
      <div class="sends-head">
        <span>{daw.t('mixer.sends')}</span>
        {#if availableBuses.length > 0}
          <select
            class="add-send-select"
            value=""
            onchange={(e) => {
              const target = (e.currentTarget as HTMLSelectElement).value;
              if (target) onSetSend(target, { gain: 0.35, pre_fader: false });
              (e.currentTarget as HTMLSelectElement).value = '';
            }}
          >
            <option value="">{daw.t('mixer.addSend')}</option>
            {#each availableBuses as bus (bus.id)}
              <option value={bus.id}>{bus.name}</option>
            {/each}
          </select>
        {/if}
      </div>

      {#each sends as send (send.target_bus_id)}
        {@const busLabel = sendTargetLabel(send.target_bus_id)}
        <div class="send-item">
          <span class="send-target" title={busLabel}>{busLabel}</span>
          <input
            type="range"
            min="0"
            max="1.5"
            step="0.01"
            value={send.gain}
            onchange={(e) => onSetSend(send.target_bus_id, { gain: Number((e.currentTarget as HTMLInputElement).value) })}
          />
          <button
            type="button"
            class="tiny"
            class:active={send.pre_fader}
            onclick={() => onSetSend(send.target_bus_id, { pre_fader: !send.pre_fader })}
          >
            {send.pre_fader ? daw.t('mixer.preFader') : daw.t('mixer.postFader')}
          </button>
          <button
            type="button"
            class="tiny ghost"
            title={daw.t('mixer.removeSend')}
            onclick={() => onSetSend(send.target_bus_id, { remove: true })}
          >
            ×
          </button>
        </div>
      {/each}
    </div>
  {/if}

  <div class="pan-row" role="group" aria-label="Pan">
    <input
      type="range"
      min="-1"
      max="1"
      step="0.01"
      value={displayed.pan}
      oninput={(e) => handleSliderInput('pan', Number((e.currentTarget as HTMLInputElement).value))}
      onpointerup={handleSliderRelease}
      ondblclick={() => void onCommitMixer({ pan: 0 })}
    />
    <span class="mono pan-val">{formatPan(displayed.pan, daw.t('mixer.panCenter'))}</span>
  </div>

  <div class="fader-stage" role="group" aria-label="Fader">
    <div class="fader-col">
      <input
        type="range"
        class="vertical-fader"
        min="0"
        max="2"
        step="0.005"
        value={displayed.gain}
        oninput={(e) => handleSliderInput('gain', Number((e.currentTarget as HTMLInputElement).value))}
        onpointerup={handleSliderRelease}
        ondblclick={() => void onCommitMixer({ gain: 1 })}
      />
    </div>

    <div class="stereo-meter" title={daw.t('mixer.clip')}>
      <button
        type="button"
        class="clip-led"
        class:lit={peakHold?.clipped}
        onclick={() => telemetry.clearClipIndicators()}
        aria-label={daw.t('mixer.clip')}
      ></button>
      <div class="meter-bars">
        <div class="bar-slot">
          <div class="bar-fill" style:height={`${meterPct(peakHold?.left ?? 0)}%`}></div>
          <div class="bar-hold" style:bottom={`${meterPct(peakHold?.holdLeft ?? 0)}%`}></div>
        </div>
        <div class="bar-slot">
          <div class="bar-fill" style:height={`${meterPct(peakHold?.right ?? 0)}%`}></div>
          <div class="bar-hold" style:bottom={`${meterPct(peakHold?.holdRight ?? 0)}%`}></div>
        </div>
      </div>
    </div>
  </div>

  <div class="db-readout mono">{formatDb(displayed.gain)}</div>

  <div class="ms-row" role="group" aria-label="Mute Solo">
    <button
      type="button"
      class="ms-btn"
      class:is-mute={mixer.muted}
      onclick={() => void onCommitMixer({ muted: !mixer.muted })}
    >
      M
    </button>
    {#if stripKind !== 'master'}
      <button
        type="button"
        class="ms-btn"
        class:is-solo={mixer.solo}
        onclick={() => void onCommitMixer({ solo: !mixer.solo })}
      >
        S
      </button>
    {/if}
  </div>
</div>

<style>
  .strip {
    width: 148px;
    flex-shrink: 0;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .strip.has-color { border-top-width: 3px; padding-top: 6px; }
  .strip.selected { border-color: var(--blue); background: var(--selected-tint); }
  .bus-strip { background: #f3faf9; border-color: rgba(15, 118, 110, 0.55); }
  .master-strip { margin-left: auto; background: #eef2fa; border-color: var(--blue); }
  .master-strip.selected { background: var(--selected-tint); box-shadow: inset 0 0 0 1px var(--blue); }

  .strip-head { display: flex; align-items: center; gap: 4px; }
  .strip-name { flex: 1; font-weight: 600; font-size: 11px; color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .master-fx-row { display: flex; align-items: center; justify-content: center; }
  .master-fx-badge { width: 100%; justify-content: center; font-size: 9px; padding: 2px 5px; cursor: pointer; }

  .routing-row { display: flex; align-items: center; justify-content: space-between; gap: 4px; font-family: var(--font-mono); font-size: 9px; color: var(--muted); }
  .routing-label { flex-shrink: 0; white-space: nowrap; }
  .routing-row select { flex: 1; min-width: 0; padding: 1px 4px; font-size: 9px; }

  .sends-box { background: var(--sheet); border: 1px solid var(--line); border-radius: var(--radius-sm); padding: 4px; display: flex; flex-direction: column; gap: 3px; max-height: 62px; overflow-y: auto; }
  .sends-head { display: flex; align-items: center; justify-content: space-between; font-family: var(--font-mono); font-size: 9px; color: var(--muted); }
  .add-send-select { max-width: 72px; padding: 1px 3px; font-size: 9px; }
  .send-item { display: flex; align-items: center; gap: 3px; }
  .send-target { width: 38px; font-size: 9px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); }
  .send-item input[type='range'] { flex: 1; min-width: 0; height: 10px; }
  .tiny { padding: 1px 4px; font-size: 9px; }

  .pan-row { display: flex; align-items: center; gap: 5px; }
  .pan-row input { flex: 1; min-width: 0; }
  .pan-val { width: 28px; text-align: right; font-size: 10px; color: var(--muted); }

  .fader-stage { flex: 1; min-height: 88px; display: flex; align-items: stretch; justify-content: center; gap: 12px; }
  .fader-col { display: flex; align-items: center; justify-content: center; width: 30px; }
  .vertical-fader { writing-mode: vertical-lr; direction: rtl; height: 100%; max-height: 124px; width: 22px; }

  .stereo-meter { display: flex; flex-direction: column; align-items: center; gap: 3px; }
  .clip-led { width: 18px; height: 6px; padding: 0; border-radius: 1px; background: #e5e7eb; border: 1px solid var(--line); }
  .clip-led.lit { background: var(--meter-red); border-color: var(--meter-red); }
  .meter-bars { flex: 1; display: flex; gap: 3px; padding: 2px; background: var(--pane-head); border: 1px solid var(--line); }
  .bar-slot { position: relative; width: 6px; height: 100%; background: #dde2ea; overflow: hidden; }
  .bar-fill { position: absolute; bottom: 0; left: 0; right: 0; background: linear-gradient(to top, var(--meter-green), var(--meter-amber) 78%, var(--meter-red)); transition: height 25ms linear; }
  .bar-hold { position: absolute; left: 0; right: 0; height: 2px; background: var(--ink); }

  .db-readout { text-align: center; font-size: 10px; font-weight: 700; color: var(--blue-dark); background: var(--pane-head); border: 1px solid var(--line); padding: 2px 4px; }
  .ms-row { display: flex; gap: 5px; justify-content: center; }
  .ms-btn { flex: 1; font-weight: 700; font-size: 10px; padding: 2px 0; }
  .ms-btn.is-mute { background: var(--mute-tint); border-color: var(--mute); color: var(--mute); }
  .ms-btn.is-solo { background: var(--solo-tint); border-color: var(--solo); color: var(--solo); }
</style>
