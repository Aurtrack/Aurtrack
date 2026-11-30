// 节点图确定性自动布局引擎（坐标分配、重复区防重叠分带与用户坐标增量合并）。
// 零 Svelte/DOM/Tauri 依赖，任何输入顺序下均生成 100% 可复现的无重叠坐标。

import {
  NODE_WIDTH,
  REPEAT_FRAME_PAD_BOTTOM,
  REPEAT_FRAME_PAD_TOP,
  computeNodeHeight,
  findRepeatZoneMembers,
  getNodeRect,
  rectsIntersect,
  type RepeatZoneMembership,
} from './geometry';
import {
  assignColumns,
  buildLayoutAdjacency,
  compareNodeId,
  deterministicTopoOrder,
  orderColumnsByBarycenter,
} from './layoutLayering';
import type { ConnectionLayoutInput, NodeLayoutInput, NodePosition, Rect } from './types';

const COLUMN_GAP_X = 96;
const COLUMN_PITCH_X = NODE_WIDTH + COLUMN_GAP_X;
const ROW_GAP_Y = 32;
const REPEAT_ZONE_BAND_GAP_Y = 48;
const MERGE_CLEARANCE = 16;
const START_X = 48;
const START_Y = 48;

interface PlacedZoneBand {
  minCol: number;
  maxCol: number;
  frameBottom: number;
}

function isValidPosition(pos: NodePosition | undefined): pos is NodePosition {
  return pos !== undefined && Number.isFinite(pos.x) && Number.isFinite(pos.y);
}

function inflateRect(rect: Rect, margin: number): Rect {
  return {
    x: rect.x - margin,
    y: rect.y - margin,
    width: rect.width + margin * 2,
    height: rect.height + margin * 2,
  };
}

function layoutWithoutRepeatZones(
  columns: Map<number, string[]>,
  colKeys: readonly number[],
  nodeMap: Map<string, NodeLayoutInput>,
): Record<string, NodePosition> {
  const colHeights = new Map<number, number>();
  let maxColHeight = 0;

  for (const c of colKeys) {
    const ids = columns.get(c) ?? [];
    let total = 0;
    ids.forEach((id, idx) => {
      const node = nodeMap.get(id);
      if (node) total += computeNodeHeight(node) + (idx > 0 ? ROW_GAP_Y : 0);
    });
    colHeights.set(c, total);
    maxColHeight = Math.max(maxColHeight, total);
  }

  const positions: Record<string, NodePosition> = {};
  for (const c of colKeys) {
    const ids = columns.get(c) ?? [];
    const x = START_X + c * COLUMN_PITCH_X;
    let y = START_Y + Math.round((maxColHeight - (colHeights.get(c) ?? 0)) / 2);
    for (const id of ids) {
      const node = nodeMap.get(id);
      if (!node) continue;
      positions[id] = { x, y };
      y += computeNodeHeight(node) + ROW_GAP_Y;
    }
  }
  return positions;
}

/**
 * 确定性计算整张节点图的无重叠坐标：
 * - Kahn 拓扑分层 + 边界锚定（入口第 0 列，输出最终列）；
 * - 双向重心排序最小化连线交叉；
 * - 重复区独占垂直带，保证 `RepeatZoneFrame` 外框绝不遮挡任何无关节点。
 */
