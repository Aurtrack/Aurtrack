<script lang="ts">
  // 瑞士制图蓝图顶部菜单栏：文件 / 编辑 / 渲染 / 视图 / 帮助，完整接入 v1 全部工程、插件、渲染与布局指令。

  import type { I18nKey, Locale } from '../lib/i18n';
  import { isEditableElement } from '../lib/math/keyboardPiano';
  import { daw } from '../lib/stores/daw.svelte';
  import { setProjectAutoCrossfade } from '../lib/stores/dawM9';
  import { exportMidiFile, importMidiFile } from '../lib/stores/dawMidiFreeze';
  import { extensionsStore } from '../lib/stores/extensions.svelte';
  import { layout } from '../lib/stores/layout.svelte';
  import { presetsStore } from '../lib/stores/presets.svelte';
  import { shortcutHelp } from '../lib/stores/shortcutHelp.svelte';
  import { templatePicker } from '../lib/stores/templatePicker.svelte';

  type MenuId = 'file' | 'edit' | 'render' | 'view' | 'help';

  const MENUS: readonly { id: MenuId; labelKey: I18nKey }[] = [
    { id: 'file', labelKey: 'menu.file' },
    { id: 'edit', labelKey: 'menu.edit' },
    { id: 'render', labelKey: 'menu.render' },
    { id: 'view', labelKey: 'menu.view' },
    { id: 'help', labelKey: 'menu.help' },
  ];

  let openMenu = $state<MenuId | null>(null);
  const history = $derived(daw.bootstrap?.history ?? null);
  const canDelete = $derived(Boolean(daw.selectedClipContext));

  $effect(() => {
    if (!openMenu) return;
    const onOutside = (event: PointerEvent): void => {
      const target = event.target as Element | null;
      if (!target?.closest('.top-menu')) openMenu = null;
    };
    const onEscape = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') openMenu = null;
    };
    window.addEventListener('pointerdown', onOutside);
    window.addEventListener('keydown', onEscape);
    return () => {
      window.removeEventListener('pointerdown', onOutside);
      window.removeEventListener('keydown', onEscape);
    };
  });

  function toggle(id: MenuId): void {
    openMenu = openMenu === id ? null : id;
  }

  function hover(id: MenuId): void {
    if (openMenu) openMenu = id;
  }

  function run(action: () => void): void {
    openMenu = null;
    action();
  }

  function chooseLocale(next: Locale): void {
    daw.setLocale(next);
    openMenu = null;
  }

  function openTemplatePicker(): void {
    openMenu = null;
    if (!extensionsStore.running) extensionsStore.closePalette();
    shortcutHelp.closeModal();
    templatePicker.openModal();
  }

  function openShortcutHelp(): void {
    openMenu = null;
    if (!extensionsStore.running) extensionsStore.closePalette();
    shortcutHelp.openModal();
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return;
    if (isEditableElement(event.target) || isEditableElement(document.activeElement)) {
      return;
    }
    if (
      (event.ctrlKey || event.metaKey) &&
      !event.altKey &&
      !event.shiftKey &&
      event.key.toLowerCase() === 'n'
    ) {
      event.preventDefault();
      if (!event.repeat && !templatePicker.open) {
        openTemplatePicker();
      }
      return;
    }
    if (!event.ctrlKey && !event.metaKey && !event.altKey && event.key === '?') {
      event.preventDefault();
      if (!event.repeat) {
        openMenu = null;
        if (!shortcutHelp.open && !extensionsStore.running) extensionsStore.closePalette();
        shortcutHelp.toggle();
      }
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<nav class="top-menu" aria-label={daw.t('menu.label')}>
  {#each MENUS as menu}
    <div class="menu-slot">
      <button
        type="button"
        class="menu-button"
        class:active={openMenu === menu.id}
        aria-haspopup="menu"
        aria-expanded={openMenu === menu.id}
        onclick={() => toggle(menu.id)}
        onmouseenter={() => hover(menu.id)}
      >
        {daw.t(menu.labelKey)}
      </button>

      {#if openMenu === menu.id}
        <div class="menu-popover" role="menu">
          {#if menu.id === 'file'}
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(openTemplatePicker)}>
              <span>{daw.t('menu.newFromTemplate')}</span>
              <span class="menu-shortcut">Ctrl+N</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.openProjectFolder())}>
              <span>{daw.t('menu.openFolder')}</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.saveProject(false))}>
              <span>{daw.t('menu.save')}</span>
              <span class="menu-shortcut">Ctrl+S</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.saveProject(true))}>
              <span>{daw.t('menu.saveAs')}</span>
            </button>
            <div class="menu-separator"></div>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.exportArchive())}>
              <span>{daw.t('menu.exportArchive')}</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.importArchive())}>
              <span>{daw.t('menu.importArchive')}</span>
            </button>
            <div class="menu-separator"></div>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void daw.importAudioFile())}>
              <span>{daw.t('menu.importAudio')}</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void importMidiFile())}>
              <span>{daw.t('menu.importMidi')}</span>
            </button>
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => void exportMidiFile())}>
              <span>{daw.t('menu.exportMidi')}</span>
            </button>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              onclick={() => run(() => presetsStore.open())}
            >
              <span>{daw.t('menu.presets')}</span>
            </button>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              onclick={() => run(() => void presetsStore.importPresetFile())}
            >
              <span>{daw.t('menu.importPreset')}</span>
            </button>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              onclick={() => run(() => { daw.pluginModalOpen = true; })}
            >
              <span>{daw.t('menu.plugins')}</span>
            </button>
          {:else if menu.id === 'edit'}
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              disabled={!history?.can_undo}
              onclick={() => run(() => void daw.undo())}
            >
              <span>{daw.t('menu.undo', { depth: history?.undo_depth ?? 0 })}</span>
              <span class="menu-shortcut">Ctrl+Z</span>
            </button>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              disabled={!history?.can_redo}
              onclick={() => run(() => void daw.redo())}
            >
              <span>{daw.t('menu.redo', { depth: history?.redo_depth ?? 0 })}</span>
              <span class="menu-shortcut">Ctrl+Y</span>
            </button>
            <div class="menu-separator"></div>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              disabled={!canDelete}
              onclick={() => run(() => void daw.deleteSelection())}
            >
              <span>{daw.t('menu.deleteSelected')}</span>
              <span class="menu-shortcut">Delete</span>
            </button>
            <div class="menu-separator"></div>
            <button
              type="button"
              class="menu-item"
              role="menuitemcheckbox"
              aria-checked={Boolean(daw.project?.auto_crossfade)}
              disabled={!daw.project}
              onclick={() => run(() => {
                if (daw.project) void setProjectAutoCrossfade(!daw.project.auto_crossfade);
              })}
            >
              <span>{daw.t('menu.autoCrossfade')}</span>
              {#if daw.project?.auto_crossfade}<span class="menu-check">✓</span>{/if}
            </button>
            <div class="menu-separator"></div>
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              onclick={() => run(() => extensionsStore.openPalette())}
            >
              <span>{daw.t('palette.title')}</span>
              <span class="menu-shortcut">Ctrl+K</span>
            </button>
          {:else if menu.id === 'render'}
            <button
              type="button"
              class="menu-item"
              role="menuitem"
              onclick={() => run(() => { daw.renderModalOpen = true; })}
            >
              <span>{daw.t('menu.renderWav')}</span>
            </button>
          {:else if menu.id === 'view'}
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(() => layout.reset())}>
              <span>{daw.t('menu.resetLayout')}</span>
            </button>
            <div class="menu-separator"></div>
            <div class="menu-label">{daw.t('menu.language')}</div>
            <button
              type="button"
              class="menu-item"
              role="menuitemradio"
              aria-checked={daw.locale === 'zh-CN'}
              onclick={() => chooseLocale('zh-CN')}
            >
              <span>{daw.t('menu.chinese')}</span>
              {#if daw.locale === 'zh-CN'}<span class="menu-check">✓</span>{/if}
            </button>
            <button
              type="button"
              class="menu-item"
              role="menuitemradio"
              aria-checked={daw.locale === 'en'}
              onclick={() => chooseLocale('en')}
            >
              <span>{daw.t('menu.english')}</span>
              {#if daw.locale === 'en'}<span class="menu-check">✓</span>{/if}
            </button>
          {:else}
            <button type="button" class="menu-item" role="menuitem" onclick={() => run(openShortcutHelp)}>
              <span>{daw.t('menu.shortcuts')}</span>
            </button>
            <div class="menu-separator"></div>
            <div class="menu-label">{daw.t('menu.about')}</div>
            <div class="menu-note">{daw.t('menu.version')}</div>
            <div class="menu-note">{daw.t('menu.license')}</div>
          {/if}
        </div>
      {/if}
    </div>
  {/each}

  <button
    type="button"
    class="palette-pill mono"
    title={daw.t('menu.palette')}
    aria-label={daw.t('menu.palette')}
    onclick={() => run(() => extensionsStore.openPalette())}
  >
    <span aria-hidden="true">⌘</span>
    <span>Ctrl+K</span>
  </button>
</nav>

<style>
  .palette-pill {
    align-self: center;
    height: 20px;
    margin-left: 6px;
    padding: 0 7px;
    font-size: 9px;
    letter-spacing: 0.04em;
    color: var(--muted);
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
  }

  .palette-pill:hover {
    color: var(--blue-dark);
    border-color: var(--blue);
    background: var(--selected-tint);
  }
</style>
