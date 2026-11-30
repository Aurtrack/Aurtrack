<script lang="ts">
  // 节点图右侧属性检查器侧栏（按 N 键开关）：包含「节点」与「组接口」两个独立分页。

  import { daw } from '../../lib/stores/daw.svelte';
  import NodeInspectorInterfaceTab from './NodeInspectorInterfaceTab.svelte';
  import NodeInspectorNodeTab from './NodeInspectorNodeTab.svelte';

  let activeTab = $state<'node' | 'interface'>('node');
</script>

<aside class="inspector-sidebar" aria-label={daw.t('nodes.toggleInspector')}>
  <div class="tab-bar" role="tablist">
    <button
      type="button"
      role="tab"
      class="tab-btn mono"
      aria-selected={activeTab === 'node'}
      class:active={activeTab === 'node'}
      onclick={() => (activeTab = 'node')}
    >
      {daw.t('nodes.inspector.tabNode')}
    </button>
    <button
      type="button"
      role="tab"
      class="tab-btn mono"
      aria-selected={activeTab === 'interface'}
      class:active={activeTab === 'interface'}
      onclick={() => (activeTab = 'interface')}
    >
      {daw.t('nodes.inspector.tabGroup')}
    </button>
  </div>

  <div class="tab-body">
    {#if activeTab === 'node'}
      <NodeInspectorNodeTab />
    {:else}
      <NodeInspectorInterfaceTab />
    {/if}
  </div>
</aside>

<style>
  .inspector-sidebar {
    width: 268px;
    flex: 0 0 268px;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    border-left: 1px solid var(--line-strong);
    overflow: hidden;
  }

  .tab-bar {
    display: flex;
    background: var(--pane-head);
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  .tab-btn {
    flex: 1;
    height: 28px;
    border: 0;
    border-radius: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--muted);
    font-size: 10.5px;
    letter-spacing: 0.04em;
  }

  .tab-btn:hover:not(:disabled) {
    background: rgba(47, 95, 208, 0.06);
    border-color: transparent;
    color: var(--ink);
  }

  .tab-btn.active {
    background: var(--sheet);
    border-bottom-color: var(--blue);
    color: var(--blue-dark);
    font-weight: 700;
  }

  .tab-body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px;
  }
</style>
