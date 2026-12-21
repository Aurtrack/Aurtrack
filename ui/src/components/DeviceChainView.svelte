<script lang="ts">
  // [05] 设备链独立模块化面板：切换目标通道、挂载内置透明预设节点组或打开 CLAP 插件浏览器。

  import type { DeviceSlotDto, PresetSummaryDto } from '../lib/bindings';
  import { daw } from '../lib/stores/daw.svelte';
  import { MASTER_BUS_ID } from '../lib/stores/dawHelpers';
  import { presetsStore } from '../lib/stores/presets.svelte';
  import DeviceCard from './DeviceCard.svelte';

  let presetMenuOpen = $state(false);

  const owner = $derived(daw.activeDeviceOwner);
  const project = $derived(daw.project);
  const presets = $derived(daw.bootstrap?.built_in_presets ?? []);
  const instrumentPresets = $derived(
    presets.filter((p) => p.category.toLowerCase().includes('instrument')),
  );
  const effectPresets = $derived(
    presets.filter((p) => !p.category.toLowerCase().includes('instrument')),
  );

  function nodeCountForSlot(slot: DeviceSlotDto): number | null {
    if (!slot.group_id) return null;
    const fromGroups = project?.groups.find((g) => g.id === slot.group_id)?.node_count;
    if (fromGroups !== undefined) return fromGroups;
    return presets.find((p) => p.group_id === slot.group_id)?.node_count ?? null;
  }

  function pickPreset(preset: PresetSummaryDto): void {
    presetMenuOpen = false;
    void daw.addPresetDevice(preset.group_id);
  }
</script>

<section class="device-chain">
  <div class="section-head">
    <span class="index">05</span>
    <span class="title">{daw.t('devices.title')}</span>
    <span class="rule"></span>
    <span class="meta">{owner ? `${owner.name} · ${owner.devices.length}` : '—'}</span>
  </div>

  <div class="chain-toolbar">
    {#if project}
      <label class="target-picker">
        <span>{daw.t('devices.target')}</span>
        <select
          value={owner ? `${owner.kind}:${owner.id}` : ''}
          onchange={(e) => {
            const raw = (e.currentTarget as HTMLSelectElement).value;
            const sep = raw.indexOf(':');
            if (sep < 0) return;
            const kind = raw.slice(0, sep);
            const id = raw.slice(sep + 1);
            if (kind === 'track' && id) daw.selectTrack(id);
            else if (kind === 'bus' && id) daw.selectBus(id);
            else if (kind === 'master') daw.selectMaster();
          }}
        >
          {#each project.tracks as track (track.id)}
            <option value={`track:${track.id}`}>[{daw.t('devices.trackTag')}] {track.name}</option>
          {/each}
          {#each project.buses as bus (bus.id)}
            <option value={`bus:${bus.id}`}>[{daw.t('devices.busTag')}] {bus.name}</option>
          {/each}
          <option value={`master:${MASTER_BUS_ID}`}>
            [{daw.t('devices.masterTag')}] {daw.t('mixer.master')}
          </option>
        </select>
      </label>
    {/if}

    <div class="actions">
      <div class="preset-menu-wrap">
        <button
          type="button"
          class="mini primary"
          disabled={!owner}
          onclick={() => (presetMenuOpen = !presetMenuOpen)}
        >
          {daw.t('devices.addPreset')} ▾
        </button>

        {#if presetMenuOpen}
          <div class="preset-dropdown" role="menu">
            <div class="preset-group-label">{daw.t('devices.presetGroup.instrument')}</div>
            {#each instrumentPresets as preset (preset.group_id)}
              <button type="button" class="preset-item" onclick={() => pickPreset(preset)}>
                <div class="preset-row">
                  <span class="preset-name">{preset.name}</span>
                  <span class="badge midi mono">{preset.node_count}N</span>
                </div>
                <span class="preset-desc">{preset.description}</span>
              </button>
            {/each}

            <div class="preset-group-label">{daw.t('devices.presetGroup.effect')}</div>
            {#each effectPresets as preset (preset.group_id)}
              <button type="button" class="preset-item" onclick={() => pickPreset(preset)}>
                <div class="preset-row">
                  <span class="preset-name">{preset.name}</span>
                  <span class="badge audio mono">{preset.node_count}N</span>
                </div>
                <span class="preset-desc">{preset.description}</span>
              </button>
            {/each}
          </div>
        {/if}
      </div>

      <button
        type="button"
        class="mini"
        onclick={() => {
          presetMenuOpen = false;
          presetsStore.open();
        }}
      >
        {daw.t('devices.presetBrowser')}
      </button>

      <button
        type="button"
        class="mini accent-audio"
        disabled={!owner}
        onclick={() => (daw.pluginModalOpen = true)}
      >
        {daw.t('devices.addClap')}
      </button>
    </div>
  </div>

  {#if !owner}
    <div class="empty-chain">{daw.t('devices.noTarget')}</div>
  {:else if owner.devices.length === 0}
    <div class="empty-chain">{daw.t('devices.empty')}</div>
  {:else}
    <div class="rack-scroll">
      {#each owner.devices as slot, idx (slot.id)}
        <DeviceCard
          {slot}
          index={idx}
          nodeCount={nodeCountForSlot(slot)}
        />
      {/each}
    </div>
  {/if}
</section>

<style>
  .device-chain {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
  }

  .chain-toolbar {
    padding: 5px 10px;
    background: var(--pane-head);
    border-bottom: 1px solid var(--line);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px;
    flex-shrink: 0;
  }

  .target-picker {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--muted);
  }

  .target-picker select {
    max-width: 168px;
    padding: 2px 5px;
    font-size: 10px;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .mini {
    padding: 2px 7px;
    font-size: 10px;
  }

  .preset-menu-wrap { position: relative; }

  .preset-dropdown {
    position: absolute;
    right: 0;
    top: calc(100% + 4px);
    width: 288px;
    max-height: 320px;
    overflow-y: auto;
    background: var(--sheet);
    border: 1px solid var(--line-strong);
    box-shadow: 0 12px 28px rgba(27, 31, 38, 0.16);
    padding: 5px;
    z-index: 50;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .preset-group-label {
    padding: 4px 6px 2px;
    font-family: var(--font-mono);
    font-size: 9px;
    font-weight: 700;
    color: var(--muted);
    letter-spacing: 0.06em;
  }

  .preset-item {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 2px;
    padding: 6px 8px;
    text-align: left;
    background: transparent;
    border-color: transparent;
    white-space: normal;
  }

  .preset-item:hover { background: var(--selected-tint); border-color: var(--line); }
  .preset-row { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .preset-name { font-family: var(--font-sans); font-weight: 600; font-size: 11px; color: var(--ink); }
  .preset-desc { font-family: var(--font-sans); font-size: 10px; color: var(--muted); }

  .empty-chain {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--muted);
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 18px;
    text-align: center;
  }

  .rack-scroll {
    flex: 1;
    min-height: 0;
    padding: 8px;
    display: flex;
    gap: 8px;
    overflow-x: auto;
    overflow-y: hidden;
  }
</style>
