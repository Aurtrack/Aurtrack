<script lang="ts">
  // 时间线自动化控制条与泳道左侧内联浮标：展开/折叠、添加参数通道、启用/旁通与删除。

  import type { Snippet } from 'svelte';
  import type { AutomationLaneDto, GroupSocketDto, ProjectSnapshotDto, TrackDto } from '../lib/bindings';
  import type { AutomationLaneTone } from '../lib/canvas/drawAutomation';
  import { visibleRows, type AutoLaneRowLayout, type TimelineRowLayout } from '../lib/math/timelineLayout';
  import { daw } from '../lib/stores/daw.svelte';
  import {
    automationTargetKey, createAutomationLane, deleteAutomationLane,
    listAutomatableTargetsForMasterAndBuses, listAutomatableTargetsForTrack,
    loadGroupInputs, setAutomationLaneEnabled,
  } from '../lib/stores/dawAutomation';
  import { isMidiTrack } from '../lib/stores/dawHelpers';

  interface Props {
    project: ProjectSnapshotDto | null;
    selectedTrack: TrackDto | null;
    rows: readonly TimelineRowLayout[];
    laneById: ReadonlyMap<string, AutomationLaneDto>;
    expandedTrackIds: ReadonlySet<string>;
    showExtraLanes: boolean;
    trackLaneIds: ReadonlyMap<string, readonly string[]>;
    extraLaneCount: number;
    rulerHeight: number;
    scrollY: number;
    viewportH: number;
    onToggleSelectedTrack: () => void;
    onToggleAllTracks: () => void;
    onToggleExtraLanes: () => void;
    onLaneAdded: (ownerTrackId: string | null) => void;
    children: Snippet;
  }

  let {
    project, selectedTrack, rows, laneById, expandedTrackIds, showExtraLanes,
    trackLaneIds, extraLaneCount, rulerHeight, scrollY, viewportH,
    onToggleSelectedTrack, onToggleAllTracks, onToggleExtraLanes, onLaneAdded, children,
  }: Props = $props();

  let groupInputs = $state<Map<string, readonly GroupSocketDto[]>>(new Map());
  let loadSeq = 0;

  const mountedGroupKey = $derived.by(() => {
    const ids = new Set<string>();
    for (const dev of selectedTrack?.devices ?? []) {
      if (dev.kind === 'node_group' && dev.group_id) ids.add(dev.group_id);
    }
    for (const bus of project?.buses ?? []) {
      for (const dev of bus.devices) {
        if (dev.kind === 'node_group' && dev.group_id) ids.add(dev.group_id);
      }
    }
    return [...ids].sort().join('|');
  });
  const mountedGroupIds = $derived(mountedGroupKey ? mountedGroupKey.split('|') : []);

  function refreshGroupInputs(ids: readonly string[]): void {
    const seq = ++loadSeq;
    if (ids.length === 0) { groupInputs = new Map(); return; }
    void loadGroupInputs(ids).then((map) => { if (seq === loadSeq) groupInputs = map; });
  }

  $effect(() => {
    const ids = mountedGroupKey ? mountedGroupKey.split('|') : [];
    void (daw.bootstrap?.revision ?? 0);
    if (ids.length === 0) { groupInputs = new Map(); return; }
    const timer = setTimeout(() => refreshGroupInputs(ids), 150);
    return () => clearTimeout(timer);
  });

  const existingKeys = $derived(new Set((project?.automation ?? []).map((l) => automationTargetKey(l.target))));
  const trackOptions = $derived(project && selectedTrack ? listAutomatableTargetsForTrack(project, selectedTrack, groupInputs) : []);
  const masterBusOptions = $derived(project ? listAutomatableTargetsForMasterAndBuses(project, groupInputs) : []);
  const selectedLaneCount = $derived(selectedTrack ? (trackLaneIds.get(selectedTrack.id)?.length ?? 0) : 0);
  const selectedExpanded = $derived(Boolean(selectedTrack && expandedTrackIds.has(selectedTrack.id)));
  const tracksWithLanes = $derived([...trackLaneIds.keys()]);
  const allExpanded = $derived(tracksWithLanes.length > 0 && tracksWithLanes.every((id) => expandedTrackIds.has(id)));
  const totalLanes = $derived(project?.automation.length ?? 0);

  const visibleAutoChips = $derived.by(() => {
    const out: Array<{ row: AutoLaneRowLayout; lane: AutomationLaneDto; tone: AutomationLaneTone }> = [];
    const vis = visibleRows(rows, scrollY, Math.max(0, viewportH - rulerHeight));
    for (const row of vis) {
      if (row.kind !== 'automation') continue;
      const lane = laneById.get(row.laneId);
      if (!lane) continue;
      const owner = row.trackId ? project?.tracks.find((t) => t.id === row.trackId) : null;
      const tone: AutomationLaneTone = row.trackId ? (isMidiTrack(owner) ? 'midi' : 'audio') : row.busId ? 'bus' : 'master';
      out.push({ row, lane, tone });
    }
    return out;
  });

  async function handleAddChange(event: Event): Promise<void> {
    const select = event.currentTarget as HTMLSelectElement;
    const key = select.value;
    select.value = '';
    if (!key) return;
    const inTrack = trackOptions.find((item) => item.key === key);
    const chosen = inTrack ?? masterBusOptions.find((item) => item.key === key);
    if (!chosen) return;
    if (existingKeys.has(chosen.key)) {
      onLaneAdded(inTrack && selectedTrack ? selectedTrack.id : null);
      return;
    }
    const res = await createAutomationLane(chosen.target, [{ tick: 0, value: chosen.defaultValue }]);
    if (res) onLaneAdded(inTrack && selectedTrack ? selectedTrack.id : null);
  }
