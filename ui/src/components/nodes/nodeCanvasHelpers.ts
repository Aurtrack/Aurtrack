// 节点画布渲染与命中计算的纯辅助工具：
// 负责连线 SVG 路径组装、端口磁吸命中解析、节点包围盒集合计算与蓝图点阵网格参数计算。

import type { GraphConnectionDto, GraphNodeDto, NodeGroupDetailDto } from '../../lib/bindings';
import { SOCKET_COLORS, connectionKey, isSocketCompatible } from '../../lib/nodes/compatibility';
import {
  buildBezierPath,
  getNodeRect,
  getPortAnchor,
  type Point2D,
} from '../../lib/nodes/geometry';
import type { CameraState, NodeLayoutInput, NodePosition, Rect, SocketType } from '../../lib/nodes/types';
import { toLayoutNodes, toSocketType } from '../../lib/stores/nodeEditorOps';
import type { WireDragState } from './nodeUiHelpers';

export interface RenderedWire {
  key: string;
  conn: GraphConnectionDto;
  path: string;
  color: string;
  muted: boolean;
  selected: boolean;
}

export interface SocketHitTarget {
  nodeId: string;
  portId: string;
  direction: 'input' | 'output';
  compatible: boolean;
  anchorWorld: Point2D;
}

/** 构造已连线输入端口索引（`nodeId -> Set<portId>`），用于内联控件显隐与单输入重接判断。 */
export function buildConnectedInputsMap(
  connections: readonly GraphConnectionDto[],
  excludeKey?: string | null,
): Map<string, Set<string>> {
  const map = new Map<string, Set<string>>();
  for (const conn of connections) {
    if (excludeKey && connectionKey(conn) === excludeKey) continue;
    let set = map.get(conn.to_node);
    if (!set) {
      set = new Set<string>();
      map.set(conn.to_node, set);
    }
    set.add(conn.to_port);
  }
  return map;
}

/** 根据当前节点组快照与坐标表构造全部 SVG 三次贝塞尔连线渲染项。 */
export function buildRenderedWires(
  group: NodeGroupDetailDto,
  layoutNodes: readonly NodeLayoutInput[],
  positions: Record<string, NodePosition>,
  selectedConnKey: string | null,
  excludeConnKey: string | null,
): RenderedWire[] {
  const layoutMap = new Map(layoutNodes.map((n) => [n.id, n]));
  const nodeMap = new Map(group.nodes.map((n) => [n.id, n]));
  const wires: RenderedWire[] = [];

  for (const conn of group.connections) {
    const key = connectionKey(conn);
    if (excludeConnKey && key === excludeConnKey) continue;
    const fromLayout = layoutMap.get(conn.from_node);
    const toLayout = layoutMap.get(conn.to_node);
    const fromPos = positions[conn.from_node];
    const toPos = positions[conn.to_node];
    if (!fromLayout || !toLayout || !fromPos || !toPos) continue;

    const p1 = getPortAnchor(fromLayout, fromPos, 'output', conn.from_port);
    const p2 = getPortAnchor(toLayout, toPos, 'input', conn.to_port);
    if (!p1 || !p2) continue;

    const srcPort = nodeMap.get(conn.from_node)?.outputs.find((p) => p.id === conn.from_port);
    const st: SocketType = srcPort ? toSocketType(srcPort.socket_type) : 'control';
    wires.push({
      key,
      conn,
      path: buildBezierPath(p1.x, p1.y, p2.x, p2.y),
      color: SOCKET_COLORS[st],
      muted: conn.muted,
      selected: key === selectedConnKey,
    });
  }
  return wires;
}

/** 计算拖拽连线预览贝塞尔路径（始终保持左出右进流向）。 */
export function buildPreviewWirePath(drag: WireDragState): string {
  const end = drag.hoverTarget?.compatible ? drag.hoverTarget.anchorWorld : drag.cursorWorld;
  if (drag.mode === 'from-output') {
    return buildBezierPath(drag.anchorWorld.x, drag.anchorWorld.y, end.x, end.y);
  }
  return buildBezierPath(end.x, end.y, drag.anchorWorld.x, drag.anchorWorld.y);
}

/**
 * 解析连线拖拽光标下的目标端口（先检查 DOM 精确命中，再按屏幕距离磁吸到最近兼容端口）。
 */
