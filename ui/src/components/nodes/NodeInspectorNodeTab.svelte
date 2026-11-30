<script lang="ts">
  // 节点图属性检视器「节点」分页：支持连线检视、单节点（参数/素材/子节点组/重复区）与多选批处理。

  import type { PortSpecDto } from '../../lib/bindings';
  import { CATEGORY_HEADER_STYLE } from '../../lib/nodes/compatibility';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { isBoundaryNodeType } from '../../lib/stores/nodeEditorOps';
  import NumberField from '../NumberField.svelte';
  import NodeInspectorWireCard from './NodeInspectorWireCard.svelte';
  import RepeatZoneEditor from './RepeatZoneEditor.svelte';
  import {
    PortParamGestureManager,
    getPortParamValue,
    hasParamOverride,
    isScalarPort,
    precisionForPort,
    stepForPort,
    toCategory,
  } from './nodeUiHelpers';

  const activeGroup = $derived(nodeEditor.activeGroup);
  const activeConn = $derived(nodeEditor.activeConnection);
  const selectedIds = $derived(nodeEditor.selectedNodeIds);
  const singleNode = $derived(selectedIds.length === 1 ? nodeEditor.activeNode : null);

  const connectedInputPorts = $derived.by(() => {
    const set = new Set<string>();
    if (!activeGroup || !singleNode) return set;
    for (const c of activeGroup.connections) {
      if (c.to_node === singleNode.id) set.add(c.to_port);
    }
    return set;
  });

  const scalarInputs = $derived.by(() => {
    if (!singleNode || isBoundaryNodeType(singleNode.type_id)) return [];
    return singleNode.inputs.filter((p) => isScalarPort(p.socket_type));
  });

  const reusableGroups = $derived(
    (daw.project?.groups ?? []).filter((g) => g.id !== nodeEditor.currentGroupId),
  );

  let activeNodeId = '';
  const paramGestures = new PortParamGestureManager((portId, value, gestureId) => {
    if (!activeNodeId) return Promise.resolve(false);
    return nodeEditor.setNodeParam(activeNodeId, portId, value, gestureId);
  });

  $effect(() => {
    const nextId = singleNode?.id ?? '';
    if (nextId !== activeNodeId) {
      paramGestures.dispose();
      activeNodeId = nextId;
    }
    return () => paramGestures.dispose();
  });

  function onParamPreview(port: PortSpecDto, raw: number): void {
    paramGestures.preview(port.id, port.socket_type === 'int' ? Math.round(raw) : raw);
  }

  function onParamCommit(port: PortSpecDto, raw: number): void {
    paramGestures.commit(port.id, port.socket_type === 'int' ? Math.round(raw) : raw);
  }
</script>

