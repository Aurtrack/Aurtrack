<script lang="ts">
  // 浮动节点添加菜单（Shift+A）：自动聚焦搜索、分类列表、重复区与工程节点组复用及上下回车键盘导航。

  import { tick } from 'svelte';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { buildAddMenuItems, type AddMenuItem } from './nodeAddMenuItems';

  const MENU_W = 296;
  const MENU_H = 380;

  let query = $state('');
  let activeIndex = $state(0);
  let searchEl = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  const menuState = $derived(nodeEditor.addMenu);

  const clampedPos = $derived.by(() => {
    const vw = typeof window !== 'undefined' ? window.innerWidth : 1280;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 760;
    return {
      left: Math.max(8, Math.min(menuState.screenX, vw - MENU_W - 12)),
      top: Math.max(8, Math.min(menuState.screenY, vh - MENU_H - 12)),
    };
  });

  const items = $derived(
    buildAddMenuItems({
      query,
      worldPos: { x: Math.round(menuState.worldX), y: Math.round(menuState.worldY) },
      catalog: nodeEditor.catalog,
      projectGroups: daw.project?.groups ?? [],
      currentGroupId: nodeEditor.currentGroupId,
      t: (k) => daw.t(k),
    }),
  );

  $effect(() => {
    if (!menuState.open) return;
    query = '';
    activeIndex = 0;
    void nodeEditor.ensureCatalog();
    void tick().then(() => {
      searchEl?.focus();
      searchEl?.select();
    });
  });

  $effect(() => {
    if (activeIndex >= items.length) activeIndex = Math.max(0, items.length - 1);
  });

  function executeItem(item: AddMenuItem): void {
    nodeEditor.closeAddMenu();
    if (item.kind === 'repeat_zone') {
      void nodeEditor.addRepeatZone(item.worldPos);
    } else if (item.kind === 'primitive' && item.typeId) {
      void nodeEditor.addNode(item.typeId, item.worldPos);
    } else if (item.kind === 'group_ref' && item.groupRef) {
      void nodeEditor.addNode('node.group', item.worldPos, { group_ref: item.groupRef });
    }
  }

  function scrollActiveIntoView(): void {
    listEl?.querySelector(`[data-menu-idx="${activeIndex}"]`)?.scrollIntoView({ block: 'nearest' });
  }

  function handleKeyDown(event: KeyboardEvent): void {
    event.stopPropagation();
    if (event.key === 'Escape') {
      event.preventDefault();
      nodeEditor.closeAddMenu();
    } else if (event.key === 'ArrowDown' && items.length > 0) {
      event.preventDefault();
      activeIndex = (activeIndex + 1) % items.length;
      scrollActiveIntoView();
    } else if (event.key === 'ArrowUp' && items.length > 0) {
      event.preventDefault();
      activeIndex = (activeIndex - 1 + items.length) % items.length;
      scrollActiveIntoView();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const target = items[activeIndex];
      if (target) executeItem(target);
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="add-menu-backdrop"
  onpointerdown={() => nodeEditor.closeAddMenu()}
  oncontextmenu={(e) => {
    e.preventDefault();
    nodeEditor.closeAddMenu();
  }}
></div>

<div
  class="add-menu-popover"
  role="dialog"
  tabindex="-1"
  aria-label={daw.t('nodes.addMenu.title')}
  style:left={`${clampedPos.left}px`}
  style:top={`${clampedPos.top}px`}
  style:width={`${MENU_W}px`}
  onkeydown={handleKeyDown}
>
  <div class="menu-search-row">
    <input
      type="text"
      class="menu-search mono"
      bind:this={searchEl}
      bind:value={query}
      placeholder={daw.t('nodes.addMenu.searchPlaceholder')}
    />
  </div>

  <div class="menu-list" bind:this={listEl}>
    {#if items.length === 0}
      <div class="menu-empty mono">{daw.t('nodes.addMenu.empty')}</div>
    {:else}
      {#each items as item, idx (item.key)}
        {#if idx === 0 || items[idx - 1].section !== item.section}
          <div class="section-hdr mono">
            <span class="cat-dot" style:background={item.sectionAccent}></span>
            <span>{item.section}</span>
          </div>
        {/if}

        <button
          type="button"
          class="menu-entry"
          class:active={idx === activeIndex}
          data-menu-idx={idx}
          onpointerenter={() => (activeIndex = idx)}
          onclick={() => executeItem(item)}
        >
          <span class="entry-title">{item.title}</span>
          <span class="entry-sub mono">{item.subtitle}</span>
        </button>
      {/each}
    {/if}
  </div>
</div>

<style>
  .add-menu-backdrop { position: fixed; inset: 0; z-index: 79; }

  .add-menu-popover {
    position: fixed;
    z-index: 80;
    max-height: 380px;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    border: 1px solid var(--line-strong);
    border-radius: 3px;
    box-shadow: 0 14px 32px rgba(27, 31, 38, 0.22);
    overflow: hidden;
  }

  .menu-search-row { padding: 7px 8px; background: var(--pane-head); border-bottom: 1px solid var(--line); }
  .menu-search { width: 100%; height: 24px; font-size: 11px; }
  .menu-list { flex: 1; overflow-y: auto; padding: 4px; display: flex; flex-direction: column; gap: 1px; }
  .menu-empty { padding: 18px 10px; text-align: center; color: var(--muted); font-size: 10.5px; }

  .section-hdr {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 6px 6px 2px;
    font-size: 9.5px;
    font-weight: 700;
    color: var(--muted);
    letter-spacing: 0.05em;
  }
  .cat-dot { width: 6px; height: 6px; border-radius: 50%; flex-shrink: 0; }

  .menu-entry {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 8px;
    border: 1px solid transparent;
    border-radius: 2px;
    background: transparent;
    text-align: left;
  }
  .menu-entry.active,
  .menu-entry:hover { background: var(--selected-tint); border-color: var(--blue); color: var(--ink); }
  .entry-title { font-family: var(--font-sans); font-size: 11px; font-weight: 600; color: var(--ink); overflow: hidden; text-overflow: ellipsis; }
  .entry-sub { font-size: 9.5px; color: var(--muted); max-width: 126px; overflow: hidden; text-overflow: ellipsis; flex-shrink: 0; }
</style>