export function resolveWireDropTarget(
  clientX: number,
  clientY: number,
  cursorWorld: Point2D,
  drag: WireDragState,
  group: NodeGroupDetailDto,
  layoutMap: Map<string, NodeLayoutInput>,
  positions: Record<string, NodePosition>,
  zoom: number,
): SocketHitTarget | null {
  const wantDir: 'input' | 'output' = drag.mode === 'from-output' ? 'input' : 'output';

  // 1. DOM 精确命中（支持直接在端口按钮上落点）
  const el = document.elementFromPoint(clientX, clientY)?.closest('[data-socket-node]') as HTMLElement | null;
  if (el) {
    const nodeId = el.dataset.socketNode;
    const portId = el.dataset.socketPort;
    const dir = el.dataset.socketDir as 'input' | 'output' | undefined;
    const rawType = el.dataset.socketType;
    if (nodeId && portId && dir === wantDir && rawType) {
      const targetType = toSocketType(rawType);
      const compatible =
        nodeId !== drag.anchorNodeId &&
        (wantDir === 'input'
          ? isSocketCompatible(drag.anchorSocketType, targetType)
          : isSocketCompatible(targetType, drag.anchorSocketType));
      const layoutNode = layoutMap.get(nodeId);
      const pos = positions[nodeId];
      const anchor = layoutNode && pos ? getPortAnchor(layoutNode, pos, wantDir, portId) : null;
      if (anchor) {
        return { nodeId, portId, direction: wantDir, compatible, anchorWorld: anchor };
      }
    }
  }

  // 2. 兼容端口磁吸半径（约 18px 屏幕半径），大幅提升高缩放/缩小时的连线手感
  const snapWorldRadius = 18 / Math.max(0.4, zoom);
  let best: SocketHitTarget | null = null;
  let bestDist = snapWorldRadius;

  for (const node of group.nodes) {
    if (node.id === drag.anchorNodeId) continue;
    const layoutNode = layoutMap.get(node.id);
    const pos = positions[node.id];
    if (!layoutNode || !pos) continue;

    const ports = wantDir === 'input' ? node.inputs : node.outputs;
    for (const port of ports) {
      const targetType = toSocketType(port.socket_type);
      const compatible =
        wantDir === 'input'
          ? isSocketCompatible(drag.anchorSocketType, targetType)
          : isSocketCompatible(targetType, drag.anchorSocketType);
      if (!compatible) continue;
      const anchor = getPortAnchor(layoutNode, pos, wantDir, port.id);
      if (!anchor) continue;
      const dist = Math.hypot(anchor.x - cursorWorld.x, anchor.y - cursorWorld.y);
      if (dist <= bestDist) {
        bestDist = dist;
        best = { nodeId: node.id, portId: port.id, direction: wantDir, compatible: true, anchorWorld: anchor };
      }
    }
  }
  return best;
}

/** 计算给定节点集合在世界坐标系下的包围盒数组（用于 `Home` / `F` 视口适配）。 */
export function collectNodeRects(
  nodes: readonly GraphNodeDto[],
  positions: Record<string, NodePosition>,
  filterIds?: readonly string[],
): Rect[] {
  const idSet = filterIds && filterIds.length > 0 ? new Set(filterIds) : null;
  const layoutNodes = toLayoutNodes(nodes);
  const rects: Rect[] = [];
  for (const node of layoutNodes) {
    if (idSet && !idSet.has(node.id)) continue;
    const pos = positions[node.id];
    if (!pos) continue;
    rects.push(getNodeRect(node, pos));
  }
  return rects;
}

/** 计算蓝图背景点阵网格随相机缩放与平移同步的 CSS 样式值。 */
export function blueprintGridStyle(camera: CameraState): string {
  const minor = Math.max(8, 24 * camera.zoom);
  const major = minor * 4;
  const tx = `${camera.tx.toFixed(1)}px`;
  const ty = `${camera.ty.toFixed(1)}px`;
  return [
    `background-size: ${minor.toFixed(2)}px ${minor.toFixed(2)}px, ${major.toFixed(2)}px ${major.toFixed(2)}px, ${major.toFixed(2)}px ${major.toFixed(2)}px`,
    `background-position: ${tx} ${ty}, ${tx} ${ty}, ${tx} ${ty}`,
  ].join('; ');
}
