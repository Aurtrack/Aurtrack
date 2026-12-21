<script lang="ts">
  // 单个蓝图风格设备槽卡片：透明节点组节点数或 CLAP 标识、旁通、复音数与实时预览手势参数滑块。

  import { dawApi } from '../lib/api';
  import type { DeviceParamDto, DeviceSlotDto } from '../lib/bindings';
  import { GestureSession } from '../lib/gesture';
  import { daw } from '../lib/stores/daw.svelte';
  import { isClapDevice } from '../lib/stores/dawHelpers';
  import {
    reachableSidechainSources,
    setDeviceSidechain,
    type SidechainSourceInput,
  } from '../lib/stores/dawM7';
  import { nodeEditor } from '../lib/stores/nodeEditor.svelte';
  import { presetsStore } from '../lib/stores/presets.svelte';

  interface Props {
    slot: DeviceSlotDto;
    index: number;
    nodeCount: number | null;
  }

  let { slot, index, nodeCount }: Props = $props();

  let params = $state<DeviceParamDto[]>([]);
  let loading = $state(false);
  let guiBusy = $state(false);
  let liveValues = $state<Record<number, number>>({});
  let gestures = new Map<number, GestureSession<number>>();

  const clap = $derived(isClapDevice(slot));
  const showSidechain = $derived(
    Boolean((slot.has_sidechain_input || slot.sidechain_source) && daw.project && daw.activeDeviceOwner),
  );
  const sidechainCandidates = $derived.by(() => {
    const project = daw.project;
    const owner = daw.activeDeviceOwner;
    if (!showSidechain || !project || !owner) return { tracks: [], buses: [] };
    return reachableSidechainSources(owner.kind, owner.id, project);
  });
  const sidechainValue = $derived.by(() => {
    const src = slot.sidechain_source;
    if (!src) return '';
    if (src.kind === 'track') return `${src.pre_fader ? 'track-pre' : 'track-post'}:${src.id}`;
    if (src.kind === 'bus') return `bus:${src.id}`;
    return '';
  });

  function parseSidechainValue(raw: string): SidechainSourceInput | null {
    if (!raw) return null;
    if (raw.startsWith('track-pre:')) {
      return { type: 'track', track_id: raw.slice('track-pre:'.length), pre_fader: true };
    }
    if (raw.startsWith('track-post:')) {
      return { type: 'track', track_id: raw.slice('track-post:'.length), pre_fader: false };
    }
    if (raw.startsWith('bus:')) {
      return { type: 'bus', bus_id: raw.slice('bus:'.length) };
    }
    return null;
  }

  $effect(() => {
    // 仅在设备槽位本体或挂载目标切换时拉取参数元数据，避免每次工程 revision 变动重复请求 IPC。
    const slotId = slot.id;
    const targetKey = clap ? (slot.plugin_id ?? '') : (slot.group_id ?? '');
    void targetKey;
    loading = true;
    void dawApi
      .getDeviceParameters(slotId)
      .then((list) => {
        params = list;
      })
      .catch(() => {
        params = [];
      })
      .finally(() => {
        loading = false;
      });
  });

  function currentValue(param: DeviceParamDto): number {
    if (param.id in liveValues) return liveValues[param.id];
    const override = slot.params.find((item) => item.id === param.id);
    return override ? override.value : param.current;
  }

  function stepFor(param: DeviceParamDto): number {
    const span = Math.abs(param.max - param.min);
    if (!Number.isFinite(span) || span <= 0) return 0.01;
    if (span >= 1000) return 1;
    if (span >= 50) return 0.1;
    return 0.005;
  }

  function formatVal(value: number, unit: string): string {
    if (!Number.isFinite(value)) return '0';
    const abs = Math.abs(value);
    const num = abs >= 100 ? value.toFixed(0) : abs >= 10 ? value.toFixed(1) : value.toFixed(2);
    return unit ? `${num} ${unit}` : num;
  }

  function handleInput(param: DeviceParamDto, value: number): void {
    const commandParamKey = clap ? String(param.id) : param.key;
    let session = gestures.get(param.id);
    if (!session || !session.isActive) {
      session = new GestureSession<number>(
        currentValue(param),
        {
          onPreview: (v) => {
            liveValues = { ...liveValues, [param.id]: v };
            return dawApi.previewDeviceParam(slot.id, param.id, v);
          },
          onCommit: async (v, gestureId) => {
            await daw.setDeviceParam(slot.id, commandParamKey, v, gestureId);
            const next = { ...liveValues };
            delete next[param.id];
            liveValues = next;
          },
        },
        'param',
      );
      gestures.set(param.id, session);
    }
    session.update(value);
  }

  function handleRelease(param: DeviceParamDto): void {
    const session = gestures.get(param.id);
    if (!session) return;
    gestures.delete(param.id);
    void session.commit();
  }

  function resetDefault(param: DeviceParamDto): void {
    const commandParamKey = clap ? String(param.id) : param.key;
    void dawApi.previewDeviceParam(slot.id, param.id, param.default_value);
    void daw.setDeviceParam(slot.id, commandParamKey, param.default_value);
  }

  async function togglePluginGui(): Promise<void> {
    if (guiBusy) return;
    guiBusy = true;
    try {
      if (slot.gui_open) await dawApi.closePluginGui(slot.id);
      else await dawApi.openPluginGui(slot.id);
      await daw.refreshBootstrap(true);
    } catch (error) {
      daw.showToast(error instanceof Error ? error.message : String(error), 'error');
    } finally {
      guiBusy = false;
    }
  }
