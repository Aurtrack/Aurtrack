<script lang="ts">
  // M9.4 瑞士制图蓝图风格交互式快捷键速查弹窗（?）：6 大分类、实时模糊检索与立体键帽展示。

  import { tick } from 'svelte';
  import type { I18nKey } from '../lib/i18n';
  import { daw } from '../lib/stores/daw.svelte';
  import { fuzzyMatch } from '../lib/stores/dawM6';
  import { shortcutHelp } from '../lib/stores/shortcutHelp.svelte';

  interface ShortcutEntry {
    readonly keys: string;
    readonly labelKey: I18nKey;
  }

  interface ShortcutSection {
    readonly id: string;
    readonly titleKey: I18nKey;
    readonly items: readonly ShortcutEntry[];
  }

  const SECTIONS: readonly ShortcutSection[] = [
    {
      id: 'transport',
      titleKey: 'shortcuts.cat.transport',
      items: [
        { keys: 'Space', labelKey: 'shortcuts.act.playStop' },
        { keys: 'L', labelKey: 'shortcuts.act.toggleLoop' },
        { keys: 'R', labelKey: 'shortcuts.act.record' },
      ],
    },
    {
      id: 'timeline',
      titleKey: 'shortcuts.cat.timeline',
      items: [
        { keys: 'S', labelKey: 'shortcuts.act.splitClip' },
        { keys: 'Ctrl+D', labelKey: 'shortcuts.act.duplicateClip' },
        { keys: '0', labelKey: 'shortcuts.act.muteClip' },
        { keys: 'M', labelKey: 'shortcuts.act.addMarker' },
        { keys: 'Del', labelKey: 'shortcuts.act.deleteSelection' },
        { keys: 'Alt + Drag', labelKey: 'shortcuts.act.freeScrub' },
      ],
    },
    {
      id: 'piano',
      titleKey: 'shortcuts.cat.piano',
      items: [
        { keys: 'Z–M / Q–P', labelKey: 'shortcuts.act.qwertyPlay' },
        { keys: '[ / ]', labelKey: 'shortcuts.act.octaveShift' },
        { keys: 'Ctrl+C', labelKey: 'shortcuts.act.pianoCopy' },
        { keys: 'Ctrl+V', labelKey: 'shortcuts.act.pianoPaste' },
        { keys: 'Ctrl+D', labelKey: 'shortcuts.act.pianoDup' },
        { keys: 'Ctrl+A', labelKey: 'shortcuts.act.pianoSelectAll' },
      ],
    },
    {
      id: 'nodes',
      titleKey: 'shortcuts.cat.nodes',
      items: [
        { keys: 'Shift+A', labelKey: 'shortcuts.act.nodeAdd' },
        { keys: 'M', labelKey: 'shortcuts.act.nodeMute' },
        { keys: 'Shift+D', labelKey: 'shortcuts.act.nodeDup' },
        { keys: 'Ctrl+G', labelKey: 'shortcuts.act.nodeWrap' },
        { keys: 'Ctrl+Alt+G', labelKey: 'shortcuts.act.nodeUnwrap' },
        { keys: 'Tab', labelKey: 'shortcuts.act.nodeEnterExit' },
        { keys: 'Home / F', labelKey: 'shortcuts.act.nodeFit' },
        { keys: 'N', labelKey: 'shortcuts.act.nodeInspector' },
      ],
    },
    {
      id: 'mixer',
      titleKey: 'shortcuts.cat.mixer',
      items: [
        { keys: 'M', labelKey: 'shortcuts.act.trackMute' },
        { keys: 'S', labelKey: 'shortcuts.act.trackSolo' },
        { keys: 'R', labelKey: 'shortcuts.act.trackArm' },
        { keys: 'Double-Click', labelKey: 'shortcuts.act.mixerReset' },
      ],
    },
    {
      id: 'global',
      titleKey: 'shortcuts.cat.global',
      items: [
        { keys: 'Ctrl+K', labelKey: 'shortcuts.act.palette' },
        { keys: 'Ctrl+N', labelKey: 'menu.newFromTemplate' },
        { keys: '?', labelKey: 'shortcuts.act.shortcutsHelp' },
        { keys: 'Ctrl+S', labelKey: 'shortcuts.act.save' },
        { keys: 'Ctrl+Z', labelKey: 'shortcuts.act.undo' },
        { keys: 'Ctrl+Shift+Z', labelKey: 'shortcuts.act.redo' },
      ],
    },
  ];

  let query = $state('');
  let searchInput = $state<HTMLInputElement | null>(null);
  let prevOpen = false;

  const filteredSections = $derived.by(() =>
    SECTIONS.map((sec) => {
      const catTitle = daw.t(sec.titleKey);
      const items = sec.items.filter((item) =>
        fuzzyMatch(query, `${catTitle} ${item.keys} ${daw.t(item.labelKey)}`),
      );
      return { ...sec, title: catTitle, items };
    }).filter((sec) => sec.items.length > 0),
  );

  $effect(() => {
    const open = shortcutHelp.open;
    if (open && !prevOpen) {
      query = '';
      void tick().then(() => {
        searchInput?.focus();
        searchInput?.select();
      });
    }
    prevOpen = open;
  });

  function parseKeyGroups(keys: string): string[][] {
    return keys
      .split(' / ')
      .map((alt) => alt.split('+').map((part) => part.trim()).filter(Boolean));
  }

  function handleClose(): void {
    shortcutHelp.closeModal();
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (!shortcutHelp.open) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      handleClose();
    }
  }

  function handleBackdropPointerDown(event: PointerEvent): void {
    if (event.button === 0 && event.target === event.currentTarget) {
      handleClose();
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if shortcutHelp.open}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onpointerdown={handleBackdropPointerDown}>
    <div class="modal-panel shortcuts-panel" role="dialog" aria-modal="true" aria-label={daw.t('shortcuts.title')}>
      <header class="modal-header shortcuts-header">
        <div class="header-copy">
          <h2>{daw.t('shortcuts.title')}</h2>
          <p class="modal-subtitle">{daw.t('shortcuts.subtitle')}</p>
        </div>
        <button type="button" class="ghost" aria-label={daw.t('shortcuts.close')} onclick={handleClose}>×</button>
      </header>

      <div class="modal-body shortcuts-body">
        <input
          bind:this={searchInput}
          type="text"
          class="search-input mono"
          placeholder={daw.t('shortcuts.searchPlaceholder')}
          bind:value={query}
        />

        {#if filteredSections.length === 0}
          <div class="empty-box mono">{daw.t('shortcuts.empty')}</div>
        {:else}
          <div class="shortcuts-grid">
            {#each filteredSections as sec (sec.id)}
              <section class="shortcut-section">
                <div class="cat-head mono">
                  <span>{sec.title}</span>
                  <span class="cat-count">{sec.items.length}</span>
                </div>
                <div class="cat-list">
                  {#each sec.items as item (`${sec.id}:${item.labelKey}`)}
                    <div class="shortcut-row">
                      <span class="act-desc">{daw.t(item.labelKey)}</span>
                      <span class="kbd-combo mono">
                        {#each parseKeyGroups(item.keys) as chord, gIdx}
                          {#if gIdx > 0}<span class="kbd-op">/</span>{/if}
                          {#each chord as cap, cIdx}
                            {#if cIdx > 0}<span class="kbd-op">+</span>{/if}
                            <kbd class="keycap">{cap}</kbd>
                          {/each}
                        {/each}
                      </span>
                    </div>
                  {/each}
                </div>
              </section>
            {/each}
          </div>
        {/if}
      </div>

      <footer class="modal-footer">
        <button type="button" onclick={handleClose}>{daw.t('shortcuts.close')}</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .shortcuts-panel { width: min(760px, 94vw); max-height: 84vh; }
  .shortcuts-header { align-items: flex-start; gap: 12px; }
  .header-copy { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .modal-subtitle { margin: 0; font-size: 11px; color: var(--muted); }
  .shortcuts-body { gap: 10px; }
  .search-input { width: 100%; padding: 6px 9px; font-size: 12px; }
  .empty-box { padding: 24px 16px; text-align: center; color: var(--muted); background: var(--surface); border: 1px dashed var(--line-strong); font-size: 10px; }
  .shortcuts-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; align-items: start; }
  .shortcut-section { background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius-sm); overflow: hidden; }
  .cat-head { display: flex; align-items: center; justify-content: space-between; padding: 5px 9px; background: var(--pane-head); border-bottom: 1px solid var(--line); font-size: 10px; font-weight: 700; letter-spacing: 0.06em; color: var(--blue-dark); }
  .cat-count { font-size: 9px; color: var(--muted); }
  .cat-list { display: flex; flex-direction: column; }
  .shortcut-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 5px 9px; border-bottom: 1px solid rgba(184, 192, 203, 0.45); }
  .shortcut-row:last-child { border-bottom: 0; }
  .act-desc { font-size: 11px; color: var(--ink); line-height: 1.35; }
  .kbd-combo { display: inline-flex; align-items: center; gap: 3px; flex-shrink: 0; }
  .kbd-op { font-size: 9px; color: var(--muted); }
  .keycap { display: inline-flex; align-items: center; justify-content: center; min-width: 18px; padding: 1px 5px; font-family: var(--font-mono); font-size: 9px; font-weight: 700; color: var(--ink); background: var(--sheet); border: 1px solid var(--line-strong); border-bottom-width: 2px; border-radius: var(--radius-sm); line-height: 1.3; }
  @media (max-width: 640px) { .shortcuts-grid { grid-template-columns: 1fr; } }
</style>