{#if activeConn && activeGroup}
  <NodeInspectorWireCard group={activeGroup} connection={activeConn} />
{:else if singleNode}
  {@const catStyle = CATEGORY_HEADER_STYLE[toCategory(singleNode.category)]}
  {@const isBoundary = isBoundaryNodeType(singleNode.type_id)}
  <div class="node-detail">
    <div class="node-banner" style:background={catStyle.bg} style:border-left-color={catStyle.accent}>
      <strong class="node-name" style:color={catStyle.ink}>{singleNode.label}</strong>
      <span class="node-type mono">{singleNode.type_id}</span>
      <span class="node-id mono">{daw.t('nodes.inspector.id')}: {singleNode.id}</span>
    </div>

    <div class="row-actions">
      <button
        type="button"
        class="grow"
        class:active={singleNode.bypassed}
        disabled={isBoundary}
        onclick={() => void nodeEditor.toggleMuteOrBypass()}
      >
        {daw.t('nodes.inspector.bypass')}
      </button>
      {#if !isBoundary}
        <button type="button" class="danger" onclick={() => void nodeEditor.removeSelected()}>
          删除
        </button>
      {/if}
    </div>

    {#if singleNode.type_id === 'buffer.sample'}
      <div class="section-box">
        <div class="box-title mono">{daw.t('nodes.inspector.assetRef')}</div>
        <select
          class="mono full"
          value={singleNode.asset_ref ?? ''}
          onchange={(e) => {
            const val = (e.currentTarget as HTMLSelectElement).value;
            void nodeEditor.setNodeAsset(singleNode.id, val.length > 0 ? val : null);
          }}
        >
          <option value="">{daw.t('nodes.inspector.assetNone')}</option>
          {#each daw.project?.assets ?? [] as asset (asset.id)}
            <option value={asset.id}>{asset.name}</option>
          {/each}
        </select>
      </div>
    {/if}

    {#if singleNode.type_id === 'node.group'}
      <div class="section-box">
        <div class="box-title mono">{daw.t('nodes.inspector.groupRef')}</div>
        <select
          class="mono full"
          value={singleNode.group_ref ?? ''}
          onchange={(e) => {
            const val = (e.currentTarget as HTMLSelectElement).value;
            if (val) void nodeEditor.setNodeGroupRef(singleNode.id, val);
          }}
        >
          {#each reusableGroups as g (g.id)}
            <option value={g.id}>{g.name} ({g.node_count}N)</option>
          {/each}
        </select>

        <div class="action-stack">
          {#if singleNode.group_ref}
            <button
              type="button"
              class="primary"
              onclick={() =>
                void nodeEditor.enterGroup(singleNode.group_ref!, { label: singleNode.label })}
            >
              {daw.t('nodes.inspector.enterSubgroup')}
            </button>
          {/if}
          <button type="button" onclick={() => void nodeEditor.unwrapSelected()}>
            解组 (Ctrl+Alt+G)
          </button>
        </div>
      </div>
    {/if}

    {#if (singleNode.type_id === 'zone.repeat.input' || singleNode.type_id === 'zone.repeat.output') && singleNode.repeat_zone}
      <RepeatZoneEditor node={singleNode} spec={singleNode.repeat_zone} />
    {/if}

    <div class="section-box">
      <div class="box-title mono">{daw.t('nodes.inspector.params')}</div>
      {#if scalarInputs.length === 0}
        <div class="muted-msg mono">{daw.t('nodes.inspector.noParams')}</div>
      {:else}
        <div class="params-list">
          {#each scalarInputs as port (port.id)}
            {@const isDriven = connectedInputPorts.has(port.id)}
            {@const overridden = hasParamOverride(singleNode, port.id)}
            <div class="param-item">
              <div class="param-top">
                <span class="param-name">{port.name}</span>
                {#if !isDriven}
                  <button
                    type="button"
                    class="reset-btn mono"
                    disabled={!overridden}
                    title={daw.t('nodes.inspector.resetParam')}
                    onclick={() => void nodeEditor.setNodeParam(singleNode.id, port.id, null)}
                  >
                    ↺
                  </button>
                {/if}
              </div>

              {#if isDriven}
                <div class="driven-badge mono">{daw.t('nodes.inspector.connected')}</div>
              {:else}
                <NumberField
                  value={getPortParamValue(singleNode, port)}
                  min={port.min ?? -Infinity}
                  max={port.max ?? Infinity}
                  step={stepForPort(port)}
                  precision={precisionForPort(port)}
                  suffix={port.unit ? ` ${port.unit}` : ''}
                  onPreview={(v) => onParamPreview(port, v)}
                  onchange={(v) => onParamCommit(port, v)}
                />
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>
{:else if selectedIds.length > 1}
  <div class="section-box">
    <div class="box-title mono">
      {daw.t('nodes.inspector.multiSelection', { count: selectedIds.length })}
    </div>
    <div class="action-stack">
      <button type="button" class="primary" onclick={() => void nodeEditor.wrapSelection()}>
        成组 (Ctrl+G)
      </button>
      <button type="button" onclick={() => void nodeEditor.duplicateSelected()}>
        复制 (Shift+D)
      </button>
      <button type="button" onclick={() => void nodeEditor.toggleMuteOrBypass()}>
        旁路 (M)
      </button>
      <button type="button" class="danger" onclick={() => void nodeEditor.removeSelected()}>
        删除 (Del)
      </button>
    </div>
  </div>
{:else}
  <div class="empty-msg mono">{daw.t('nodes.inspector.noSelection')}</div>
{/if}

<style>
  .node-detail { display: flex; flex-direction: column; gap: 10px; }

  .node-banner {
    padding: 8px 9px;
    border: 1px solid var(--line);
    border-left: 3px solid var(--blue);
    border-radius: 2px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .node-name { font-size: 12px; }
  .node-type { font-size: 10px; color: var(--muted); }
  .node-id { font-size: 9px; color: var(--muted); opacity: 0.85; word-break: break-all; }
  .row-actions { display: flex; gap: 6px; }
  .grow { flex: 1; }

  .section-box {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 8px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: 2px;
  }

  .box-title {
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.06em;
    color: var(--muted);
    border-bottom: 1px solid var(--line);
    padding-bottom: 4px;
  }

  .full { width: 100%; }
  .action-stack { display: flex; flex-direction: column; gap: 5px; }
  .params-list { display: flex; flex-direction: column; gap: 7px; }
  .param-item { display: flex; flex-direction: column; gap: 3px; }
  .param-top { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .param-name { font-size: 11px; color: var(--ink); }
  .reset-btn { padding: 0 5px; height: 18px; font-size: 10px; color: var(--muted); }

  .driven-badge {
    padding: 4px 7px;
    font-size: 10px;
    color: var(--blue-dark);
    background: var(--blue-tint);
    border: 1px dashed var(--blue);
    border-radius: 2px;
  }

  .muted-msg,
  .empty-msg { color: var(--muted); font-size: 10.5px; text-align: center; padding: 16px 8px; line-height: 1.5; }
</style>
