// 节点画布指针交互控制器：平移、框选、多节点 60fps 拖拽与端口连线拔插重连（与视图层解耦）。

import type { GraphNodeDto, NodeGroupDetailDto, PortSpecDto } from '../../lib/bindings';
import {
  getNodeRect,
  getPortAnchor,
  normalizeRect,
  rectsIntersect,
  screenToWorld,
} from '../../lib/nodes/geometry';
import type { NodeLayoutInput, NodePosition, Rect } from '../../lib/nodes/types';
import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
import { toSocketType } from '../../lib/stores/nodeEditorOps';
import { resolveWireDropTarget } from './nodeCanvasHelpers';
import { findNodePort, type WireDragState } from './nodeUiHelpers';

export interface CanvasPointerHost {
  clientToLocal: (clientX: number, clientY: number) => { sx: number; sy: number };
  getActiveGroup: () => NodeGroupDetailDto | null;
  getLayoutNodes: () => NodeLayoutInput[];
  getLayoutMap: () => Map<string, NodeLayoutInput>;
  setPanning: (active: boolean) => void;
  setMarquee: (rect: Rect | null) => void;
  getWireDrag: () => WireDragState | null;
  setWireDrag: (drag: WireDragState | null) => void;
  requestFocus: () => void;
}

/** 启动画布平移拖拽（中键、右键或 Alt+左键）。 */
export function beginCanvasPan(host: CanvasPointerHost, event: PointerEvent): void {
  event.preventDefault();
  host.requestFocus();
  host.setPanning(true);
  let lastX = event.clientX;
  let lastY = event.clientY;

  const onMove = (moveEvent: PointerEvent): void => {
    const dx = moveEvent.clientX - lastX;
    const dy = moveEvent.clientY - lastY;
    lastX = moveEvent.clientX;
    lastY = moveEvent.clientY;
    const cur = nodeEditor.camera;
    nodeEditor.setCamera({ tx: cur.tx + dx, ty: cur.ty + dy, zoom: cur.zoom });
  };
  const onUp = (): void => {
    host.setPanning(false);
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onUp);
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onUp);
}

/** 启动空白画布左键框选（支持 Shift 增量并集）。 */
export function beginCanvasMarquee(host: CanvasPointerHost, event: PointerEvent): void {
  event.preventDefault();
  host.requestFocus();
  nodeEditor.closeAddMenu();
  const startLocal = host.clientToLocal(event.clientX, event.clientY);
  const additive = event.shiftKey;
  const baseSelection = additive ? [...nodeEditor.selectedNodeIds] : [];
  if (!additive) nodeEditor.clearSelection();

  const onMove = (moveEvent: PointerEvent): void => {
    const curLocal = host.clientToLocal(moveEvent.clientX, moveEvent.clientY);
    if (Math.hypot(curLocal.sx - startLocal.sx, curLocal.sy - startLocal.sy) < 4) return;
    const sRect = normalizeRect(startLocal.sx, startLocal.sy, curLocal.sx, curLocal.sy);
    host.setMarquee(sRect);

    const w1 = screenToWorld(sRect.x, sRect.y, nodeEditor.camera);
    const w2 = screenToWorld(sRect.x + sRect.width, sRect.y + sRect.height, nodeEditor.camera);
    const worldBox = normalizeRect(w1.x, w1.y, w2.x, w2.y);

    const hits = new Set(baseSelection);
    for (const ln of host.getLayoutNodes()) {
      const pos = nodeEditor.positions[ln.id];
      if (pos && rectsIntersect(worldBox, getNodeRect(ln, pos))) hits.add(ln.id);
    }
    nodeEditor.selectNodes([...hits]);
  };

  const onUp = (): void => {
    host.setMarquee(null);
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onUp);
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onUp);
}

/** 启动节点标题栏拖拽（同步平移全部已选节点，纯本地坐标更新并在松手时持久化）。 */
export function beginNodeDrag(
  host: CanvasPointerHost,
  node: GraphNodeDto,
  event: PointerEvent,
): void {
  if (event.button === 1 || event.button === 2 || (event.button === 0 && event.altKey)) {
    event.stopPropagation();
    beginCanvasPan(host, event);
    return;
  }
  if (event.button !== 0) return;
  event.stopPropagation();
  event.preventDefault();
  host.requestFocus();
  nodeEditor.closeAddMenu();

  const hadMulti = !event.shiftKey && nodeEditor.isNodeSelected(node.id) && nodeEditor.selectedNodeIds.length > 1;
  if (event.shiftKey) nodeEditor.toggleNodeSelection(node.id);
  else if (!nodeEditor.isNodeSelected(node.id)) nodeEditor.selectNodes([node.id]);

  const dragIds = nodeEditor.isNodeSelected(node.id) ? [...nodeEditor.selectedNodeIds] : [node.id];
  const startPositions: Record<string, NodePosition> = {};
  for (const id of dragIds) {
    const p = nodeEditor.positions[id];
    if (p) startPositions[id] = { x: p.x, y: p.y };
  }
  const startX = event.clientX;
  const startY = event.clientY;
  let moved = false;
  let latestUpdates: Record<string, NodePosition> = {};

  const onMove = (moveEvent: PointerEvent): void => {
    const dx = (moveEvent.clientX - startX) / nodeEditor.camera.zoom;
    const dy = (moveEvent.clientY - startY) / nodeEditor.camera.zoom;
    if (!moved && Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) < 2) return;
    moved = true;
    const updates: Record<string, NodePosition> = {};
    for (const [id, orig] of Object.entries(startPositions)) {
      updates[id] = { x: Math.round(orig.x + dx), y: Math.round(orig.y + dy) };
    }
    latestUpdates = updates;
    nodeEditor.setNodePositions(updates, false);
  };

  const onUp = (): void => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onUp);
    if (moved && Object.keys(latestUpdates).length > 0) {
      nodeEditor.setNodePositions(latestUpdates, true);
    } else if (!moved && hadMulti) {
      nodeEditor.selectNodes([node.id]);
    }
  };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onUp);
}

