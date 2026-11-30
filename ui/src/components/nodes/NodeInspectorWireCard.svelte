<script lang="ts">
  // 检视器中选中信号连线的属性卡片：展示起止端口、信号类型色标、静音切换与断开操作。

  import type { GraphConnectionDto, NodeGroupDetailDto } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { toSocketType } from '../../lib/stores/nodeEditorOps';
  import { findNodePort, socketLabelKey } from './nodeUiHelpers';

  interface Props {
    group: NodeGroupDetailDto;
    connection: GraphConnectionDto;
  }

  let { group, connection }: Props = $props();

  const endpoints = $derived.by(() => {
    const fromNode = group.nodes.find((n) => n.id === connection.from_node);
    const toNode = group.nodes.find((n) => n.id === connection.to_node);
    const fromPort = fromNode ? findNodePort(fromNode, 'output', connection.from_port) : null;
    const toPort = toNode ? findNodePort(toNode, 'input', connection.to_port) : null;
    return {
      fromLabel: `${fromNode?.label ?? connection.from_node}.${fromPort?.name ?? connection.from_port}`,
      toLabel: `${toNode?.label ?? connection.to_node}.${toPort?.name ?? connection.to_port}`,
      fromType: toSocketType(fromPort?.socket_type ?? 'control'),
      toType: toSocketType(toPort?.socket_type ?? 'control'),
    };
  });
</script>

<div class="wire-card">
  <div class="box-title mono">{daw.t('nodes.inspector.wireTitle')}</div>

  <div class="kv-row">
    <span class="kv-key">{daw.t('nodes.inspector.wireFrom')}</span>
    <span class="kv-val mono" title={endpoints.fromLabel}>
      <span class="dot" style:background={SOCKET_COLORS[endpoints.fromType]}></span>
      {endpoints.fromLabel}
    </span>
  </div>
  <div class="kv-row">
    <span class="kv-key">{daw.t('nodes.inspector.wireTo')}</span>
    <span class="kv-val mono" title={endpoints.toLabel}>
      <span class="dot" style:background={SOCKET_COLORS[endpoints.toType]}></span>
      {endpoints.toLabel}
    </span>
  </div>
  <div class="kv-row">
    <span class="kv-key">{daw.t('nodes.inspector.type')}</span>
    <span class="badge mono">{daw.t(socketLabelKey(endpoints.fromType))}</span>
  </div>

  <div class="action-stack">
    <button
      type="button"
      class:active={connection.muted}
      onclick={() => void nodeEditor.toggleMuteOrBypass()}
    >
      {daw.t('nodes.inspector.wireMuted')}
    </button>
    <button type="button" class="danger" onclick={() => void nodeEditor.removeSelected()}>
      {daw.t('nodes.inspector.wireDelete')}
    </button>
  </div>
</div>

<style>
  .wire-card {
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

  .kv-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 10.5px; }
  .kv-key { color: var(--muted); flex-shrink: 0; }
  .kv-val {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dot { width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0; }
  .action-stack { display: flex; flex-direction: column; gap: 5px; margin-top: 2px; }
</style>
