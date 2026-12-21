<script lang="ts">
  // 透明预设库浏览器弹窗（蓝图浅色主题）：聚合内置预设、当前工程自定义组与用户目录 .aurpreset 包。

  import { daw } from '../lib/stores/daw.svelte';
  import { presetsStore } from '../lib/stores/presets.svelte';

  type SourceTab = 'all' | 'builtin' | 'project' | 'user';
  type CategoryFilter = 'all' | 'instrument' | 'effect';

  interface PresetEntry {
    key: string;
    source: Exclude<SourceTab, 'all'>;
    name: string;
    description: string;
    isInstrument: boolean;
    nodeCount: number;
    groupCount?: number;
    author?: string;
    tags?: string[];
    hasRepeatZone?: boolean;
    hasSamples?: boolean;
    groupId?: string;
    exportable?: boolean;
    path?: string;
  }

  let query = $state('');
  let source = $state<SourceTab>('all');
  let category = $state<CategoryFilter>('all');

  const owner = $derived(daw.activeDeviceOwner);
  const ownerBadge = $derived.by(() => {
    if (!owner) return null;
    const tag =
      owner.kind === 'master'
        ? daw.t('devices.masterTag')
        : owner.kind === 'bus'
          ? daw.t('devices.busTag')
          : daw.t('devices.trackTag');
    return `[${tag}] ${owner.name}`;
  });

  const SOURCE_TABS = [
    ['all', 'presets.src.all'],
    ['builtin', 'presets.src.builtin'],
    ['project', 'presets.src.project'],
    ['user', 'presets.src.user'],
  ] as const;

  const CATEGORY_PILLS = [
    ['all', 'presets.cat.all'],
    ['instrument', 'presets.cat.instrument'],
    ['effect', 'presets.cat.effect'],
  ] as const;

  const allEntries = $derived.by<PresetEntry[]>(() => {
    const projectGroups = daw.project?.groups ?? [];
    const byId = new Map(projectGroups.map((group) => [group.id, group]));
    const items: PresetEntry[] = [];

    for (const preset of daw.bootstrap?.built_in_presets ?? []) {
      const live = byId.get(preset.group_id);
      items.push({
        key: `builtin:${preset.group_id}`,
        source: 'builtin',
        name: live?.name ?? preset.name,
        description: preset.description,
        isInstrument: live ? live.is_instrument : preset.category.toLowerCase().includes('instrument'),
        nodeCount: live?.node_count ?? preset.node_count,
        groupId: preset.group_id,
        exportable: Boolean(live),
      });
    }
    for (const group of projectGroups) {
      if (group.is_builtin) continue;
      items.push({
        key: `project:${group.id}`,
        source: 'project',
        name: group.name,
        description: group.description,
        isInstrument: group.is_instrument,
        nodeCount: group.node_count,
        groupId: group.id,
        exportable: true,
      });
    }
    for (const user of presetsStore.userPresets) {
      items.push({
        key: `user:${user.path}`,
        source: 'user',
        name: user.name,
        description: user.description,
        isInstrument: user.is_instrument,
        nodeCount: user.node_count,
        groupCount: user.group_count,
        author: user.author,
        tags: user.tags,
        hasRepeatZone: user.has_repeat_zone,
        hasSamples: user.has_samples,
        path: user.path,
      });
    }
    return items;
  });

  const filteredEntries = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return allEntries.filter((entry) => {
      if (source !== 'all' && entry.source !== source) return false;
      if (category === 'instrument' && !entry.isInstrument) return false;
      if (category === 'effect' && entry.isInstrument) return false;
      if (!q) return true;
      return (
        entry.name.toLowerCase().includes(q) ||
        entry.description.toLowerCase().includes(q) ||
        (entry.author?.toLowerCase().includes(q) ?? false) ||
        (entry.groupId?.toLowerCase().includes(q) ?? false) ||
        (entry.tags?.some((tag) => tag.toLowerCase().includes(q)) ?? false)
      );
    });
  });

  const emptyMessage = $derived.by(() => {
    if (query.trim().length > 0 || category !== 'all') return daw.t('presets.empty');
    if (source === 'project') return daw.t('presets.emptyProject');
    if (source === 'user') return daw.t('presets.emptyUser');
    return daw.t('presets.empty');
  });

  function sourceLabel(src: Exclude<SourceTab, 'all'>): string {
    return daw.t(src === 'builtin' ? 'presets.src.builtin' : src === 'project' ? 'presets.src.project' : 'presets.src.user');
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (presetsStore.modalOpen && event.key === 'Escape') {
      event.preventDefault();
      presetsStore.close();
    }
  }

  function handleBackdropPointerDown(event: PointerEvent): void {
    if (event.button === 0 && event.target === event.currentTarget) presetsStore.close();
  }

  async function handleLoad(entry: PresetEntry): Promise<void> {
    const ok =
      entry.source === 'user' && entry.path
        ? await presetsStore.importPresetFile(entry.path, true)
        : entry.groupId
          ? await presetsStore.mountExistingGroup(entry.groupId, entry.name)
          : false;
    if (ok) presetsStore.close();
  }

  async function handleImportButton(): Promise<void> {
    const hadOwner = Boolean(daw.activeDeviceOwner);
    const ok = await presetsStore.importPresetFile(undefined, true);
    if (ok && hadOwner) presetsStore.close();
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if presetsStore.modalOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onpointerdown={handleBackdropPointerDown}>
    <div class="modal-panel preset-panel" role="dialog" aria-modal="true" aria-label={daw.t('presets.title')}>
      <header class="modal-header">
        <div class="header-title-wrap">
          <h2>{daw.t('presets.title')}</h2>
          {#if owner && ownerBadge}
            <span class="badge mono" class:midi={owner.kind !== 'bus'} class:audio={owner.kind === 'bus'}>
              {ownerBadge}
            </span>
          {/if}
        </div>
        <button type="button" class="ghost" aria-label={daw.t('presets.close')} onclick={() => presetsStore.close()}>×</button>
      </header>

      <div class="modal-body">
        <div class="toolbar-row">
          <input
            type="text"
            class="search-input"
            placeholder={daw.t('presets.searchPlaceholder')}
            bind:value={query}
          />
          <button type="button" class="primary" disabled={presetsStore.busy} onclick={() => void handleImportButton()}>
            {daw.t('presets.importFile')}
          </button>
          <button type="button" disabled={presetsStore.loading} onclick={() => void presetsStore.refresh()}>
            {presetsStore.loading ? daw.t('presets.refreshing') : daw.t('presets.refresh')}
          </button>
        </div>

        <div class="filter-bar">
          <div class="seg-group" role="tablist" aria-label={daw.t('presets.title')}>
            {#each SOURCE_TABS as [id, labelKey] (id)}
              <button
                type="button"
                role="tab"
                class="seg-btn"
                class:active={source === id}
                aria-selected={source === id}
                onclick={() => (source = id)}
              >{daw.t(labelKey)}</button>
            {/each}
          </div>

          <div class="seg-group">
            {#each CATEGORY_PILLS as [id, labelKey] (id)}
              <button
                type="button"
                class="pill-btn"
                class:active={category === id}
                aria-pressed={category === id}
                onclick={() => (category = id)}
              >{daw.t(labelKey)}</button>
            {/each}
          </div>
        </div>

        {#if source === 'user'}
          <div class="dir-hint mono" title={presetsStore.presetDir ?? ''}>
            <span class="dir-label">{daw.t('presets.dirLabel')}:</span>
            <span class="dir-path">{presetsStore.presetDir ?? daw.t('presets.dirUnavailable')}</span>
          </div>
        {/if}

        {#if source === 'user' && presetsStore.loading && presetsStore.userPresets.length === 0}
          <div class="empty-box">{daw.t('presets.loading')}</div>
        {:else if filteredEntries.length === 0}
          <div class="empty-box">{emptyMessage}</div>
        {:else}
          <div class="preset-list">
            {#each filteredEntries as entry (entry.key)}
              <div class="preset-row">
                <div class="preset-info">
                  <div class="row-top">
                    <span class="badge" class:midi={entry.isInstrument} class:audio={!entry.isInstrument}>
                      {entry.isInstrument ? daw.t('presets.cat.instrument') : daw.t('presets.cat.effect')}
                    </span>
                    <strong>{entry.name}</strong>
                    <span class="badge">{sourceLabel(entry.source)}</span>
                    <span class="badge mono">{daw.t('presets.nodes', { count: entry.nodeCount })}</span>
                    {#if (entry.groupCount ?? 1) > 1}
                      <span class="badge mono">{daw.t('presets.groups', { count: entry.groupCount ?? 1 })}</span>
                    {/if}
                    {#if entry.hasRepeatZone}
                      <span class="badge ok">{daw.t('presets.badge.repeatZone')}</span>
                    {/if}
                    {#if entry.hasSamples}
                      <span class="badge audio">{daw.t('presets.badge.samples')}</span>
                    {/if}
                  </div>
                  {#if entry.description}
                    <div class="preset-desc">{entry.description}</div>
                  {/if}
                  {#if entry.author || (entry.tags && entry.tags.length > 0)}
                    <div class="row-meta mono">
                      {#if entry.author}
                        <span>{daw.t('presets.author', { author: entry.author })}</span>
                      {/if}
                      {#each entry.tags ?? [] as tag, idx (`${tag}-${idx}`)}
                        <span class="tag-chip">#{tag}</span>
                      {/each}
                    </div>
                  {/if}
                </div>

                <div class="row-actions">
                  {#if entry.groupId && entry.exportable}
                    {@const gid = entry.groupId}
                    <button
                      type="button"
                      disabled={presetsStore.busy}
                      onclick={() => void presetsStore.exportGroupPreset(gid, { defaultName: entry.name })}
                    >{daw.t('presets.export')}</button>
                  {/if}
                  <button
                    type="button"
                    class="accent-audio"
                    disabled={presetsStore.busy || !owner}
                    title={!owner ? daw.t('presets.loadNoTarget') : (ownerBadge ?? undefined)}
                    onclick={() => void handleLoad(entry)}
                  >{daw.t('presets.load')}</button>
                </div>
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <footer class="modal-footer preset-footer">
        <span class="footer-count mono">{daw.t('presets.count', { count: filteredEntries.length })}</span>
        <button type="button" onclick={() => presetsStore.close()}>{daw.t('presets.close')}</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .preset-panel { width: min(760px, 94vw); }
  .header-title-wrap { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .toolbar-row { display: flex; gap: 8px; }
  .search-input { flex: 1; min-width: 0; }
  .filter-bar { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px; }
  .seg-group { display: inline-flex; flex-wrap: wrap; gap: 4px; }
  .seg-btn { padding: 2px 9px; font-size: 10px; }
  .pill-btn { padding: 2px 8px; font-size: 10px; border-radius: 999px; }
  .dir-hint { display: flex; align-items: center; gap: 6px; padding: 5px 9px; background: var(--pane-head); border: 1px solid var(--line); font-size: 10px; color: var(--muted); min-width: 0; }
  .dir-label { flex-shrink: 0; font-weight: 600; color: var(--ink); }
  .dir-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; user-select: text; }
  .empty-box { padding: 24px 16px; text-align: center; color: var(--muted); background: var(--surface); border: 1px dashed var(--line-strong); font-family: var(--font-mono); font-size: 10px; }
  .preset-list { display: flex; flex-direction: column; gap: 7px; }
  .preset-row { padding: 9px 12px; background: var(--surface); border: 1px solid var(--line); display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .preset-info { min-width: 0; display: flex; flex-direction: column; gap: 4px; }
  .row-top, .row-meta { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; }
  .preset-desc { font-size: 11px; color: var(--muted); }
  .row-meta { font-size: 10px; color: var(--muted); }
  .tag-chip { padding: 0 5px; background: var(--sheet); border: 1px solid var(--line); font-size: 9px; color: var(--ink); }
  .row-actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
  .preset-footer { justify-content: space-between; }
  .footer-count { font-size: 10px; color: var(--muted); }
</style>
