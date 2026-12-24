<script lang="ts">
  // M6.3 命令面板与扩展启动器弹窗（Ctrl+K）：聚合 DAW 快捷动作与扩展动作，支持多词模糊搜索与参数表单无缝切换。

  import { tick } from 'svelte';
  import type {
    ExtensionActionSummary,
    ExtensionPermission,
    ExtensionSource,
    ExtensionSummary,
  } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { daw } from '../lib/stores/daw.svelte';
  import { fuzzyMatch } from '../lib/stores/dawM6';
  import { duplicateClip, duplicateTrack, setProjectAutoCrossfade } from '../lib/stores/dawM9';
  import { exportMidiFile, importMidiFile } from '../lib/stores/dawMidiFreeze';
  import { extensionsStore } from '../lib/stores/extensions.svelte';
  import { presetsStore } from '../lib/stores/presets.svelte';
  import { shortcutHelp } from '../lib/stores/shortcutHelp.svelte';
  import { templatePicker } from '../lib/stores/templatePicker.svelte';
  import ExtensionParamForm from './ExtensionParamForm.svelte';

  interface QuickActionItem {
    id: string;
    labelKey: I18nKey;
    keywords: string;
    shortcut?: string;
    run: () => void;
  }

  interface ExtActionEntry {
    key: string;
    extension: ExtensionSummary;
    action: ExtensionActionSummary;
  }

  const QUICK_ACTIONS: readonly QuickActionItem[] = [
    { id: 'new-from-template', labelKey: 'menu.newFromTemplate', keywords: 'template new project 模板 新建 工程', shortcut: 'Ctrl+N', run: () => templatePicker.openModal() },
    { id: 'shortcuts-help', labelKey: 'menu.shortcuts', keywords: 'shortcuts keyboard help keymap 快捷键 速查 帮助', shortcut: '?', run: () => shortcutHelp.openModal() },
    { id: 'toggle-auto-crossfade', labelKey: 'menu.autoCrossfade', keywords: 'auto crossfade xfade overlap audio fade 自动 交叉 淡变', run: () => { if (daw.project) void setProjectAutoCrossfade(!daw.project.auto_crossfade); } },
    { id: 'duplicate-track', labelKey: 'track.duplicate', keywords: 'duplicate clone copy track 复制 轨道', run: () => { if (daw.selectedTrack) void duplicateTrack(daw.selectedTrack.id, true); } },
    { id: 'duplicate-clip', labelKey: 'clip.m9.duplicate', keywords: 'duplicate clone copy clip region 复制 片段', shortcut: 'Ctrl+D', run: () => { const ctx = daw.selectedClipContext; if (ctx) void duplicateClip(ctx.track.id, ctx.clip.id); } },
    { id: 'new-midi', labelKey: 'palette.action.newMidiTrack', keywords: 'midi track create new 音轨 轨道', run: () => void daw.createTrack('midi') },
    { id: 'new-audio', labelKey: 'palette.action.newAudioTrack', keywords: 'audio track create new 音频 轨道', run: () => void daw.createTrack('audio') },
    { id: 'new-bus', labelKey: 'palette.action.newBus', keywords: 'bus mix aux create 总线 混音', run: () => void daw.createBus() },
    { id: 'select-master', labelKey: 'palette.action.selectMaster', keywords: 'master bus device chain 主总线 设备', run: () => daw.selectMaster() },
    { id: 'render-wav', labelKey: 'palette.action.renderWav', keywords: 'render export wav stems lufs 渲染 导出 分轨', run: () => { daw.renderModalOpen = true; } },
    { id: 'open-presets', labelKey: 'palette.action.openPresets', keywords: 'preset library aurpreset 预设 透明', run: () => presetsStore.open() },
    { id: 'open-plugins', labelKey: 'palette.action.openPlugins', keywords: 'clap plugin scan vst 插件', run: () => { daw.pluginModalOpen = true; } },
    { id: 'import-audio', labelKey: 'palette.action.importAudio', keywords: 'import audio media wav flac mp3 导入 音频', run: () => void daw.importAudioFile() },
    { id: 'import-midi', labelKey: 'palette.action.importMidi', keywords: 'import midi smf mid 导入', run: () => void importMidiFile() },
    { id: 'export-midi', labelKey: 'palette.action.exportMidi', keywords: 'export midi smf mid 导出', run: () => void exportMidiFile() },
    { id: 'save-project', labelKey: 'palette.action.saveProject', keywords: 'save project 保存 工程', shortcut: 'Ctrl+S', run: () => void daw.saveProject(false) },
    { id: 'undo', labelKey: 'palette.action.undo', keywords: 'undo history 撤销', shortcut: 'Ctrl+Z', run: () => void daw.undo() },
    { id: 'redo', labelKey: 'palette.action.redo', keywords: 'redo history 重做', shortcut: 'Ctrl+Y', run: () => void daw.redo() },
    { id: 'toggle-loop', labelKey: 'palette.action.toggleLoop', keywords: 'loop cycle playback 循环', shortcut: 'L', run: () => void daw.toggleLoop() },
    { id: 'toggle-locale', labelKey: 'palette.action.toggleLocale', keywords: 'language locale zh en 语言 切换', run: () => daw.toggleLocale() },
  ];

  let query = $state('');
  let activeIndex = $state(0);
  let selectedExt = $state<ExtActionEntry | null>(null);
  let searchInput = $state<HTMLInputElement | null>(null);
  let listContainer = $state<HTMLDivElement | null>(null);
  let prevOpen = false;

  const filteredActions = $derived.by(() =>
    QUICK_ACTIONS.filter((item) =>
      fuzzyMatch(query, `${daw.t(item.labelKey)} ${item.keywords} ${item.shortcut ?? ''}`),
    ),
  );

  const filteredExtActions = $derived.by<ExtActionEntry[]>(() => {
    const out: ExtActionEntry[] = [];
    for (const extension of extensionsStore.items) {
      for (const action of extension.actions) {
        const text = `${action.label} ${action.description} ${action.id} ${extension.name} ${extension.id} ${extension.description} ${extension.author}`;
        if (fuzzyMatch(query, text)) {
          out.push({ key: `${extension.id}:${action.id}`, extension, action });
        }
      }
    }
    return out;
  });

  const totalItems = $derived(filteredActions.length + filteredExtActions.length);

  $effect(() => {
    const open = extensionsStore.paletteOpen;
    if (open && !prevOpen) {
      shortcutHelp.closeModal();
      query = '';
      activeIndex = 0;
      selectedExt = null;
      void focusSearch();
    } else if (!open && prevOpen) {
      selectedExt = null;
    }
    prevOpen = open;
  });

  $effect(() => {
    void query;
    activeIndex = 0;
  });

  $effect(() => {
    if (totalItems === 0) {
      activeIndex = 0;
    } else if (activeIndex >= totalItems) {
      activeIndex = totalItems - 1;
    }
  });

  async function focusSearch(): Promise<void> {
    await tick();
    searchInput?.focus();
    searchInput?.select();
  }

  function scrollActiveIntoView(): void {
    void tick().then(() => {
      const el = listContainer?.querySelector(`[data-palette-idx="${activeIndex}"]`);
      el?.scrollIntoView({ block: 'nearest' });
    });
  }

  function closePalette(): void {
    if (extensionsStore.running) return;
    selectedExt = null;
    extensionsStore.closePalette();
  }

  function triggerQuickAction(item: QuickActionItem): void {
    extensionsStore.closePalette();
    item.run();
  }

  async function triggerExtAction(entry: ExtActionEntry): Promise<void> {
    if (extensionsStore.running) return;
    if (entry.action.params.length > 0) {
      selectedExt = entry;
      return;
    }
    const res = await extensionsStore.runAction(entry.extension.id, entry.action.id, {});
    if (res) {
      extensionsStore.closePalette();
    }
  }

  async function handleFormSubmit(params: Record<string, unknown>): Promise<void> {
    const target = selectedExt;
    if (!target) return;
    const res = await extensionsStore.runAction(target.extension.id, target.action.id, params);
    if (res) {
      selectedExt = null;
      extensionsStore.closePalette();
    }
  }

  function handleBackToList(): void {
    selectedExt = null;
    void focusSearch();
  }

  function activateByFlatIndex(index: number): void {
    if (index < 0 || index >= totalItems) return;
    if (index < filteredActions.length) {
      triggerQuickAction(filteredActions[index]);
      return;
    }
    const extEntry = filteredExtActions[index - filteredActions.length];
    if (extEntry) {
      void triggerExtAction(extEntry);
    }
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (!extensionsStore.paletteOpen) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      if (extensionsStore.running) return;
      if (selectedExt) {
        handleBackToList();
      } else {
        closePalette();
      }
      return;
    }
    if (selectedExt) return;
    if (event.key === 'ArrowDown' && totalItems > 0) {
      event.preventDefault();
      activeIndex = (activeIndex + 1) % totalItems;
      scrollActiveIntoView();
    } else if (event.key === 'ArrowUp' && totalItems > 0) {
      event.preventDefault();
      activeIndex = (activeIndex - 1 + totalItems) % totalItems;
      scrollActiveIntoView();
    } else if (event.key === 'Enter' && totalItems > 0) {
      event.preventDefault();
      activateByFlatIndex(activeIndex);
    }
  }

  function handleBackdropPointerDown(event: PointerEvent): void {
    if (event.button === 0 && event.target === event.currentTarget) {
      closePalette();
    }
  }

  function sourceKey(source: ExtensionSource): I18nKey {
    if (source === 'user') return 'palette.source.user';
    if (source === 'project') return 'palette.source.project';
    return 'palette.source.builtin';
  }

  function permKey(perm: ExtensionPermission): I18nKey {
    if (perm === 'read_only') return 'palette.perm.read_only';
    if (perm === 'render_export') return 'palette.perm.render_export';
    return 'palette.perm.edit_document';
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if extensionsStore.paletteOpen}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop palette-backdrop" onpointerdown={handleBackdropPointerDown}>
    <div class="modal-panel palette-panel" role="dialog" aria-modal="true" aria-label={daw.t('palette.title')}>
      <header class="modal-header">
        <h2>{daw.t('palette.title')}</h2>
        <button type="button" class="ghost" disabled={extensionsStore.running} onclick={closePalette}>×</button>
      </header>

      <div class="modal-body palette-body">
        {#if selectedExt}
          <ExtensionParamForm
            extension={selectedExt.extension}
            action={selectedExt.action}
            running={extensionsStore.running}
            onBack={handleBackToList}
            onSubmit={(params) => void handleFormSubmit(params)}
          />
        {:else}
          <div class="search-bar">
            <input
              bind:this={searchInput}
              type="text"
              class="search-input mono"
              placeholder={daw.t('palette.placeholder')}
              bind:value={query}
            />
            <button
              type="button"
              class="refresh-btn"
              disabled={extensionsStore.loading}
              onclick={() => void extensionsStore.refresh()}
            >
              {extensionsStore.loading ? daw.t('palette.loading') : daw.t('palette.refresh')}
            </button>
          </div>

          <div class="results-scroll" bind:this={listContainer} role="listbox" aria-label={daw.t('palette.title')}>
            {#if filteredActions.length > 0}
              <div class="section-label mono">{daw.t('palette.sectionActions')}</div>
              {#each filteredActions as item, idx (item.id)}
                <button
                  type="button"
                  role="option"
                  aria-selected={activeIndex === idx}
                  data-palette-idx={idx}
                  class="palette-item"
                  class:selected={activeIndex === idx}
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => triggerQuickAction(item)}
                >
                  <span class="item-title">{daw.t(item.labelKey)}</span>
                  {#if item.shortcut}
                    <span class="kbd-tag mono">{item.shortcut}</span>
                  {/if}
                </button>
              {/each}
            {/if}

            {#if extensionsStore.loading || filteredExtActions.length > 0 || query.trim().length === 0}
              <div class="section-label ext-label mono">
                <span>{daw.t('palette.sectionExtensions')}</span>
                <span class="muted">{filteredExtActions.length}</span>
              </div>
            {/if}

            {#if extensionsStore.loading && extensionsStore.items.length === 0}
              <div class="empty-box mono">{daw.t('palette.loading')}</div>
            {:else if filteredExtActions.length > 0}
              {#each filteredExtActions as entry, eIdx (entry.key)}
                {@const flatIdx = filteredActions.length + eIdx}
                <button
                  type="button"
                  role="option"
                  aria-selected={activeIndex === flatIdx}
                  data-palette-idx={flatIdx}
                  class="palette-item ext-item"
                  class:selected={activeIndex === flatIdx}
                  disabled={extensionsStore.running}
                  onmouseenter={() => (activeIndex = flatIdx)}
                  onclick={() => void triggerExtAction(entry)}
                >
                  <div class="ext-left">
                    <div class="ext-top">
                      <span class="item-title">{entry.action.label}</span>
                      <span class="ext-origin mono">{entry.extension.name}</span>
                    </div>
                    {#if entry.action.description}
                      <span class="ext-desc">{entry.action.description}</span>
                    {/if}
                  </div>
                  <div class="ext-badges">
                    <span class="badge">{daw.t(sourceKey(entry.extension.source))}</span>
                    <span
                      class="badge"
                      class:ok={entry.extension.permissions === 'read_only'}
                      class:midi={entry.extension.permissions === 'edit_document'}
                      class:audio={entry.extension.permissions === 'render_export'}
                    >
                      {daw.t(permKey(entry.extension.permissions))}
                    </span>
                    {#if entry.action.params.length > 0}
                      <span class="badge mono">{daw.t('plugins.params', { count: entry.action.params.length })}</span>
                    {/if}
                  </div>
                </button>
              {/each}
            {:else if filteredActions.length === 0}
              <div class="empty-box mono">{daw.t('palette.empty')}</div>
            {/if}
          </div>
        {/if}
      </div>

      <footer class="modal-footer palette-footer">
        <span class="hint-text mono">{daw.t('palette.hint')}</span>
      </footer>
    </div>
  </div>
{/if}

<style>
  .palette-backdrop { align-items: flex-start; padding-top: 9vh; }
  .palette-panel { width: min(640px, 94vw); max-height: 78vh; }
  .palette-body { gap: 10px; }
  .search-bar { display: flex; gap: 8px; }
  .search-input { flex: 1; min-width: 0; padding: 6px 9px; font-size: 12px; }
  .refresh-btn { flex-shrink: 0; font-size: 10px; }
  .results-scroll { display: flex; flex-direction: column; gap: 3px; max-height: 48vh; overflow-y: auto; padding-right: 2px; }
  .section-label { display: flex; align-items: center; justify-content: space-between; font-size: 9px; font-weight: 700; letter-spacing: 0.08em; color: var(--muted); padding: 4px 4px 2px; }
  .ext-label { margin-top: 6px; border-top: 1px solid var(--line); padding-top: 8px; }
  .muted { color: var(--muted); }
  .palette-item { width: 100%; justify-content: space-between; text-align: left; padding: 6px 10px; background: var(--surface); border: 1px solid var(--line); font-family: var(--font-sans); gap: 10px; }
  .palette-item:hover:not(:disabled), .palette-item.selected { background: var(--selected-tint); border-color: var(--blue); color: var(--blue-dark); }
  .item-title { font-size: 12px; font-weight: 600; color: inherit; }
  .kbd-tag { padding: 1px 5px; font-size: 9px; color: var(--muted); background: var(--sheet); border: 1px solid var(--line); }
  .ext-item { align-items: center; }
  .ext-left { display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1; }
  .ext-top { display: flex; align-items: baseline; gap: 7px; flex-wrap: wrap; }
  .ext-origin { font-size: 10px; color: var(--muted); }
  .ext-desc { font-size: 10px; color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ext-badges { display: inline-flex; align-items: center; gap: 4px; flex-shrink: 0; flex-wrap: wrap; }
  .empty-box { padding: 18px 12px; text-align: center; color: var(--muted); background: var(--surface); border: 1px dashed var(--line-strong); font-size: 10px; }
  .palette-footer { justify-content: flex-start; padding: 7px 14px; }
  .hint-text { font-size: 10px; color: var(--muted); }
</style>
