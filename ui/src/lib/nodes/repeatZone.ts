// 重复区（Repeat Zone）拓扑成员识别与画布边框计算纯函数。
// 零 Svelte/DOM/Tauri 依赖，供 `geometry.ts` 与 `autoLayout.ts` 共用。

import {
  NODE_BODY_PAD_Y,
  NODE_HEADER_HEIGHT,
  NODE_WIDTH,
  PORT_ROW_HEIGHT,
  type ConnectionLayoutInput,
  type NodeLayoutInput,
  type NodePosition,
  type Rect,
} from './types';

/** 重复区（Repeat Zone）蓝图外框四周留白（px）。 */
export const REPEAT_FRAME_PAD_X = 24;
export const REPEAT_FRAME_PAD_TOP = 36;
export const REPEAT_FRAME_PAD_BOTTOM = 20;

const ZONE_REPEAT_INPUT_TYPE = 'zone.repeat.input';
const ZONE_REPEAT_OUTPUT_TYPE = 'zone.repeat.output';

/** 重复区配对与内部成员分析结果（纯拓扑，供外框与自动布局共享）。 */
export interface RepeatZoneMembership {
  zoneId: string;
  iterations: number;
  inputNodeId: string;
  outputNodeId: string;
  bodyNodeIds: string[];
  memberNodeIds: string[];
}

/** 重复区在画布世界坐标系下的带留白边框描述。 */
export interface RepeatZoneFrameBox {
  zoneId: string;
  iterations: number;
  inputNodeId: string;
  outputNodeId: string;
  memberNodeIds: string[];
  rect: Rect;
}

function compareId(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function pushToBucket(map: Map<string, string[]>, key: string, value: string): void {
  let list = map.get(key);
  if (!list) {
    list = [];
    map.set(key, list);
  }
  list.push(value);
}

function bfsUntilStop(
  startId: string,
  stopId: string,
  adjacency: Map<string, string[]>,
): Set<string> {
  const visited = new Set<string>([startId]);
  const queue: string[] = [startId];
  while (queue.length > 0) {
    const current = queue.shift();
    if (!current || current === stopId) continue;
    for (const next of adjacency.get(current) ?? []) {
      if (!visited.has(next)) {
        visited.add(next);
        queue.push(next);
      }
    }
  }
  return visited;
}

function nodeHeightOf(node: NodeLayoutInput): number {
  const totalRows = Math.max(1, node.outputs.length + node.inputs.length);
  return NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y * 2 + totalRows * PORT_ROW_HEIGHT;
}

/**
 * 识别图中全部成对重复区（`zone.repeat.input` + `zone.repeat.output`），
 * 沿活跃连线取「从入口前向可达 ∩ 可反向抵达出口」的精确内部体节点集合。
 */
export function findRepeatZoneMembers(
  nodes: readonly NodeLayoutInput[],
  connections: readonly ConnectionLayoutInput[],
): RepeatZoneMembership[] {
  const nodeIds = new Set(nodes.map((node) => node.id));
  const inputsByZone = new Map<string, NodeLayoutInput>();
  const outputsByZone = new Map<string, NodeLayoutInput>();

  for (const node of nodes) {
    const zoneId = node.repeat_zone?.zone_id;
    if (!zoneId) continue;
    if (node.type_id === ZONE_REPEAT_INPUT_TYPE) inputsByZone.set(zoneId, node);
    else if (node.type_id === ZONE_REPEAT_OUTPUT_TYPE) outputsByZone.set(zoneId, node);
  }
  if (inputsByZone.size === 0 || outputsByZone.size === 0) return [];

  const outgoing = new Map<string, string[]>();
  const incoming = new Map<string, string[]>();
  for (const conn of connections) {
    if (conn.muted || conn.from_node === conn.to_node) continue;
    if (!nodeIds.has(conn.from_node) || !nodeIds.has(conn.to_node)) continue;
    pushToBucket(outgoing, conn.from_node, conn.to_node);
    pushToBucket(incoming, conn.to_node, conn.from_node);
  }

  const zoneIds = [...inputsByZone.keys()]
    .filter((zoneId) => outputsByZone.has(zoneId))
    .sort(compareId);

  const results: RepeatZoneMembership[] = [];
  for (const zoneId of zoneIds) {
    const inputNode = inputsByZone.get(zoneId);
    const outputNode = outputsByZone.get(zoneId);
    if (!inputNode || !outputNode) continue;

    const forward = bfsUntilStop(inputNode.id, outputNode.id, outgoing);
    const backward = bfsUntilStop(outputNode.id, inputNode.id, incoming);
    const memberSet = new Set<string>([inputNode.id, outputNode.id]);
    for (const id of forward) {
      if (backward.has(id)) memberSet.add(id);
    }

    const memberNodeIds = [...memberSet].sort(compareId);
    const bodyNodeIds = memberNodeIds.filter(
      (id) => id !== inputNode.id && id !== outputNode.id,
    );
    const rawIter = inputNode.repeat_zone?.iterations ?? outputNode.repeat_zone?.iterations ?? 1;
    const iterations = Number.isFinite(rawIter) ? Math.max(1, Math.round(rawIter)) : 1;

    results.push({
      zoneId,
      iterations,
      inputNodeId: inputNode.id,
      outputNodeId: outputNode.id,
      bodyNodeIds,
      memberNodeIds,
    });
  }
  return results;
}

/** 计算图中全部成对重复区的世界坐标外框（含标题留白与内部节点成员清单）。 */
export function computeRepeatZoneFrames(
  nodes: readonly NodeLayoutInput[],
  connections: readonly ConnectionLayoutInput[],
  positions: Record<string, NodePosition>,
): RepeatZoneFrameBox[] {
  const nodeMap = new Map(nodes.map((node) => [node.id, node]));
  const memberships = findRepeatZoneMembers(nodes, connections);
  const frames: RepeatZoneFrameBox[] = [];

  for (const zone of memberships) {
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    let foundAny = false;

    for (const id of zone.memberNodeIds) {
      const node = nodeMap.get(id);
      const pos = positions[id];
      if (!node || !pos || !Number.isFinite(pos.x) || !Number.isFinite(pos.y)) continue;
      minX = Math.min(minX, pos.x);
      minY = Math.min(minY, pos.y);
      maxX = Math.max(maxX, pos.x + NODE_WIDTH);
      maxY = Math.max(maxY, pos.y + nodeHeightOf(node));
      foundAny = true;
    }
    if (!foundAny) continue;

    frames.push({
      zoneId: zone.zoneId,
      iterations: zone.iterations,
      inputNodeId: zone.inputNodeId,
      outputNodeId: zone.outputNodeId,
      memberNodeIds: zone.memberNodeIds,
      rect: {
        x: minX - REPEAT_FRAME_PAD_X,
        y: minY - REPEAT_FRAME_PAD_TOP,
        width: maxX - minX + REPEAT_FRAME_PAD_X * 2,
        height: maxY - minY + REPEAT_FRAME_PAD_TOP + REPEAT_FRAME_PAD_BOTTOM,
      },
    });
  }
  return frames;
}