</script>

<div class="auto-toolbar">
  <button
    type="button"
    class="auto-btn"
    class:active={selectedExpanded}
    disabled={!selectedTrack}
    title={daw.t('automation.toggleTitle')}
    onclick={onToggleSelectedTrack}
  >
    {daw.t('automation.toggle')}{#if selectedLaneCount > 0}<span class="cnt">{selectedLaneCount}</span>{/if}
  </button>
  {#if tracksWithLanes.length > 0}
    <button
      type="button"
      class="auto-btn"
      class:active={allExpanded}
      title={daw.t('automation.allTitle')}
      onclick={onToggleAllTracks}
    >
      {daw.t('automation.all')}
    </button>
  {/if}
  {#if extraLaneCount > 0}
    <button
      type="button"
      class="auto-btn"
      class:active={showExtraLanes}
      title={daw.t('automation.extraToggleTitle')}
      onclick={onToggleExtraLanes}
    >
      {daw.t('automation.extraToggle')}<span class="cnt">{extraLaneCount}</span>
    </button>
  {/if}
  <select
    class="auto-select"
    disabled={!project}
    title={daw.t('automation.addTitle')}
    onpointerdown={() => refreshGroupInputs(mountedGroupIds)}
    onfocus={() => refreshGroupInputs(mountedGroupIds)}
    onchange={handleAddChange}
  >
    <option value="">{daw.t('automation.addPlaceholder')}</option>
    {#if selectedTrack && trackOptions.length > 0}
      <optgroup label={daw.t('automation.groupTrack', { name: selectedTrack.name })}>
        {#each trackOptions as opt (opt.key)}
          <option value={opt.key} disabled={existingKeys.has(opt.key)}>
            {existingKeys.has(opt.key) ? daw.t('automation.existsTag', { label: opt.label }) : opt.label}
          </option>
        {/each}
      </optgroup>
    {/if}
    {#if masterBusOptions.length > 0}
      <optgroup label={daw.t('automation.groupMaster')}>
        {#each masterBusOptions as opt (opt.key)}
          <option value={opt.key} disabled={existingKeys.has(opt.key)}>
            {existingKeys.has(opt.key) ? daw.t('automation.existsTag', { label: opt.label }) : opt.label}
          </option>
        {/each}
      </optgroup>
    {/if}
  </select>
  <span class="auto-spacer"></span>
  {#if totalLanes > 0}
    <span class="auto-meta mono">{daw.t('automation.lanesCount', { count: totalLanes })}</span>
  {/if}
</div>

<div class="auto-stage">
  {@render children()}
  <div class="auto-overlay" style:top={`${rulerHeight}px`}>
    {#each visibleAutoChips as { row, lane, tone } (row.laneId)}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class={`auto-chip tone-${tone}`}
        class:bypassed={!lane.enabled}
        style:transform={`translateY(${Math.round(row.top - scrollY + 3)}px)`}
        onpointerdown={(e) => e.stopPropagation()}
        ondblclick={(e) => e.stopPropagation()}
        oncontextmenu={(e) => e.stopPropagation()}
      >
        <span class="chip-label" title={lane.label}>{lane.label}</span>
        <button
          type="button"
          class="chip-btn mono"
          class:on={lane.enabled}
          title={daw.t('automation.toggleEnabled')}
          onclick={() => void setAutomationLaneEnabled(lane.id, !lane.enabled)}
        >
          {lane.enabled ? daw.t('automation.enabled') : daw.t('automation.bypassed')}
        </button>
        <button type="button" class="chip-btn chip-del mono" title={daw.t('automation.deleteLane')} onclick={() => void deleteAutomationLane(lane.id)}>×</button>
      </div>
    {/each}
  </div>
</div>

<style>
  .auto-toolbar {
    display: flex; align-items: center; gap: 5px; height: 24px; padding: 0 10px;
    background: var(--pane-head); border-bottom: 1px solid var(--line); flex-shrink: 0;
  }
  .auto-btn { height: 18px; padding: 0 6px; font-size: 9px; letter-spacing: 0.03em; gap: 4px; }
  .cnt { font-size: 8px; opacity: 0.82; }
  .auto-select { height: 18px; max-width: 176px; padding: 0 4px; font-size: 9px; }
  .auto-spacer { flex: 1; }
  .auto-meta { font-size: 9px; color: var(--muted); white-space: nowrap; }
  .auto-stage { position: relative; flex: 1; min-height: 0; display: flex; flex-direction: column; overflow: hidden; }
  .auto-overlay { position: absolute; left: 0; right: 0; bottom: 0; pointer-events: none; overflow: hidden; z-index: 4; }
  .auto-chip {
    position: absolute; top: 0; left: 6px; display: inline-flex; align-items: center; gap: 3px;
    height: 17px; max-width: 210px; padding: 0 3px 0 5px; pointer-events: auto;
    background: rgba(255, 255, 255, 0.92); border: 1px solid var(--line);
    border-left: 2px solid var(--blue); border-radius: 1px; font-size: 9px;
  }
  .auto-chip.tone-audio { border-left-color: var(--audio-accent); }
  .auto-chip.tone-bus { border-left-color: #475569; }
  .auto-chip.tone-master { border-left-color: var(--blue-dark); }
  .auto-chip.bypassed { background: rgba(242, 242, 238, 0.88); border-left-color: #94a3b8; color: var(--muted); }
  .chip-label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 600; max-width: 128px; }
  .chip-btn { height: 13px; padding: 0 3px; font-size: 8px; line-height: 1; border-radius: 1px; }
  .chip-btn.on { background: var(--blue-tint); border-color: var(--blue); color: var(--blue-dark); font-weight: 700; }
  .auto-chip.tone-audio .chip-btn.on { background: var(--audio-tint); border-color: var(--audio-accent); color: var(--audio-accent); }
  .chip-del:hover:not(:disabled) { background: var(--danger); border-color: var(--danger); color: #ffffff; }
</style>
