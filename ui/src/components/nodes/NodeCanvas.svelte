<script lang="ts">
  // 瑞士制图蓝图节点画布：世界坐标变换、点阵网格、重复区虚线框、三次贝塞尔连线与节点卡片层。

  import type { GraphNodeDto } from '../../lib/bindings';
  import { SOCKET_COLORS, connectionKey } from '../../lib/nodes/compatibility';
  import {
    computeRepeatZoneFrames,
    fitRectsInViewport,
    screenToWorld,
    zoomCameraAtPoint,
  } from '../../lib/nodes/geometry';
  import type { Rect } from '../../lib/nodes/types';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { toLayoutNodes } from '../../lib/stores/nodeEditorOps';
  import NodeCard from './NodeCard.svelte';
  import RepeatZoneFrame from './RepeatZoneFrame.svelte';
  import {
    blueprintGridStyle,
    buildConnectedInputsMap,
    buildPreviewWirePath,
    buildRenderedWires,
    collectNodeRects,
  } from './nodeCanvasHelpers';
  import {
    beginCanvasMarquee,
    beginCanvasPan,
    beginNodeDrag,
    beginWireDrag,
    type CanvasPointerHost,
  } from './nodeCanvasPointer';
  import type { WireDragState } from './nodeUiHelpers';

  interface Props {
    onPointerWorldMove?: (screenX: number, screenY: number, worldX: number, worldY: number) => void;
    onRequestFocus?: () => void;
  }

  let { onPointerWorldMove, onRequestFocus }: Props = $props();

  let viewportEl = $state<HTMLDivElement | null>(null);
  let panning = $state(false);
  let wireDrag = $state<WireDragState | null>(null);
  let marqueeScreen = $state<Rect | null>(null);

  const activeGroup = $derived(nodeEditor.activeGroup);
  const camera = $derived(nodeEditor.camera);
  const positions = $derived(nodeEditor.positions);

  const layoutNodes = $derived(activeGroup ? toLayoutNodes(activeGroup.nodes) : []);
  const layoutMap = $derived(new Map(layoutNodes.map((item) => [item.id, item])));
  const assetNameMap = $derived(
    new Map((daw.project?.assets ?? []).map((asset) => [asset.id, asset.name])),
  );

  const detachedKey = $derived(
    wireDrag?.detachedConn ? connectionKey(wireDrag.detachedConn) : null,
  );
  const connectedInputs = $derived(
    activeGroup
      ? buildConnectedInputsMap(activeGroup.connections, detachedKey)
      : new Map<string, Set<string>>(),
  );
  const repeatFrames = $derived(
    activeGroup ? computeRepeatZoneFrames(layoutNodes, activeGroup.connections, positions) : [],
  );
  const renderedWires = $derived(
    activeGroup
      ? buildRenderedWires(
          activeGroup,
          layoutNodes,
          positions,
          nodeEditor.selectedConnKey,
          detachedKey,
        )
      : [],
  );
  const previewPath = $derived(wireDrag ? buildPreviewWirePath(wireDrag) : null);
  const gridStyle = $derived(blueprintGridStyle(camera));

  const EMPTY_SET: ReadonlySet<string> = new Set();

  function clientToLocal(clientX: number, clientY: number): { sx: number; sy: number } {
    const rect = viewportEl?.getBoundingClientRect();
    if (!rect) return { sx: 0, sy: 0 };
    return { sx: clientX - rect.left, sy: clientY - rect.top };
  }

  const pointerHost: CanvasPointerHost = {
    clientToLocal,
    getActiveGroup: () => activeGroup,
    getLayoutNodes: () => layoutNodes,
    getLayoutMap: () => layoutMap,
    setPanning: (active) => { panning = active; },
    setMarquee: (rect) => { marqueeScreen = rect; },
    getWireDrag: () => wireDrag,
    setWireDrag: (drag) => { wireDrag = drag; },
    requestFocus: () => onRequestFocus?.(),
  };

  /** 居中适配全部节点至当前画布视口（供 `Home` 快捷键与工具栏按钮调用）。 */
  export function frameAll(): void {
    if (!activeGroup || !viewportEl) return;
    const rects = collectNodeRects(activeGroup.nodes, positions);
    if (rects.length === 0) return;
    nodeEditor.setCamera(
      fitRectsInViewport(rects, viewportEl.clientWidth, viewportEl.clientHeight, 56),
    );
  }

  /** 居中聚焦当前选中节点（无选中时回退为全览适配，供 `F` 快捷键调用）。 */
  export function frameSelection(): void {
    if (!activeGroup || !viewportEl) return;
    const ids = nodeEditor.selectedNodeIds;
    const rects = collectNodeRects(activeGroup.nodes, positions, ids.length > 0 ? ids : undefined);
    if (rects.length === 0) return;
    nodeEditor.setCamera(
      fitRectsInViewport(rects, viewportEl.clientWidth, viewportEl.clientHeight, 64),
    );
  }

  function handleCanvasPointerMove(event: PointerEvent): void {
    const { sx, sy } = clientToLocal(event.clientX, event.clientY);
    const world = screenToWorld(sx, sy, camera);
    onPointerWorldMove?.(event.clientX, event.clientY, world.x, world.y);
  }

  function handleWheel(event: WheelEvent): void {
    event.preventDefault();
    const { sx, sy } = clientToLocal(event.clientX, event.clientY);
    const factor = Math.exp(-event.deltaY * 0.0014);
    nodeEditor.setCamera(zoomCameraAtPoint(camera, sx, sy, factor));
  }

  function handleCanvasPointerDown(event: PointerEvent): void {
    if (event.button === 1 || event.button === 2 || (event.button === 0 && event.altKey)) {
      beginCanvasPan(pointerHost, event);
      return;
    }
    if (event.button === 0) beginCanvasMarquee(pointerHost, event);
  }

  function handleCardClick(node: GraphNodeDto, event: MouseEvent): void {
    event.stopPropagation();
    onRequestFocus?.();
    if (event.shiftKey) {
      nodeEditor.toggleNodeSelection(node.id);
    } else if (!nodeEditor.isNodeSelected(node.id) || nodeEditor.selectedNodeIds.length > 1) {
      nodeEditor.selectNodes([node.id]);
    }
  }

  function handleCardDblClick(node: GraphNodeDto): void {
    if (node.type_id === 'node.group' && node.group_ref) {
      void nodeEditor.enterGroup(node.group_ref, { label: node.label });
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="node-canvas"
  class:panning
  bind:this={viewportEl}
  style={gridStyle}
  onpointerdown={handleCanvasPointerDown}
  onpointermove={handleCanvasPointerMove}
  onwheel={handleWheel}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#if nodeEditor.loadingGroup && !activeGroup}
    <div class="canvas-status mono">{daw.t('nodes.loading')}</div>
  {:else if activeGroup}
    <div
      class="world-stage"
      style:transform={`translate(${camera.tx}px, ${camera.ty}px) scale(${camera.zoom})`}
    >
      <svg class="canvas-svg">
        <g class="zones-layer">
          {#each repeatFrames as frame (frame.zoneId)}
            <RepeatZoneFrame {frame} />
          {/each}
        </g>

        <g class="wires-layer">
          {#each renderedWires as wire (wire.key)}
            {#if wire.selected}
              <path
                d={wire.path}
                stroke="rgba(47, 95, 208, 0.24)"
                stroke-width="7"
                fill="none"
                pointer-events="none"
              />
            {/if}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <path
              d={wire.path}
              stroke="transparent"
              stroke-width="14"
              fill="none"
              class="wire-hit"
              onpointerdown={(e) => e.stopPropagation()}
              onclick={(e) => {
                e.stopPropagation();
                onRequestFocus?.();
                nodeEditor.selectConnection(wire.key);
              }}
            />
            <path
              d={wire.path}
              stroke={wire.selected ? '#2f5fd0' : wire.color}
              stroke-width={wire.selected ? 3 : 2}
              stroke-dasharray={wire.muted ? '6 4' : undefined}
              opacity={wire.muted ? 0.45 : 0.92}
              fill="none"
              pointer-events="none"
            />
          {/each}

          {#if wireDrag && previewPath}
            <path
              d={previewPath}
              stroke={SOCKET_COLORS[wireDrag.anchorSocketType]}
              stroke-width={wireDrag.hoverTarget?.compatible ? 3 : 2.2}
              stroke-dasharray={wireDrag.hoverTarget?.compatible ? undefined : '5 4'}
              fill="none"
              pointer-events="none"
            />
          {/if}
        </g>
      </svg>

      <div class="nodes-layer">
        {#each activeGroup.nodes as node (node.id)}
          {@const pos = positions[node.id] ?? { x: 48, y: 48 }}
          <NodeCard
            {node}
            {pos}
            selected={nodeEditor.isNodeSelected(node.id)}
            connectedInputPorts={connectedInputs.get(node.id) ?? EMPTY_SET}
            {wireDrag}
            assetName={node.asset_ref ? (assetNameMap.get(node.asset_ref) ?? node.asset_ref) : null}
            onHeaderPointerDown={(n, e) => beginNodeDrag(pointerHost, n, e)}
            onCardClick={handleCardClick}
            onCardDblClick={handleCardDblClick}
            onSocketPointerDown={(n, p, dir, e) => beginWireDrag(pointerHost, n, p, dir, e)}
          />
        {/each}
      </div>
    </div>
  {/if}

  {#if marqueeScreen}
    <div
      class="marquee-box"
      style:left={`${marqueeScreen.x}px`}
      style:top={`${marqueeScreen.y}px`}
      style:width={`${marqueeScreen.width}px`}
      style:height={`${marqueeScreen.height}px`}
    ></div>
  {/if}

  <button
    type="button"
    class="zoom-pill mono"
    title={daw.t('nodes.fitView')}
    onpointerdown={(e) => e.stopPropagation()}
    onclick={() => frameAll()}
  >
    {Math.round(camera.zoom * 100)}%
  </button>
</div>

<style>
  .node-canvas {
    position: relative;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background-color: var(--paper);
    background-image:
      radial-gradient(circle, #bec6d2 1.05px, transparent 1.05px),
      linear-gradient(to right, rgba(141, 152, 168, 0.14) 1px, transparent 1px),
      linear-gradient(to bottom, rgba(141, 152, 168, 0.14) 1px, transparent 1px);
    cursor: default;
    touch-action: none;
  }

  .node-canvas.panning { cursor: grabbing; }
  .world-stage { position: absolute; left: 0; top: 0; transform-origin: 0 0; will-change: transform; }
  .canvas-svg { position: absolute; left: 0; top: 0; width: 1px; height: 1px; overflow: visible; pointer-events: none; }
  .wire-hit { pointer-events: stroke; cursor: pointer; }
  .nodes-layer { position: absolute; left: 0; top: 0; }

  .marquee-box {
    position: absolute;
    border: 1px solid var(--blue);
    background: rgba(47, 95, 208, 0.12);
    pointer-events: none;
    z-index: 20;
  }

  .canvas-status {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--muted);
    font-size: 11px;
  }

  .zoom-pill {
    position: absolute;
    right: 10px;
    bottom: 10px;
    z-index: 15;
    padding: 2px 7px;
    font-size: 10px;
    background: rgba(255, 255, 255, 0.88);
    border: 1px solid var(--line);
    color: var(--muted);
  }
</style>
