<script lang="ts">
  // 节点图顶部面包屑与上下文工具栏：通道切换、层级面包屑、状态徽章、单用户副本、预设恢复与视图操作。

  import { daw } from '../../lib/stores/daw.svelte';
  import { MASTER_BUS_ID } from '../../lib/stores/dawHelpers';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';

  interface Props {
    onFitAll: () => void;
    onFitSelection: () => void;
    onOpenAddMenu: () => void;
  }

  let { onFitAll, onFitSelection, onOpenAddMenu }: Props = $props();

  const project = $derived(daw.project);
  const owner = $derived(nodeEditor.activeChainTarget);
  const activeGroup = $derived(nodeEditor.activeGroup);
  const insideGroup = $derived(nodeEditor.isInsideGroup);
  const navStack = $derived(nodeEditor.navStack);

  function handleOwnerChange(rawValue: string): void {
    const idx = rawValue.indexOf(':');
    if (idx < 0) return;
    const kind = rawValue.slice(0, idx);
    const id = rawValue.slice(idx + 1);
    nodeEditor.setChainTarget(null);
    if (kind === 'track' && id) daw.selectTrack(id);
    else if (kind === 'bus' && id) daw.selectBus(id);
    else if (kind === 'master') daw.selectMaster();
    if (nodeEditor.isInsideGroup) void nodeEditor.jumpToBreadcrumb(-1);
  }

  function labelForGroupFrame(groupId: string, fallbackLabel?: string): string {
    if (fallbackLabel && fallbackLabel.trim().length > 0) return fallbackLabel;
    return project?.groups.find((g) => g.id === groupId)?.name ?? groupId;
  }
</script>

<div class="breadcrumb-bar">
  <div class="left-cluster">
    {#if project}
      <select
        class="owner-select mono"
        aria-label={daw.t('devices.target')}
        value={owner ? `${owner.kind}:${owner.id}` : ''}
        onchange={(e) => handleOwnerChange((e.currentTarget as HTMLSelectElement).value)}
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
    {/if}

    <nav class="crumbs" aria-label="节点层级面包屑">
      <button
        type="button"
        class="crumb mono"
        class:current={!insideGroup}
        onclick={() => void nodeEditor.jumpToBreadcrumb(-1)}
      >
        [轨图: {owner?.name ?? '—'}]
      </button>

      {#each navStack as frame, idx (`${frame.kind}-${idx}`)}
        {#if frame.kind === 'group'}
          <span class="sep mono">/</span>
          <button
            type="button"
            class="crumb mono"
            class:current={idx === navStack.length - 1}
            onclick={() => void nodeEditor.jumpToBreadcrumb(idx)}
          >
            {idx === navStack.length - 1 && activeGroup
              ? activeGroup.name
              : labelForGroupFrame(frame.groupId, frame.label)}
          </button>
        {/if}
      {/each}
    </nav>
  </div>

  {#if insideGroup && activeGroup}
    <div class="right-cluster">
      <div class="status-badges">
        {#if activeGroup.is_builtin}
          <span class="badge midi">{daw.t('nodes.builtinBadge')}</span>
        {/if}
        <span
          class="badge mono"
          class:shared={activeGroup.usage_count > 1}
          title={activeGroup.usage_count > 1
            ? daw.t('nodes.sharedBanner', { count: activeGroup.usage_count })
            : undefined}
        >
          ×{activeGroup.usage_count}
        </span>
      </div>

      {#if activeGroup.usage_count > 1 || activeGroup.is_builtin}
        <button
          type="button"
          class="mini"
          title={daw.t('nodes.makeSingleUser')}
          onclick={() => void nodeEditor.makeSingleUser()}
        >
          独立为副本 (×{activeGroup.usage_count})
        </button>
      {/if}

      {#if activeGroup.is_builtin}
        <button
          type="button"
          class="mini"
          title={daw.t('nodes.resetBuiltin')}
          onclick={() => void nodeEditor.resetBuiltinGroup()}
        >
          恢复预设默认
        </button>
      {/if}

      <span class="divider"></span>

      <button type="button" class="mini primary" title={daw.t('nodes.addNode')} onclick={onOpenAddMenu}>
        + 节点
      </button>
      <button type="button" class="mini" title={daw.t('nodes.autoLayout')} onclick={() => nodeEditor.autoLayoutCurrentGroup()}>
        自动排版
      </button>
      <button type="button" class="mini" title={daw.t('nodes.fitView')} onclick={onFitAll}>
        全览 (Home)
      </button>
      <button type="button" class="mini" title={daw.t('nodes.fitSelection')} onclick={onFitSelection}>
        聚焦 (F)
      </button>
      <button
        type="button"
        class="mini"
        class:active={nodeEditor.inspectorOpen}
        title={daw.t('nodes.toggleInspector')}
        onclick={() => nodeEditor.toggleInspector()}
      >
        检视器 (N)
      </button>
    </div>
  {/if}
</div>

<style>
  .breadcrumb-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 6px;
    padding: 5px 10px;
    background: var(--pane-head);
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  .left-cluster,
  .right-cluster { display: flex; align-items: center; flex-wrap: wrap; gap: 5px; min-width: 0; }
  .owner-select { max-width: 168px; height: 22px; padding: 1px 5px; font-size: 10px; }
  .crumbs { display: flex; align-items: center; flex-wrap: wrap; gap: 3px; min-width: 0; }

  .crumb {
    padding: 2px 6px;
    font-size: 10.5px;
    background: transparent;
    border-color: transparent;
    color: var(--muted);
    max-width: 180px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .crumb:hover:not(:disabled) { background: var(--selected-tint); border-color: var(--line); color: var(--ink); }
  .crumb.current { background: var(--surface); border-color: var(--line); color: var(--ink); font-weight: 700; }
  .sep { color: var(--line-strong); font-size: 11px; user-select: none; }
  .status-badges { display: flex; align-items: center; gap: 4px; }
  .badge.shared { border-color: var(--solo); background: var(--solo-tint); color: #92400e; }
  .divider { width: 1px; height: 16px; background: var(--line); margin: 0 2px; }
  .mini { padding: 2px 6px; font-size: 10px; height: 22px; }
</style>