</script>

<article class="device-card" class:bypassed={slot.bypassed}>
  <header class="card-head">
    <div class="title-col">
      <div class="title-line">
        <span class="slot-idx mono">#{index + 1}</span>
        <strong class="device-name" title={slot.name}>{slot.name}</strong>
      </div>
      <div class="badges-line">
        {#if clap}
          <span class="badge audio">{daw.t('devices.clapBadge')}</span>
          {#if !slot.has_gui}
            <span class="badge">{daw.t('devices.guiUnavailable')}</span>
          {/if}
        {:else if nodeCount !== null}
          <span class="badge midi">
            {daw.t('devices.transparentNodes', { count: nodeCount })}
          </span>
        {/if}
        {#if slot.sidechain_source}
          <span class="badge sc" title={daw.t('devices.sidechain')}>{daw.t('devices.sidechainBadge')}</span>
        {/if}
      </div>
    </div>

    <div class="head-actions">
      {#if clap && slot.has_gui}
        <button
          type="button"
          class="mini"
          class:primary={!slot.gui_open}
          class:active={slot.gui_open}
          disabled={guiBusy}
          onclick={() => void togglePluginGui()}
        >
          {slot.gui_open ? daw.t('devices.closeGui') : daw.t('devices.openGui')}
        </button>
      {:else if !clap && slot.group_id}
        <button
          type="button"
          class="mini primary"
          onclick={() => {
            if (slot.group_id) void nodeEditor.openGroupInEditor(slot.group_id, slot.id, slot.name);
          }}
        >
          {daw.t('devices.editNodes')}
        </button>
        <button
          type="button"
          class="mini"
          disabled={presetsStore.busy}
          onclick={() => {
            if (slot.group_id) {
              void presetsStore.exportGroupPreset(slot.group_id, {
                deviceId: slot.id,
                defaultName: slot.name,
              });
            }
          }}
        >
          {daw.t('devices.exportPreset')}
        </button>
      {/if}
      <button
        type="button"
        class="mini"
        class:active={!slot.bypassed}
        onclick={() => void daw.setDeviceBypass(slot.id, !slot.bypassed)}
      >
        {slot.bypassed ? daw.t('devices.bypass') : daw.t('devices.active')}
      </button>
      <button
        type="button"
        class="mini danger"
        onclick={() => void daw.removeDevice(slot.id)}
      >
        {daw.t('devices.remove')}
      </button>
    </div>
  </header>

  {#if !clap && slot.polyphony !== null}
    <div class="poly-row">
      <span>{daw.t('devices.polyphony')}</span>
      <select
        class="mono"
        value={String(slot.polyphony)}
        onchange={(e) =>
          void daw.setDevicePolyphony(slot.id, Number((e.currentTarget as HTMLSelectElement).value))}
      >
        {#each [1, 4, 8, 16, 32, 64] as voices}
          <option value={String(voices)}>{voices}</option>
        {/each}
      </select>
    </div>
  {/if}

  {#if showSidechain}
    <div class="sidechain-row">
      <span>{daw.t('devices.sidechain')}</span>
      <select
        class="sidechain-select mono"
        class:active={slot.sidechain_source !== null}
        value={sidechainValue}
        onchange={(e) =>
          void setDeviceSidechain(
            slot.id,
            parseSidechainValue((e.currentTarget as HTMLSelectElement).value),
          )}
      >
        <option value="">{daw.t('devices.sidechainNone')}</option>
        {#each sidechainCandidates.tracks as t (t.id)}
          <option value={`track-pre:${t.id}`}>{daw.t('devices.sidechainPre', { name: t.name })}</option>
          <option value={`track-post:${t.id}`}>{daw.t('devices.sidechainPost', { name: t.name })}</option>
        {/each}
        {#each sidechainCandidates.buses as b (b.id)}
          <option value={`bus:${b.id}`}>{daw.t('devices.sidechainBus', { name: b.name })}</option>
        {/each}
      </select>
    </div>
  {/if}

  <div class="params-body">
    {#if loading && params.length === 0}
      <div class="params-msg">{daw.t('devices.loadingParams')}</div>
    {:else if params.length === 0}
      <div class="params-msg">{daw.t('devices.noParams')}</div>
    {:else}
      {#each params as param (param.id)}
        {@const cur = currentValue(param)}
        <div class="param-row" title={daw.t('devices.resetHint')}>
          <div class="param-meta">
            <span class="param-label">{param.name}</span>
            <span class="param-val mono">{formatVal(cur, param.unit)}</span>
          </div>
          <input
            type="range"
            min={param.min}
            max={param.max}
            step={stepFor(param)}
            value={cur}
            oninput={(e) => handleInput(param, Number((e.currentTarget as HTMLInputElement).value))}
            onpointerup={() => handleRelease(param)}
            ondblclick={() => resetDefault(param)}
          />
        </div>
      {/each}
    {/if}
  </div>
</article>

<style>
  .device-card {
    width: 256px;
    flex-shrink: 0;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .device-card.bypassed { opacity: 0.56; }

  .card-head {
    padding: 7px 9px;
    background: var(--pane-head);
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .title-col { min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .title-line { display: flex; align-items: center; gap: 5px; }
  .badges-line { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; }
  .slot-idx { font-size: 10px; color: var(--blue); font-weight: 700; }
  .device-name { font-size: 11px; color: var(--ink); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .head-actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 3px; max-width: 136px; }
  .mini { padding: 2px 5px; font-size: 9px; }

  .poly-row,
  .sidechain-row {
    padding: 4px 9px;
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--muted);
  }

  .badge.sc {
    border-color: #0284c7;
    background: rgba(2, 132, 199, 0.12);
    color: #0369a1;
  }

  .sidechain-select {
    min-width: 0;
    max-width: 158px;
    font-size: 10px;
    padding: 1px 5px;
    text-overflow: ellipsis;
  }

  .sidechain-select.active {
    border-color: #0284c7;
    background: rgba(2, 132, 199, 0.08);
    color: #0369a1;
  }

  .params-body { flex: 1; overflow-y: auto; padding: 8px 9px; display: flex; flex-direction: column; gap: 7px; }
  .params-msg { color: var(--muted); font-family: var(--font-mono); font-size: 10px; padding: 10px 0; text-align: center; }
  .param-row { display: flex; flex-direction: column; gap: 2px; }
  .param-meta { display: flex; align-items: center; justify-content: space-between; font-size: 11px; }
  .param-label { color: var(--ink); }
  .param-val { color: var(--blue-dark); font-weight: 600; font-size: 10px; }
  .param-row input[type='range'] { width: 100%; margin: 0; }
</style>