/** 启动端口连线拖拽（支持输出→输入、输入→输出，以及单输入已连线端口 Blender 式拔出重接/断开）。 */
export function beginWireDrag(
  host: CanvasPointerHost,
  node: GraphNodeDto,
  port: PortSpecDto,
  direction: 'input' | 'output',
  event: PointerEvent,
): void {
  const activeGroup = host.getActiveGroup();
  if (event.button !== 0 || !activeGroup) return;
  event.stopPropagation();
  event.preventDefault();
  host.requestFocus();
  nodeEditor.closeAddMenu();

  const layoutMap = host.getLayoutMap();
  const positions = nodeEditor.positions;
  const local = host.clientToLocal(event.clientX, event.clientY);
  const cursorWorld = screenToWorld(local.sx, local.sy, nodeEditor.camera);

  let initialDrag: WireDragState | null = null;
  if (direction === 'input' && !port.multi_input) {
    const existing = activeGroup.connections.find((c) => c.to_node === node.id && c.to_port === port.id);
    if (existing) {
      const srcLayout = layoutMap.get(existing.from_node);
      const srcPos = positions[existing.from_node];
      const srcNode = activeGroup.nodes.find((n) => n.id === existing.from_node);
      const srcPort = srcNode ? findNodePort(srcNode, 'output', existing.from_port) : null;
      const srcAnchor =
        srcLayout && srcPos ? getPortAnchor(srcLayout, srcPos, 'output', existing.from_port) : null;
      if (srcAnchor && srcPort) {
        initialDrag = {
          mode: 'from-output',
          anchorNodeId: existing.from_node,
          anchorPortId: existing.from_port,
          anchorSocketType: toSocketType(srcPort.socket_type),
          anchorWorld: srcAnchor,
          cursorWorld,
          detachedConn: existing,
          hoverTarget: null,
        };
      }
    }
  }

  if (!initialDrag) {
    const ln = layoutMap.get(node.id);
    const pos = positions[node.id];
    const anchor = ln && pos ? getPortAnchor(ln, pos, direction, port.id) : null;
    if (!anchor) return;
    initialDrag = {
      mode: direction === 'output' ? 'from-output' : 'from-input',
      anchorNodeId: node.id,
      anchorPortId: port.id,
      anchorSocketType: toSocketType(port.socket_type),
      anchorWorld: anchor,
      cursorWorld,
      detachedConn: null,
      hoverTarget: null,
    };
  }

  host.setWireDrag(initialDrag);

  const onMove = (moveEvent: PointerEvent): void => {
    const current = host.getWireDrag();
    const group = host.getActiveGroup();
    if (!current || !group) return;
    const loc = host.clientToLocal(moveEvent.clientX, moveEvent.clientY);
    const world = screenToWorld(loc.sx, loc.sy, nodeEditor.camera);
    const hover = resolveWireDropTarget(
      moveEvent.clientX,
      moveEvent.clientY,
      world,
      current,
      group,
      host.getLayoutMap(),
      nodeEditor.positions,
      nodeEditor.camera.zoom,
    );
    host.setWireDrag({ ...current, cursorWorld: world, hoverTarget: hover });
  };

  const onUp = async (upEvent: PointerEvent): Promise<void> => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('pointercancel', onUp);

    const finalDrag = host.getWireDrag();
    const group = host.getActiveGroup();
    host.setWireDrag(null);
    if (!finalDrag || !group) return;

    const loc = host.clientToLocal(upEvent.clientX, upEvent.clientY);
    const world = screenToWorld(loc.sx, loc.sy, nodeEditor.camera);
    const target = resolveWireDropTarget(
      upEvent.clientX,
      upEvent.clientY,
      world,
      finalDrag,
      group,
      host.getLayoutMap(),
      nodeEditor.positions,
      nodeEditor.camera.zoom,
    );

    const detached = finalDrag.detachedConn;
    if (detached) {
      if (target?.compatible && target.nodeId === detached.to_node && target.portId === detached.to_port) {
        return;
      }
      await nodeEditor.disconnectPorts(detached.from_node, detached.from_port, detached.to_node, detached.to_port);
      if (target?.compatible && target.direction === 'input') {
        await nodeEditor.connectPorts(finalDrag.anchorNodeId, finalDrag.anchorPortId, target.nodeId, target.portId);
      }
      return;
    }

    if (!target?.compatible) return;
    if (finalDrag.mode === 'from-output' && target.direction === 'input') {
      await nodeEditor.connectPorts(finalDrag.anchorNodeId, finalDrag.anchorPortId, target.nodeId, target.portId);
    } else if (finalDrag.mode === 'from-input' && target.direction === 'output') {
      await nodeEditor.connectPorts(target.nodeId, target.portId, finalDrag.anchorNodeId, finalDrag.anchorPortId);
    }
  };

  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onUp);
}
