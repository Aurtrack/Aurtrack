// 节点图拓扑分层与双向重心（Barycenter）列内排序辅助模块。
// 零 Svelte/DOM/Tauri 依赖，供 `autoLayout.ts` 调用，保证 100% 确定性分层。

import type { RepeatZoneMembership } from './repeatZone';
import type { ConnectionLayoutInput, NodeLayoutInput } from './types';

const PIN_LEFT_TYPES = new Set(['group.input', 'note.input', 'audio.input']);
const PIN_RIGHT_TYPES = new Set(['group.output', 'audio.output']);

/** 带端口归一化垂直偏移的边元数据（用于同父节点多输出时的自然端口排序）。 */
export interface PortEdgeMeta {
  fromNode: string;
  toNode: string;
  fromPortFraction: number;
  toPortFraction: number;
}

/** 确定性 ASCII/UTF-16 字典序比较器（不受本地化 locale 影响）。 */
export function compareNodeId(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function addEdge(map: Map<string, Set<string>>, from: string, to: string): void {
  let set = map.get(from);
  if (!set) {
    set = new Set<string>();
    map.set(from, set);
  }
  set.add(to);
}

/** 构建含重复区虚拟偏序约束的确定性邻接表与端口排序元数据。 */
export function buildLayoutAdjacency(
  sortedNodes: readonly NodeLayoutInput[],
  connections: readonly ConnectionLayoutInput[],
  zones: readonly RepeatZoneMembership[],
): {
  outgoing: Map<string, string[]>;
  incoming: Map<string, string[]>;
  portEdges: PortEdgeMeta[];
} {
  const nodeMap = new Map(sortedNodes.map((node) => [node.id, node]));
  const outSets = new Map<string, Set<string>>();
  const inSets = new Map<string, Set<string>>();
  const portEdges: PortEdgeMeta[] = [];

  for (const conn of connections) {
    if (conn.muted || conn.from_node === conn.to_node) continue;
    const fromNode = nodeMap.get(conn.from_node);
    const toNode = nodeMap.get(conn.to_node);
    if (!fromNode || !toNode) continue;

    addEdge(outSets, conn.from_node, conn.to_node);
    addEdge(inSets, conn.to_node, conn.from_node);

    const outIdx = Math.max(0, fromNode.outputs.findIndex((p) => p.id === conn.from_port));
    const inIdx = Math.max(0, toNode.inputs.findIndex((p) => p.id === conn.to_port));
    portEdges.push({
      fromNode: conn.from_node,
      toNode: conn.to_node,
      fromPortFraction: outIdx / (fromNode.outputs.length + 1),
      toPortFraction: inIdx / (toNode.inputs.length + 1),
    });
  }

  for (const zone of zones) {
    if (zone.bodyNodeIds.length === 0) {
      addEdge(outSets, zone.inputNodeId, zone.outputNodeId);
      addEdge(inSets, zone.outputNodeId, zone.inputNodeId);
    } else {
      for (const bodyId of zone.bodyNodeIds) {
        addEdge(outSets, zone.inputNodeId, bodyId);
        addEdge(inSets, bodyId, zone.inputNodeId);
        addEdge(outSets, bodyId, zone.outputNodeId);
        addEdge(inSets, zone.outputNodeId, bodyId);
      }
    }
  }

  const outgoing = new Map<string, string[]>();
  const incoming = new Map<string, string[]>();
  for (const node of sortedNodes) {
    outgoing.set(node.id, [...(outSets.get(node.id) ?? [])].sort(compareNodeId));
    incoming.set(node.id, [...(inSets.get(node.id) ?? [])].sort(compareNodeId));
  }
  return { outgoing, incoming, portEdges };
}

/** 确定性 Kahn 拓扑排序（每步按节点 ID 字典序最小出队；遇异常环路按 ID 兜底）。 */
export function deterministicTopoOrder(
  sortedNodes: readonly NodeLayoutInput[],
  outgoing: Map<string, string[]>,
  incoming: Map<string, string[]>,
): string[] {
  const inDegree = new Map<string, number>();
  const ready: string[] = [];
  for (const node of sortedNodes) {
    const deg = (incoming.get(node.id) ?? []).length;
    inDegree.set(node.id, deg);
    if (deg === 0) ready.push(node.id);
  }
  ready.sort(compareNodeId);

  const order: string[] = [];
  const visited = new Set<string>();
  while (ready.length > 0) {
    const current = ready.shift();
    if (!current || visited.has(current)) continue;
    visited.add(current);
    order.push(current);
    for (const next of outgoing.get(current) ?? []) {
      const nextDeg = (inDegree.get(next) ?? 0) - 1;
      inDegree.set(next, nextDeg);
      if (nextDeg === 0) {
        ready.push(next);
        ready.sort(compareNodeId);
      }
    }
  }

  if (order.length < sortedNodes.length) {
    for (const node of sortedNodes) {
      if (!visited.has(node.id)) order.push(node.id);
    }
  }
  return order;
}

/** 最长路分层 + 重复区入口贴合 + 左右边界锚定 + 空列压缩。 */
export function assignColumns(
  sortedNodes: readonly NodeLayoutInput[],
  topoOrder: readonly string[],
  outgoing: Map<string, string[]>,
  zones: readonly RepeatZoneMembership[],
): Map<string, number> {
  const col = new Map<string, number>();
  for (const node of sortedNodes) col.set(node.id, 0);

  for (const u of topoOrder) {
    const uCol = col.get(u) ?? 0;
    for (const v of outgoing.get(u) ?? []) {
      if (uCol + 1 > (col.get(v) ?? 0)) col.set(v, uCol + 1);
    }
  }

  for (const zone of zones) {
    const succs = outgoing.get(zone.inputNodeId) ?? [];
    if (succs.length === 0) continue;
    let minSucc = Infinity;
    for (const succ of succs) minSucc = Math.min(minSucc, col.get(succ) ?? 0);
    const cur = col.get(zone.inputNodeId) ?? 0;
    if (Number.isFinite(minSucc) && minSucc - 1 > cur) {
      col.set(zone.inputNodeId, minSucc - 1);
    }
  }

  const leftPinned = new Set(sortedNodes.filter((n) => PIN_LEFT_TYPES.has(n.type_id)).map((n) => n.id));
  const rightPinned = new Set(sortedNodes.filter((n) => PIN_RIGHT_TYPES.has(n.type_id)).map((n) => n.id));

  if (leftPinned.size > 0) {
    for (const id of leftPinned) col.set(id, 0);
    if (sortedNodes.some((n) => !leftPinned.has(n.id) && (col.get(n.id) ?? 0) === 0)) {
      for (const n of sortedNodes) {
        if (!leftPinned.has(n.id)) col.set(n.id, (col.get(n.id) ?? 0) + 1);
      }
    }
  }

  if (rightPinned.size > 0) {
    let maxNonRight = -1;
    for (const n of sortedNodes) {
      if (!rightPinned.has(n.id)) maxNonRight = Math.max(maxNonRight, col.get(n.id) ?? 0);
    }
    for (const id of rightPinned) col.set(id, maxNonRight + 1);
  }

  const usedCols = [...new Set(col.values())].sort((a, b) => a - b);
  const remap = new Map<number, number>();
  usedCols.forEach((oldCol, idx) => remap.set(oldCol, idx));
  for (const [id, oldCol] of col) col.set(id, remap.get(oldCol) ?? 0);
  return col;
}

/** 双向重心法（Barycenter）列内排序，最小化连线交叉并按端口顺序消解并列。 */
export function orderColumnsByBarycenter(
  sortedNodes: readonly NodeLayoutInput[],
  col: Map<string, number>,
  portEdges: readonly PortEdgeMeta[],
): Map<number, string[]> {
  const columns = new Map<number, string[]>();
  let maxCol = 0;
  for (const node of sortedNodes) {
    const c = col.get(node.id) ?? 0;
    maxCol = Math.max(maxCol, c);
    let bucket = columns.get(c);
    if (!bucket) {
      bucket = [];
      columns.set(c, bucket);
    }
    bucket.push(node.id);
  }

  const incomingEdges = new Map<string, PortEdgeMeta[]>();
  const outgoingEdges = new Map<string, PortEdgeMeta[]>();
  for (const edge of portEdges) {
    if ((col.get(edge.fromNode) ?? 0) >= (col.get(edge.toNode) ?? 0)) continue;
    const inList = incomingEdges.get(edge.toNode) ?? [];
    inList.push(edge);
    incomingEdges.set(edge.toNode, inList);
    const outList = outgoingEdges.get(edge.fromNode) ?? [];
    outList.push(edge);
    outgoingEdges.set(edge.fromNode, outList);
  }

  const rank = new Map<string, number>();
  for (const ids of columns.values()) ids.forEach((id, i) => rank.set(id, i));

  const sortCol = (c: number, dir: 'forward' | 'backward'): void => {
    const ids = columns.get(c);
    if (!ids || ids.length <= 1) return;
    const weights = new Map<string, number>();
    for (const id of ids) {
      const edges = dir === 'forward' ? incomingEdges.get(id) : outgoingEdges.get(id);
      if (!edges || edges.length === 0) {
        weights.set(id, rank.get(id) ?? 0);
        continue;
      }
      let sum = 0;
      for (const e of edges) {
        sum +=
          dir === 'forward'
            ? (rank.get(e.fromNode) ?? 0) + e.fromPortFraction
            : (rank.get(e.toNode) ?? 0) + e.toPortFraction;
      }
      weights.set(id, sum / edges.length);
    }
    ids.sort((a, b) => {
      const diff = (weights.get(a) ?? 0) - (weights.get(b) ?? 0);
      return Math.abs(diff) > 1e-6 ? diff : compareNodeId(a, b);
    });
    ids.forEach((id, i) => rank.set(id, i));
  };

  for (let pass = 0; pass < 2; pass += 1) {
    for (let c = 1; c <= maxCol; c += 1) sortCol(c, 'forward');
    for (let c = maxCol - 1; c >= 0; c -= 1) sortCol(c, 'backward');
  }
  return columns;
}
