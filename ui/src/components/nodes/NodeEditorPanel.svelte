<script lang="ts">
  // [09] 节点图独立模块化面板：承载面包屑、设备链顶层图、节点画布、属性检视器、浮动添加菜单与快捷键。

  import { onMount } from 'svelte';
  import { screenToWorld } from '../../lib/nodes/geometry';
  import { daw } from '../../lib/stores/daw.svelte';
  import { isClapDevice } from '../../lib/stores/dawHelpers';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import DeviceChainCanvas from './DeviceChainCanvas.svelte';
  import NodeAddMenu from './NodeAddMenu.svelte';
  import NodeBreadcrumbBar from './NodeBreadcrumbBar.svelte';
  import NodeCanvas from './NodeCanvas.svelte';
  import NodeInspectorSidebar from './NodeInspectorSidebar.svelte';
  import { dispatchNodePanelKeyDown } from './nodeEditorShortcuts';

  let panelEl = $state<HTMLDivElement | null>(null);
  let workspaceEl = $state<HTMLDivElement | null>(null);
  let canvasRef = $state<NodeCanvas | null>(null);
  let selectedChainSlotId = $state<string | null>(null);

  let lastPointer = { screenX: 0, screenY: 0, worldX: 180, worldY: 120, valid: false };

  const activeGroup = $derived(nodeEditor.activeGroup);
  const insideGroup = $derived(nodeEditor.isInsideGroup);
  const chainOwner = $derived(nodeEditor.activeChainTarget);

  onMount(() => {
    void nodeEditor.ensureCatalog();
    return () => nodeEditor.closeAddMenu();
  });

  $effect(() => {
    const projectDir = daw.bootstrap?.project_dir ?? null;
    const revision = daw.bootstrap?.revision ?? -1;
    void nodeEditor.syncWithProject(projectDir, revision);
  });

  $effect(() => {
    if (!chainOwner || !selectedChainSlotId) return;
    if (!chainOwner.devices.some((d) => d.id === selectedChainSlotId)) {
      selectedChainSlotId = null;
    }
  });

  let prevAddMenuOpen = false;
  $effect(() => {
    const open = nodeEditor.addMenu.open;
    if (prevAddMenuOpen && !open) panelEl?.focus({ preventScroll: true });
    prevAddMenuOpen = open;
  });

  function focusPanel(): void {
    panelEl?.focus({ preventScroll: true });
  }

  function handlePointerWorldMove(
    screenX: number,
    screenY: number,
    worldX: number,
    worldY: number,
  ): void {
    lastPointer = { screenX, screenY, worldX, worldY, valid: true };
  }

  function openAddMenuAt(useLastPointer: boolean): void {
    if (!insideGroup) return;
    if (useLastPointer && lastPointer.valid) {
      nodeEditor.openAddMenu(
        lastPointer.screenX,
        lastPointer.screenY,
        lastPointer.worldX,
        lastPointer.worldY,
      );
      return;
    }
    const rect = workspaceEl?.getBoundingClientRect();
    const screenX = rect ? rect.left + Math.min(rect.width * 0.45, 320) : 320;
    const screenY = rect ? rect.top + Math.min(rect.height * 0.35, 200) : 200;
    const world = screenToWorld(
      rect ? rect.width * 0.4 : 240,
      rect ? rect.height * 0.4 : 180,
      nodeEditor.camera,
    );
    nodeEditor.openAddMenu(screenX, screenY, world.x, world.y);
  }

  function enterSelectedOrFirstChainGroup(): void {
    if (!chainOwner) return;
    const candidates = chainOwner.devices.filter((d) => !isClapDevice(d) && d.group_id !== null);
    if (candidates.length === 0) return;
    const picked = candidates.find((d) => d.id === selectedChainSlotId) ?? candidates[0];
    if (!picked.group_id) return;
    void nodeEditor.enterGroup(picked.group_id, {
      slotId: picked.id,
      label: picked.name,
      resetStack: true,
    });
  }

  function handleKeyDown(event: KeyboardEvent): void {
    dispatchNodePanelKeyDown(event, {
      openAddMenuAtPointer: () => openAddMenuAt(true),
      enterChainGroup: enterSelectedOrFirstChainGroup,
      frameAll: () => canvasRef?.frameAll(),
      frameSelection: () => canvasRef?.frameSelection(),
    });
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="node-editor-panel"
  role="region"
  aria-label={daw.t('nodes.title')}
  tabindex="0"
  bind:this={panelEl}
  onkeydown={handleKeyDown}
>
  <div class="section-head">
    <span class="index">09</span>
    <span class="title">{daw.t('nodes.title')}</span>
    <span class="rule"></span>
    <span class="meta">
      {#if insideGroup && activeGroup}
        {daw.t('nodes.groupMeta', {
          nodes: activeGroup.nodes.length,
          conns: activeGroup.connections.length,
        })}
      {:else if chainOwner}
        {chainOwner.name} · {chainOwner.devices.length}
      {:else}
        —
      {/if}
    </span>
  </div>

  <NodeBreadcrumbBar
    onFitAll={() => canvasRef?.frameAll()}
    onFitSelection={() => canvasRef?.frameSelection()}
    onOpenAddMenu={() => openAddMenuAt(false)}
  />

  {#if nodeEditor.bannerError}
    <div class="error-banner" role="alert">
      <span class="error-text mono">{nodeEditor.bannerError}</span>
      <button type="button" class="mini danger" onclick={() => nodeEditor.clearBannerError()}>
        {daw.t('nodes.dismissError')}
      </button>
    </div>
  {/if}

  <div class="workspace-row" bind:this={workspaceEl}>
    {#if !insideGroup}
      <DeviceChainCanvas
        selectedSlotId={selectedChainSlotId}
        onSelectSlot={(id) => (selectedChainSlotId = id)}
        onRequestFocus={focusPanel}
      />
    {:else}
      <NodeCanvas
        bind:this={canvasRef}
        onPointerWorldMove={handlePointerWorldMove}
        onRequestFocus={focusPanel}
      />
      {#if nodeEditor.inspectorOpen}
        <NodeInspectorSidebar />
      {/if}
    {/if}
  </div>

  {#if nodeEditor.addMenu.open}
    <NodeAddMenu />
  {/if}

  <div class="section-foot">
    <span class="hint-text">
      {insideGroup ? daw.t('nodes.hint.canvas') : daw.t('nodes.hint.chain')}
    </span>
    {#if insideGroup && activeGroup}
      <span class="foot-meta mono">
        {activeGroup.is_instrument ? daw.t('nodes.instrumentBadge') : daw.t('nodes.effectBadge')}
      </span>
    {/if}
  </div>
</div>

<style>
  .node-editor-panel {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
    outline: none;
  }

  .error-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 5px 10px;
    background: #fef2f2;
    border-bottom: 1px solid rgba(220, 38, 38, 0.45);
    color: var(--danger);
    flex-shrink: 0;
  }

  .error-text { font-size: 10.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .mini { padding: 2px 7px; font-size: 10px; flex-shrink: 0; }
  .workspace-row { position: relative; flex: 1; min-width: 0; min-height: 0; display: flex; overflow: hidden; }
  .hint-text { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .foot-meta { flex-shrink: 0; color: var(--blue-dark); font-weight: 600; }
</style>
