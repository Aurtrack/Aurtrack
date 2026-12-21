<script lang="ts">
  // 顶层设备链画布中的单个设备槽卡片：透明节点组（含节点数、重排、旁通与进入节点图）或 CLAP 只读卡片。

  import { dawApi } from '../../lib/api';
  import type { DeviceSlotDto } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { daw } from '../../lib/stores/daw.svelte';
  import { isClapDevice } from '../../lib/stores/dawHelpers';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';

  interface Props {
    ownerId: string;
    slot: DeviceSlotDto;
    index: number;
    total: number;
    nodeCount: number | null;
    wireInColor: string;
    selected: boolean;
    onSelect: () => void;
    onEnter: () => void;
  }

  let {
    ownerId,
    slot,
    index,
    total,
    nodeCount,
    wireInColor,
    selected,
    onSelect,
    onEnter,
  }: Props = $props();

  const clap = $derived(isClapDevice(slot));
  let guiBusy = $state(false);

  const sidechainName = $derived.by(() => {
    const src = slot.sidechain_source;
    if (!src) return null;
    const project = daw.project;
    if (src.kind === 'track') {
      return project?.tracks.find((item) => item.id === src.id)?.name ?? src.id;
    }
    if (src.kind === 'bus') {
      return project?.buses.find((item) => item.id === src.id)?.name ?? src.id;
    }
    return src.id;
  });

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

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="slot-card"
  class:selected
  class:bypassed={slot.bypassed}
  class:clap
  onclick={(e) => {
    e.stopPropagation();
    onSelect();
  }}
  ondblclick={onEnter}
>
  <span class="ep-dot left" style:background={wireInColor}></span>
  <span class="ep-dot right" style:background={SOCKET_COLORS.audio_stereo}></span>

  <header class="slot-head">
    <div class="slot-title-row">
      <span class="slot-num mono">#{index + 1}</span>
      <strong class="slot-name" title={slot.name}>{slot.name}</strong>
    </div>
    <div class="slot-badges">
      {#if clap}
        <span class="badge audio">{daw.t('devices.clapBadge')}</span>
        {#if !slot.has_gui}
          <span class="badge">{daw.t('devices.guiUnavailable')}</span>
        {/if}
      {:else}
        {#if nodeCount !== null}
          <span class="badge midi mono">{nodeCount} 节点</span>
        {/if}
        <span class="badge">
          {slot.polyphony !== null ? daw.t('nodes.instrumentBadge') : daw.t('nodes.effectBadge')}
        </span>
      {/if}
      {#if sidechainName}
        <span class="badge sc-active mono" title={daw.t('nodes.sidechainTag', { name: sidechainName })}>
          {daw.t('nodes.sidechainTag', { name: sidechainName })}
        </span>
      {:else if slot.has_sidechain_input}
        <span class="badge sc-ready mono" title={daw.t('devices.sidechain')}>
          {daw.t('devices.sidechainBadge')}
        </span>
      {/if}
    </div>
  </header>

  <div class="slot-body">
    <div class="slot-controls">
      <button
        type="button"
        class="mini"
        class:active={!slot.bypassed}
        onclick={(e) => {
          e.stopPropagation();
          void daw.setDeviceBypass(slot.id, !slot.bypassed);
        }}
      >
        {slot.bypassed ? daw.t('devices.bypass') : daw.t('devices.active')}
      </button>

      <div class="reorder-btns">
        <button
          type="button"
          class="mini icon-btn"
          disabled={index === 0}
          title="左移设备"
          onclick={(e) => {
            e.stopPropagation();
            void nodeEditor.reorderDevice(ownerId, slot.id, index - 1);
          }}
        >
          ←
        </button>
        <button
          type="button"
          class="mini icon-btn"
          disabled={index === total - 1}
          title="右移设备"
          onclick={(e) => {
            e.stopPropagation();
            void nodeEditor.reorderDevice(ownerId, slot.id, index + 1);
          }}
        >
          →
        </button>
      </div>
    </div>

    {#if clap}
      {#if slot.has_gui}
        <button
          type="button"
          class="enter-graph-btn"
          class:primary={!slot.gui_open}
          class:active={slot.gui_open}
          disabled={guiBusy}
          onclick={(e) => {
            e.stopPropagation();
            void togglePluginGui();
          }}
        >
          {slot.gui_open ? daw.t('devices.closeGui') : daw.t('devices.openGui')}
        </button>
      {/if}
      <div class="clap-note mono">{daw.t('nodes.clapReadOnly')}</div>
    {:else}
      <button
        type="button"
        class="enter-graph-btn primary"
        onclick={(e) => {
          e.stopPropagation();
          onEnter();
        }}
      >
        进入节点图 (双击 / Tab)
      </button>
    {/if}
  </div>
</div>

<style>
  .slot-card {
    position: relative;
    width: 226px;
    flex-shrink: 0;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-radius: 3px;
    box-shadow: 0 2px 6px rgba(27, 31, 38, 0.08);
    display: flex;
    flex-direction: column;
    cursor: pointer;
  }

  .slot-card.selected { outline: 2px solid var(--blue); border-color: var(--blue); }
  .slot-card.bypassed { opacity: 0.58; border-style: dashed; }

  .ep-dot {
    position: absolute;
    top: 50%;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    border: 1.5px solid #ffffff;
    box-shadow: 0 0 0 1px rgba(27, 31, 38, 0.35);
  }
  .ep-dot.left { left: 0; transform: translate(-50%, -50%); }
  .ep-dot.right { right: 0; transform: translate(50%, -50%); }

  .slot-head {
    padding: 7px 10px;
    background: #e4ecf5;
    border-bottom: 1px solid #9bb6e4;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .slot-card.clap .slot-head { background: #e2f2ef; border-bottom-color: #7cc0b7; }
  .slot-title-row { display: flex; align-items: center; gap: 5px; }
  .slot-num { font-size: 10px; font-weight: 700; color: var(--blue-dark); }
  .slot-name { font-size: 11.5px; color: var(--ink); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .slot-badges { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; }
  .badge.sc-active {
    border-color: #0284c7; background: rgba(2, 132, 199, 0.12); color: #0369a1;
    max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .badge.sc-ready {
    border-style: dashed; border-color: var(--line-strong);
    background: transparent; color: var(--muted); opacity: 0.78;
  }

  .slot-body { padding: 8px 10px; display: flex; flex-direction: column; gap: 7px; }
  .slot-controls { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .reorder-btns { display: flex; gap: 3px; }
  .mini { padding: 2px 6px; font-size: 10px; }
  .icon-btn { padding: 2px 6px; font-size: 11px; }
  .enter-graph-btn { width: 100%; padding: 5px 8px; font-size: 10.5px; }
  .clap-note {
    font-size: 9.5px;
    color: var(--muted);
    background: var(--sheet);
    border: 1px dashed var(--line);
    padding: 5px 7px;
    border-radius: 2px;
    line-height: 1.35;
  }
</style>
