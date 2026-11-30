<script lang="ts">
  // 瑞士制图蓝图节点卡片：严格复用 geometry.ts 尺寸常量，保证 DOM 端口圆心与 SVG 贝塞尔端点零像素偏差。

  import type { GraphNodeDto, PortSpecDto } from '../../lib/bindings';
  import { CATEGORY_HEADER_STYLE } from '../../lib/nodes/compatibility';
  import {
    NODE_BODY_PAD_Y,
    NODE_HEADER_HEIGHT,
    NODE_WIDTH,
    PORT_ROW_HEIGHT,
  } from '../../lib/nodes/geometry';
  import type { NodePosition } from '../../lib/nodes/types';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { toSocketType } from '../../lib/stores/nodeEditorOps';
  import NumberField from '../NumberField.svelte';
  import NodePortSocket from './NodePortSocket.svelte';
  import {
    PortParamGestureManager,
    getPortParamValue,
    isInlineEditableInput,
    precisionForPort,
    socketLabelKey,
    stepForPort,
    toCategory,
    type WireDragState,
  } from './nodeUiHelpers';

  interface Props {
    node: GraphNodeDto;
    pos: NodePosition;
    selected: boolean;
    connectedInputPorts: ReadonlySet<string>;
    wireDrag: WireDragState | null;
    assetName?: string | null;
    onHeaderPointerDown: (node: GraphNodeDto, event: PointerEvent) => void;
    onCardClick: (node: GraphNodeDto, event: MouseEvent) => void;
    onCardDblClick: (node: GraphNodeDto) => void;
    onSocketPointerDown: (
      node: GraphNodeDto,
      port: PortSpecDto,
      direction: 'input' | 'output',
      event: PointerEvent,
    ) => void;
  }

  let {
    node,
    pos,
    selected,
    connectedInputPorts,
    wireDrag,
    assetName = null,
    onHeaderPointerDown,
    onCardClick,
    onCardDblClick,
    onSocketPointerDown,
  }: Props = $props();

  const headerStyle = $derived(CATEGORY_HEADER_STYLE[toCategory(node.category)]);
  const isGroupNode = $derived(node.type_id === 'node.group' && node.group_ref !== null);
  const isSampleNode = $derived(node.type_id === 'buffer.sample');

  const paramGestures = new PortParamGestureManager((portId, value, gestureId) =>
    nodeEditor.setNodeParam(node.id, portId, value, gestureId),
  );
  $effect(() => () => paramGestures.dispose());

  function handleInlinePreview(port: PortSpecDto, raw: number): void {
    paramGestures.preview(port.id, port.socket_type === 'int' ? Math.round(raw) : raw);
  }

  function handleInlineCommit(port: PortSpecDto, raw: number): void {
    paramGestures.commit(port.id, port.socket_type === 'int' ? Math.round(raw) : raw);
  }

  function stopEvent(event: Event): void {
    event.stopPropagation();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="node-card"
  class:selected
  class:bypassed={node.bypassed}
  class:is-group={isGroupNode}
  style:left={`${pos.x}px`}
  style:top={`${pos.y}px`}
  style:width={`${NODE_WIDTH}px`}
  data-node-id={node.id}
  onclick={(e) => onCardClick(node, e)}
  ondblclick={(e) => {
    e.stopPropagation();
    onCardDblClick(node);
  }}
>
  <div
    class="node-header"
    style:height={`${NODE_HEADER_HEIGHT}px`}
    style:background={headerStyle.bg}
    style:color={headerStyle.ink}
    style:--accent={headerStyle.accent}
    onpointerdown={(e) => onHeaderPointerDown(node, e)}
    onclick={stopEvent}
  >
    <span class="accent-bar" style:background={headerStyle.accent}></span>
    <span class="node-title" title={`${node.label} (${node.type_id})`}>{node.label}</span>

    <div class="header-badges">
      {#if isSampleNode}
        <span class="pill sample-pill mono" title={assetName ?? daw.t('nodes.inspector.assetNone')}>
          ♪ {assetName ?? daw.t('nodes.inspector.assetNone')}
        </span>
      {/if}
      {#if node.repeat_zone}
        <span class="pill zone-pill mono">×{node.repeat_zone.iterations}</span>
      {/if}
      {#if node.bypassed}
        <span class="pill bypass-pill mono" title={daw.t('nodes.inspector.bypass')}>M</span>
      {/if}
      {#if isGroupNode}
        <button
          type="button"
          class="enter-btn mono"
          title={daw.t('nodes.inspector.enterSubgroup')}
          onpointerdown={stopEvent}
          onclick={(e) => {
            e.stopPropagation();
            onCardDblClick(node);
          }}
        >
          ↳
        </button>
      {/if}
    </div>
  </div>

  <div class="node-body" style:padding={`${NODE_BODY_PAD_Y}px 0`}>
    {#if node.outputs.length === 0 && node.inputs.length === 0}
      <div class="port-row" style:height={`${PORT_ROW_HEIGHT}px`}></div>
    {:else}
      {#each node.outputs as port (port.id)}
        {@const st = toSocketType(port.socket_type)}
        <div class="port-row output-row" style:height={`${PORT_ROW_HEIGHT}px`}>
          <span class="port-label" title={`${port.name} · ${daw.t(socketLabelKey(st))}`}>
            {port.name}
          </span>
          <NodePortSocket
            nodeId={node.id}
            {port}
            direction="output"
            {wireDrag}
            onPointerDown={(e) => onSocketPointerDown(node, port, 'output', e)}
          />
        </div>
      {/each}

      {#each node.inputs as port (port.id)}
        {@const st = toSocketType(port.socket_type)}
        {@const connected = connectedInputPorts.has(port.id)}
        {@const inlineEdit = isInlineEditableInput(node, port, connected)}
        <div class="port-row input-row" style:height={`${PORT_ROW_HEIGHT}px`}>
          <NodePortSocket
            nodeId={node.id}
            {port}
            direction="input"
            {wireDrag}
            onPointerDown={(e) => onSocketPointerDown(node, port, 'input', e)}
          />

          {#if inlineEdit}
            <span class="port-label compact" title={port.name}>{port.name}</span>
            <div class="inline-field" onpointerdown={stopEvent} onclick={stopEvent} ondblclick={stopEvent}>
              <NumberField
                value={getPortParamValue(node, port)}
                min={port.min ?? -Infinity}
                max={port.max ?? Infinity}
                step={stepForPort(port)}
                precision={precisionForPort(port)}
                suffix={port.unit ? ` ${port.unit}` : ''}
                onPreview={(v) => handleInlinePreview(port, v)}
                onchange={(v) => handleInlineCommit(port, v)}
              />
            </div>
          {:else}
            <span
              class="port-label"
              class:connected-label={connected}
              title={`${port.name} · ${daw.t(socketLabelKey(st))}`}
            >
              {port.name}
            </span>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .node-card {
    position: absolute;
    background: var(--surface);
    border: 0;
    border-radius: 3px;
    box-shadow:
      inset 0 0 0 1px var(--line-strong),
      0 2px 6px rgba(27, 31, 38, 0.08);
    user-select: none;
    overflow: visible;
  }

  .node-card.selected {
    outline: 2px solid var(--blue);
    outline-offset: 0;
    box-shadow:
      inset 0 0 0 1px var(--blue),
      0 4px 12px rgba(47, 95, 208, 0.18);
    z-index: 4;
  }

  .node-card.bypassed {
    opacity: 0.58;
    outline: 1.5px dashed var(--line-strong);
    outline-offset: 1px;
  }

  .node-card.bypassed.selected {
    outline: 2px dashed var(--blue);
    outline-offset: 1px;
  }

  .node-header {
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 7px 0 0;
    border-bottom: 1px solid var(--accent, var(--line));
    border-radius: 3px 3px 0 0;
    cursor: grab;
    overflow: hidden;
  }

  .node-header:active { cursor: grabbing; }
  .accent-bar { flex: 0 0 3px; align-self: stretch; }

  .node-title {
    flex: 1;
    min-width: 0;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.02em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .header-badges { display: flex; align-items: center; gap: 3px; flex-shrink: 0; }

  .pill {
    display: inline-flex;
    align-items: center;
    height: 16px;
    padding: 0 4px;
    border-radius: 2px;
    font-size: 9px;
    font-weight: 700;
    line-height: 1;
  }

  .bypass-pill { background: var(--mute-tint); border: 1px solid var(--mute); color: var(--mute); }
  .zone-pill { background: #ede9fe; border: 1px solid #7c3aed; color: #5b21b6; }
  .sample-pill {
    max-width: 82px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    background: rgba(124, 58, 237, 0.12);
    border: 1px solid rgba(124, 58, 237, 0.5);
    color: #4c1d95;
  }

  .enter-btn {
    width: 18px;
    height: 18px;
    padding: 0;
    border-radius: 2px;
    border: 1px solid rgba(29, 78, 216, 0.4);
    background: rgba(255, 255, 255, 0.72);
    color: #1e3a8a;
    font-size: 11px;
    font-weight: 700;
    line-height: 1;
  }

  .enter-btn:hover { background: var(--blue); border-color: var(--blue-dark); color: #ffffff; }
  .node-body { box-sizing: border-box; display: flex; flex-direction: column; overflow: visible; }

  .port-row {
    box-sizing: border-box;
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 11px;
    overflow: visible;
  }

  .output-row { justify-content: flex-end; }
  .input-row { justify-content: flex-start; }

  .port-label {
    font-size: 10.5px;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }

  .port-label.compact { flex: 0 1 78px; font-size: 10px; color: var(--muted); }
  .port-label.connected-label { color: var(--ink); font-weight: 500; }
  .inline-field { flex: 1; min-width: 86px; display: flex; align-items: center; }
  .inline-field :global(.number-field) { width: 100%; height: 19px; background: var(--sheet); border-color: var(--line); }
  .inline-field :global(.number-value),
  .inline-field :global(.number-input) { font-size: 9.5px; }
</style>