export function computeAutoLayout(
  nodes: readonly NodeLayoutInput[],
  connections: readonly ConnectionLayoutInput[],
): Record<string, NodePosition> {
  if (nodes.length === 0) return {};

  const sortedNodes = [...nodes].sort((a, b) => compareNodeId(a.id, b.id));
  const nodeMap = new Map(sortedNodes.map((node) => [node.id, node]));
  const zones = findRepeatZoneMembers(sortedNodes, connections);
  const { outgoing, incoming, portEdges } = buildLayoutAdjacency(sortedNodes, connections, zones);
  const topoOrder = deterministicTopoOrder(sortedNodes, outgoing, incoming);
  const col = assignColumns(sortedNodes, topoOrder, outgoing, zones);
  const columns = orderColumnsByBarycenter(sortedNodes, col, portEdges);
  const colKeys = [...columns.keys()].sort((a, b) => a - b);

  // 选取顶层重复区分带（存在嵌套重复区时由外层统一承载）。
  const sortedZones = [...zones].sort((a, b) => {
    const diff = b.memberNodeIds.length - a.memberNodeIds.length;
    return diff !== 0 ? diff : compareNodeId(a.zoneId, b.zoneId);
  });
  const nodeToBand = new Map<string, string>();
  const topLevelZones: RepeatZoneMembership[] = [];
  for (const zone of sortedZones) {
    if (zone.memberNodeIds.some((id) => nodeToBand.has(id))) continue;
    topLevelZones.push(zone);
    for (const id of zone.memberNodeIds) nodeToBand.set(id, zone.zoneId);
  }

  if (topLevelZones.length === 0) {
    return layoutWithoutRepeatZones(columns, colKeys, nodeMap);
  }

  const positions: Record<string, NodePosition> = {};
  const outsideBottomByCol = new Map<number, number>();

  for (const c of colKeys) {
    const outsideIds = (columns.get(c) ?? []).filter((id) => !nodeToBand.has(id));
    if (outsideIds.length === 0) continue;
    const x = START_X + c * COLUMN_PITCH_X;
    let y = START_Y;
    for (const id of outsideIds) {
      const node = nodeMap.get(id);
      if (!node) continue;
      positions[id] = { x, y };
      const bottom = y + computeNodeHeight(node);
      outsideBottomByCol.set(c, bottom);
      y = bottom + ROW_GAP_Y;
    }
  }

  const placedBands: PlacedZoneBand[] = [];
  for (const zone of topLevelZones) {
    let minCol = Infinity;
    let maxCol = -Infinity;
    for (const id of zone.memberNodeIds) {
      const c = col.get(id) ?? 0;
      minCol = Math.min(minCol, c);
      maxCol = Math.max(maxCol, c);
    }

    let floorY = -Infinity;
    for (let c = minCol; c <= maxCol; c += 1) {
      const outsideBottom = outsideBottomByCol.get(c);
      if (outsideBottom !== undefined) floorY = Math.max(floorY, outsideBottom);
    }
    for (const band of placedBands) {
      if (minCol <= band.maxCol && maxCol >= band.minCol) {
        floorY = Math.max(floorY, band.frameBottom);
      }
    }

    const bandStartY =
      floorY === -Infinity
        ? START_Y + REPEAT_FRAME_PAD_TOP
        : floorY + REPEAT_ZONE_BAND_GAP_Y + REPEAT_FRAME_PAD_TOP;

    let maxMemberBottom = bandStartY;
    for (let c = minCol; c <= maxCol; c += 1) {
      const memberIds = (columns.get(c) ?? []).filter((id) => nodeToBand.get(id) === zone.zoneId);
      if (memberIds.length === 0) continue;
      const x = START_X + c * COLUMN_PITCH_X;
      let y = bandStartY;
      for (const id of memberIds) {
        const node = nodeMap.get(id);
        if (!node) continue;
        positions[id] = { x, y };
        const bottom = y + computeNodeHeight(node);
        maxMemberBottom = Math.max(maxMemberBottom, bottom);
        y = bottom + ROW_GAP_Y;
      }
    }

    placedBands.push({
      minCol,
      maxCol,
      frameBottom: maxMemberBottom + REPEAT_FRAME_PAD_BOTTOM,
    });
  }

  return positions;
}

/**
 * 合并已保存的用户坐标与自动布局坐标：
 * 严格保留 `saved` 中的合法有限坐标，仅对缺失或非法坐标的新节点回填自动布局并自动避让重叠。
 */
export function mergeWithAutoLayout(
  nodes: readonly NodeLayoutInput[],
  connections: readonly ConnectionLayoutInput[],
  saved: Record<string, NodePosition> | undefined,
): Record<string, NodePosition> {
  if (nodes.length === 0) return {};
  if (!saved || Object.keys(saved).length === 0) {
    return computeAutoLayout(nodes, connections);
  }

  const autoPositions = computeAutoLayout(nodes, connections);
  const sortedNodes = [...nodes].sort((a, b) => compareNodeId(a.id, b.id));
  const result: Record<string, NodePosition> = {};
  const occupied: Rect[] = [];
  const missingNodes: NodeLayoutInput[] = [];

  for (const node of sortedNodes) {
    const existing = saved[node.id];
    if (isValidPosition(existing)) {
      const copy: NodePosition = { x: existing.x, y: existing.y };
      result[node.id] = copy;
      occupied.push(getNodeRect(node, copy));
    } else {
      missingNodes.push(node);
    }
  }

  for (const node of missingNodes) {
    const fallback = autoPositions[node.id] ?? { x: START_X, y: START_Y };
    const candidate: NodePosition = { x: fallback.x, y: fallback.y };

    // 若自动布局落点与已摆放节点冲突，沿 Y 轴向下步进避让直至完全无重叠。
    let placed = false;
    while (!placed) {
      const candidateRect = getNodeRect(node, candidate);
      let blocker: Rect | null = null;
      for (const rect of occupied) {
        if (rectsIntersect(candidateRect, inflateRect(rect, MERGE_CLEARANCE))) {
          blocker = rect;
          break;
        }
      }
      if (!blocker) placed = true;
      else candidate.y = blocker.y + blocker.height + ROW_GAP_Y;
    }

    result[node.id] = candidate;
    occupied.push(getNodeRect(node, candidate));
  }

  return result;
}
