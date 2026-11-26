<script lang="ts">
  // 轨道与总线水平设备链视图：切换目标通道、挂载内置透明预设节点组或打开 CLAP 插件浏览器。

  import type { DeviceSlotDto, PresetSummaryDto } from '../lib/bindings';
  import { daw } from '../lib/stores/daw.svelte';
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
  <div class="chain-toolbar">
    <div class="left">
      <strong>{daw.t('devices.title')}</strong>
      {#if project}
        <label class="target-picker">
          <span>{daw.t('devices.target')}</span>
          <select
            value={owner ? `${owner.kind}:${owner.id}` : ''}
            onchange={(e) => {
              const [kind, id] = (e.currentTarget as HTMLSelectElement).value.split(':');
              if (kind === 'track' && id) daw.selectTrack(id);
              if (kind === 'bus' && id) daw.selectBus(id);
            }}
          >
            {#each project.tracks as track (track.id)}
              <option value={`track:${track.id}`}>[Track] {track.name}</option>
            {/each}
            {#each project.buses as bus (bus.id)}
              <option value={`bus:${bus.id}`}>[Bus] {bus.name}</option>
            {/each}
          </select>
        </label>
      {/if}
    </div>

    <div class="right">
      <div class="preset-menu-wrap">
        <button
          type="button"
          class="primary"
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
        class="accent-cyan"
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
          revision={daw.bootstrap?.revision ?? 0}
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
    background: var(--bg-canvas);
    overflow: hidden;
  }

  .chain-toolbar {
    height: 34px;
    padding: 0 12px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-shrink: 0;
  }

  .left,
  .right { display: flex; align-items: center; gap: 8px; }
  .target-picker { display: inline-flex; align-items: center; gap: 6px; color: var(--text-secondary); font-size: 11px; }
  .preset-menu-wrap { position: relative; }

  .preset-dropdown {
    position: absolute;
    right: 0;
    top: calc(100% + 5px);
    width: 300px;
    max-height: 360px;
    overflow-y: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-md);
    box-shadow: 0 16px 36px rgba(0, 0, 0, 0.55);
    padding: 6px;
    z-index: 45;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .preset-group-label {
    padding: 4px 6px 2px;
    font-size: 10px;
    font-weight: 700;
    color: var(--text-muted);
    text-transform: uppercase;
    letter-spacing: 0.05em;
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

  .preset-item:hover { background: var(--bg-hover); border-color: var(--border-hairline); }
  .preset-row { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .preset-name { font-weight: 600; color: var(--text-primary); }
  .preset-desc { font-size: 10px; color: var(--text-muted); }

  .empty-chain {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--text-muted);
    padding: 20px;
    text-align: center;
  }

  .rack-scroll {
    flex: 1;
    min-height: 0;
    padding: 10px;
    display: flex;
    gap: 10px;
    overflow-x: auto;
    overflow-y: hidden;
  }
</style>
