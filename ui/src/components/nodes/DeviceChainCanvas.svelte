<script lang="ts">
  // 顶层设备链信号流蓝图画布：展示源输入 → 设备槽卡片链 → 目标总线输出，支持直接插入透明预设与下钻节点图。

  import type { DeviceSlotDto, PresetSummaryDto } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { daw } from '../../lib/stores/daw.svelte';
  import { MASTER_BUS_ID, isClapDevice, isMidiTrack } from '../../lib/stores/dawHelpers';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import ChainSlotCard from './ChainSlotCard.svelte';

  interface Props {
    selectedSlotId: string | null;
    onSelectSlot: (slotId: string | null) => void;
    onRequestFocus?: () => void;
  }

  let { selectedSlotId, onSelectSlot, onRequestFocus }: Props = $props();

  let presetMenuOpen = $state(false);

  const project = $derived(daw.project);
  const owner = $derived(nodeEditor.activeChainTarget);
  const presets = $derived(daw.bootstrap?.built_in_presets ?? []);
  const instrumentPresets = $derived(
    presets.filter((p) => p.category.toLowerCase().includes('instrument')),
  );
  const effectPresets = $derived(
    presets.filter((p) => !p.category.toLowerCase().includes('instrument')),
  );

  const ownerTrack = $derived(
    owner?.kind === 'track' ? (project?.tracks.find((item) => item.id === owner.id) ?? null) : null,
  );
  const ownerBus = $derived(
    owner?.kind === 'bus' ? (project?.buses.find((item) => item.id === owner.id) ?? null) : null,
  );

  const sourceInfo = $derived.by(() => {
    if (!owner) return { title: '', sub: '', color: SOCKET_COLORS.audio_stereo, badge: 'AUDIO' };
    if (owner.kind === 'master') {
      return {
        title: daw.t('nodes.masterInput'),
        sub: daw.t('nodes.masterOutput'),
        color: SOCKET_COLORS.audio_stereo,
        badge: 'MST',
      };
    }
    if (owner.kind === 'bus') {
      return { title: '汇入总线输入', sub: daw.t('nodes.busInput'), color: SOCKET_COLORS.audio_stereo, badge: 'BUS' };
    }
    if (isMidiTrack(ownerTrack)) {
      return { title: 'MIDI 音符输入', sub: daw.t('nodes.trackInput'), color: SOCKET_COLORS.note, badge: 'MIDI' };
    }
    return { title: '音频素材输入', sub: daw.t('nodes.trackInput'), color: SOCKET_COLORS.audio_stereo, badge: 'AUDIO' };
  });

  const sinkName = $derived.by(() => {
    if (!owner) return daw.t('mixer.master');
    if (owner.kind === 'master') return daw.t('nodes.hardwareOut');
    if (owner.kind === 'bus' && ownerBus?.output_bus_id && ownerBus.output_bus_id !== MASTER_BUS_ID) {
      const target = project?.buses.find((item) => item.id === ownerBus.output_bus_id);
      if (target) return target.name;
    }
    if (owner.kind === 'track' && ownerTrack?.output_bus_id && ownerTrack.output_bus_id !== MASTER_BUS_ID) {
      const bus = project?.buses.find((item) => item.id === ownerTrack.output_bus_id);
      if (bus) return bus.name;
    }
    return daw.t('mixer.master');
  });

  function nodeCountForSlot(slot: DeviceSlotDto): number | null {
    if (!slot.group_id) return null;
    const fromGroups = project?.groups.find((g) => g.id === slot.group_id)?.node_count;
    return fromGroups !== undefined
      ? fromGroups
      : (presets.find((p) => p.group_id === slot.group_id)?.node_count ?? null);
  }

  function enterSlot(slot: DeviceSlotDto): void {
    if (isClapDevice(slot) || !slot.group_id) return;
    void nodeEditor.enterGroup(slot.group_id, { slotId: slot.id, label: slot.name, resetStack: true });
  }

  function pickPreset(preset: PresetSummaryDto): void {
    presetMenuOpen = false;
    void daw.addPresetDevice(preset.group_id);
  }

  function wireColorBefore(index: number): string {
    return owner?.kind === 'track' && isMidiTrack(ownerTrack) && index === 0
      ? SOCKET_COLORS.note
      : SOCKET_COLORS.audio_stereo;
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="chain-canvas"
  onpointerdown={() => {
    presetMenuOpen = false;
    onRequestFocus?.();
  }}
>
  <div class="floating-bar" onpointerdown={(e) => e.stopPropagation()}>
    <div class="preset-wrap">
      <button
        type="button"
        class="mini primary"
        disabled={!owner}
        onclick={() => (presetMenuOpen = !presetMenuOpen)}
      >
        + 添加透明预设 ▾
      </button>

      {#if presetMenuOpen}
        <div class="preset-menu" role="menu">
          <div class="preset-cat">{daw.t('devices.presetGroup.instrument')}</div>
          {#each instrumentPresets as preset (preset.group_id)}
            <button type="button" class="preset-opt" onclick={() => pickPreset(preset)}>
              <div class="preset-head">
                <span class="preset-name">{preset.name}</span>
                <span class="badge midi mono">{preset.node_count}N</span>
              </div>
              <span class="preset-desc">{preset.description}</span>
            </button>
          {/each}

          <div class="preset-cat">{daw.t('devices.presetGroup.effect')}</div>
          {#each effectPresets as preset (preset.group_id)}
            <button type="button" class="preset-opt" onclick={() => pickPreset(preset)}>
              <div class="preset-head">
                <span class="preset-name">{preset.name}</span>
                <span class="badge audio mono">{preset.node_count}N</span>
              </div>
              <span class="preset-desc">{preset.description}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>

    {#if owner}
      <span class="chain-count mono">{owner.name} · {owner.devices.length}</span>
    {/if}
  </div>

  {#if !owner}
    <div class="chain-empty mono">{daw.t('nodes.chainEmpty')}</div>
  {:else}
    <div class="flow-scroll">
      <div class="flow-row">
        <div class="endpoint-card source" style:--ep-color={sourceInfo.color}>
          <div class="ep-head">
            <span class="ep-tag mono">{sourceInfo.badge}</span>
            <span class="ep-sub">{sourceInfo.sub}</span>
          </div>
          <div class="ep-title">{sourceInfo.title}</div>
          <span class="ep-dot right" style:background={sourceInfo.color}></span>
        </div>

        {#if owner.devices.length === 0}
          <svg class="flow-arrow" width="56" height="24" viewBox="0 0 56 24" aria-hidden="true">
            <line x1="0" y1="12" x2="48" y2="12" stroke={sourceInfo.color} stroke-width="2" stroke-dasharray="5 4" />
            <polygon points="46,7 55,12 46,17" fill={sourceInfo.color} />
          </svg>
          <div class="empty-slot-hint mono">{daw.t('nodes.chainNoDevices')}</div>
        {:else}
          {#each owner.devices as slot, idx (slot.id)}
            {@const wColor = wireColorBefore(idx)}
            <svg class="flow-arrow" width="44" height="24" viewBox="0 0 44 24" aria-hidden="true">
              <line x1="0" y1="12" x2="36" y2="12" stroke={wColor} stroke-width="2" />
              <polygon points="34,7 43,12 34,17" fill={wColor} />
            </svg>
            <ChainSlotCard
              ownerId={owner.id}
              {slot}
              index={idx}
              total={owner.devices.length}
              nodeCount={nodeCountForSlot(slot)}
              wireInColor={wColor}
              selected={selectedSlotId === slot.id}
              onSelect={() => {
                onSelectSlot(slot.id);
                onRequestFocus?.();
              }}
              onEnter={() => enterSlot(slot)}
            />
          {/each}
        {/if}

        <svg class="flow-arrow" width="44" height="24" viewBox="0 0 44 24" aria-hidden="true">
          <line x1="0" y1="12" x2="36" y2="12" stroke={SOCKET_COLORS.audio_stereo} stroke-width="2" />
          <polygon points="34,7 43,12 34,17" fill={SOCKET_COLORS.audio_stereo} />
        </svg>

        <div class="endpoint-card sink" style:--ep-color={SOCKET_COLORS.audio_stereo}>
          <span class="ep-dot left" style:background={SOCKET_COLORS.audio_stereo}></span>
          <div class="ep-head">
            <span class="ep-tag mono">OUT</span>
            <span class="ep-sub">{daw.t('nodes.channelOutput')}</span>
          </div>
          <div class="ep-title" title={sinkName}>{sinkName}</div>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .chain-canvas {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background-color: var(--paper);
    background-image:
      radial-gradient(circle, #bec6d2 1.05px, transparent 1.05px),
      linear-gradient(to right, rgba(141, 152, 168, 0.14) 1px, transparent 1px),
      linear-gradient(to bottom, rgba(141, 152, 168, 0.14) 1px, transparent 1px);
    background-size: 24px 24px, 96px 96px, 96px 96px;
    overflow: hidden;
  }

  .floating-bar { position: absolute; left: 12px; top: 10px; z-index: 25; display: flex; align-items: center; gap: 8px; }
  .preset-wrap { position: relative; }
  .mini { padding: 2px 6px; font-size: 10px; }

  .preset-menu {
    position: absolute;
    left: 0;
    top: calc(100% + 4px);
    width: 280px;
    max-height: 320px;
    overflow-y: auto;
    background: var(--sheet);
    border: 1px solid var(--line-strong);
    box-shadow: 0 12px 28px rgba(27, 31, 38, 0.16);
    padding: 5px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .preset-cat { padding: 4px 6px 2px; font-family: var(--font-mono); font-size: 9px; font-weight: 700; color: var(--muted); letter-spacing: 0.06em; }
  .preset-opt { display: flex; flex-direction: column; align-items: stretch; gap: 2px; padding: 5px 7px; text-align: left; background: transparent; border-color: transparent; white-space: normal; }
  .preset-opt:hover { background: var(--selected-tint); border-color: var(--line); }
  .preset-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .preset-name { font-family: var(--font-sans); font-weight: 600; font-size: 11px; color: var(--ink); }
  .preset-desc { font-family: var(--font-sans); font-size: 10px; color: var(--muted); }
  .chain-count { font-size: 10px; color: var(--muted); background: rgba(255, 255, 255, 0.85); border: 1px solid var(--line); padding: 2px 7px; border-radius: var(--radius-sm); }
  .chain-empty { flex: 1; display: flex; align-items: center; justify-content: center; color: var(--muted); font-size: 11px; padding: 20px; }

  .flow-scroll { flex: 1; min-height: 0; overflow: auto; display: flex; align-items: center; padding: 52px 28px 28px; }
  .flow-row { display: flex; align-items: center; margin: auto; }
  .flow-arrow { flex-shrink: 0; }

  .endpoint-card {
    position: relative;
    width: 152px;
    flex-shrink: 0;
    background: var(--surface);
    border: 1px solid var(--line-strong);
    border-top: 3px solid var(--ep-color);
    border-radius: 3px;
    padding: 9px 11px;
    box-shadow: 0 2px 6px rgba(27, 31, 38, 0.08);
  }
  .ep-head { display: flex; align-items: center; justify-content: space-between; gap: 6px; margin-bottom: 5px; }
  .ep-tag { font-size: 9px; font-weight: 700; color: var(--ep-color); letter-spacing: 0.06em; }
  .ep-sub { font-size: 9.5px; color: var(--muted); }
  .ep-title { font-size: 12px; font-weight: 700; color: var(--ink); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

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

  .empty-slot-hint {
    max-width: 240px;
    padding: 14px 16px;
    border: 1.5px dashed var(--line-strong);
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.72);
    color: var(--muted);
    font-size: 10.5px;
    text-align: center;
  }
</style>
