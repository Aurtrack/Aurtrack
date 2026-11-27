<script lang="ts">
  // 单个模块化视口面板框：24px 紧凑顶条支持面板类型切换、左右/上下拆分与关闭。

  import { daw } from '../../lib/stores/daw.svelte';
  import {
    layout,
    PANEL_KINDS,
    PANEL_LABEL_KEYS,
    type PaneNode,
    type PanelKind,
  } from '../../lib/stores/layout.svelte';
  import PanelView from './PanelView.svelte';

  let { leaf }: { leaf: PaneNode } = $props();

  function handleChangePanel(event: Event): void {
    const value = (event.currentTarget as HTMLSelectElement).value as PanelKind;
    layout.setPanel(leaf.id, value);
  }
</script>

<div class="pane">
  <div class="pane-head">
    <select
      class="pane-select"
      value={leaf.panel}
      title={daw.t('layout.panel')}
      aria-label={daw.t('layout.panel')}
      onchange={handleChangePanel}
    >
      {#each PANEL_KINDS as kind}
        <option value={kind}>{daw.t(PANEL_LABEL_KEYS[kind])}</option>
      {/each}
    </select>

    <span class="pane-spacer"></span>

    <button
      type="button"
      class="pane-button"
      title={daw.t('layout.splitRow')}
      onclick={() => layout.split(leaf.id, 'row')}
    >
      ⇔
    </button>
    <button
      type="button"
      class="pane-button"
      title={daw.t('layout.splitColumn')}
      onclick={() => layout.split(leaf.id, 'column')}
    >
      ⇕
    </button>
    <button
      type="button"
      class="pane-button"
      title={daw.t('layout.close')}
      disabled={!layout.canClose}
      onclick={() => layout.close(leaf.id)}
    >
      ×
    </button>
  </div>

  <div class="pane-body">
    <PanelView kind={leaf.panel} />
  </div>
</div>
