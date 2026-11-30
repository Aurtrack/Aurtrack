// 节点图状态仓库的纯几何/布局辅助函数与统一命令桥接封装。
// 将非响应式纯逻辑抽离于 Svelte Runes 之外，控制单文件体量并方便单元测试。

import type {
  GraphConnectionDto,
  GraphNodeDto,
  NodeGroupDetailDto,
  PortSpecDto,
} from '../bindings';
import { computeAutoLayout } from '../nodes/autoLayout';
import { connectionKey } from '../nodes/compatibility';
import {
  SOCKET_TYPES,
  clampZoom,
  type CameraState,
  type GroupLayoutState,
  type NodeLayoutInput,
  type NodePosition,
  type PortDescriptor,
  type SocketType,
  type UiLayoutFile,
} from '../nodes/types';
import { daw } from './daw.svelte';

export const DEFAULT_CAMERA: CameraState = { tx: 60, ty: 60, zoom: 1 };

export interface AddNodeResult {
  group_id: string;
  node_id: string;
  type_id: string;
}

export interface AddRepeatZoneResult {
  group_id: string;
  zone_id: string;
  input_node_id: string;
  output_node_id: string;
  iterations: number;
}

export interface RemoveNodesResult {
  group_id: string;
  removed_node_ids: string[];
  removed_connection_count: number;
}

export interface DuplicateNodesResult {
  group_id: string;
  node_id_map: Record<string, string>;
  new_node_ids: string[];
  duplicated_connection_count: number;
}

export interface WrapSelectionResult {
  group_id: string;
  new_group_id: string;
  wrapper_node_id: string;
  name: string;
  wrapped_node_count: number;
}

export interface UnwrapNodeResult {
  group_id: string;
  unwrapped_node_id: string;
  expanded_node_ids: string[];
}

export interface RebindGroupResult {
  node_id: string;
  old_group_id: string;
  group_id: string;
  duplicated: boolean;
}

export interface DuplicateGroupResult {
  source_group_id: string;
  group_id: string;
  name: string;
  is_instrument: boolean;
}

const SOCKET_TYPE_SET = new Set<string>(SOCKET_TYPES);

/** 将后端字符串端口类型安全收敛为强类型 `SocketType`。 */
export function toSocketType(raw: string): SocketType {
  return SOCKET_TYPE_SET.has(raw) ? (raw as SocketType) : 'control';
}

function toPortDescriptor(port: PortSpecDto): PortDescriptor {
  return {
    id: port.id,
    name: port.name,
    socket_type: toSocketType(port.socket_type),
    default_value: port.default_value,
    min: port.min,
    max: port.max,
    unit: port.unit,
    multi_input: port.multi_input,
  };
}

/** 将 `GraphNodeDto[]` 适配为自动布局与几何计算所需的 `NodeLayoutInput[]`。 */
export function toLayoutNodes(nodes: readonly GraphNodeDto[]): NodeLayoutInput[] {
  return nodes.map((node) => ({
    id: node.id,
    type_id: node.type_id,
    inputs: node.inputs.map(toPortDescriptor),
    outputs: node.outputs.map(toPortDescriptor),
    repeat_zone: node.repeat_zone
      ? { zone_id: node.repeat_zone.zone_id, iterations: node.repeat_zone.iterations }
      : null,
  }));
}

/** 判断节点类型是否为不可旁通/不可封装的组边界节点。 */
export function isBoundaryNodeType(typeId: string): boolean {
  return typeId === 'group.input' || typeId === 'group.output';
}

/** 将任意异常对象格式化为适合横幅提示的可读错误信息。 */
export function formatErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim().length > 0) {
    return error.message;
  }
  const text = String(error ?? '').trim();
  return text.length > 0 ? text : '节点图操作失败';
}

/** 过滤非有限坐标，防止 NaN / Infinity 污染视图布局状态。 */
export function sanitizePositionsMap(
  updates: Record<string, NodePosition>,
): Record<string, NodePosition> {
  const clean: Record<string, NodePosition> = {};
  for (const [id, pos] of Object.entries(updates)) {
    if (id.length > 0 && pos && Number.isFinite(pos.x) && Number.isFinite(pos.y)) {
      clean[id] = { x: pos.x, y: pos.y };
    }
  }
  return clean;
}

/** 校验并钳制相机状态，保证平移有限且缩放落在安全区间。 */
export function sanitizeCamera(next: CameraState, fallback: CameraState = DEFAULT_CAMERA): CameraState {
  return {
    tx: Number.isFinite(next.tx) ? next.tx : fallback.tx,
    ty: Number.isFinite(next.ty) ? next.ty : fallback.ty,
    zoom: clampZoom(next.zoom),
  };
}

/** 计算给定节点集合的几何中心点（用于封装为子节点组时定位新节点）。 */
export function computeCentroid(
  nodeIds: readonly string[],
  positions: Record<string, NodePosition>,
): NodePosition {
  let sumX = 0;
  let sumY = 0;
  let count = 0;
  for (const id of nodeIds) {
    const pos = positions[id];
    if (pos && Number.isFinite(pos.x) && Number.isFinite(pos.y)) {
      sumX += pos.x;
      sumY += pos.y;
      count += 1;
    }
  }
  if (count === 0) return { x: 240, y: 120 };
  return { x: Math.round(sumX / count), y: Math.round(sumY / count) };
}

/**
 * 为 `group.unwrap_node` 解包展开的新节点计算相对无重叠坐标，并整体平移对齐到原封装节点位置附近。
 */
export function computeUnwrappedPositions(
  detail: NodeGroupDetailDto,
  expandedIds: readonly string[],
  anchor: NodePosition,
): Record<string, NodePosition> {
  if (expandedIds.length === 0) return {};
  const idSet = new Set(expandedIds);
  const subNodes = detail.nodes.filter((node) => idSet.has(node.id));
  if (subNodes.length === 0) return {};

  const subConns = detail.connections.filter(
    (conn) => idSet.has(conn.from_node) && idSet.has(conn.to_node),
  );
  const localLayout = computeAutoLayout(toLayoutNodes(subNodes), subConns);

  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const pos of Object.values(localLayout)) {
    minX = Math.min(minX, pos.x);
    minY = Math.min(minY, pos.y);
    maxX = Math.max(maxX, pos.x);
    maxY = Math.max(maxY, pos.y);
  }
  if (!Number.isFinite(minX) || !Number.isFinite(minY)) return {};

  const localCenterX = (minX + maxX) / 2;
  const localCenterY = (minY + maxY) / 2;
  const offsetX = Math.round(anchor.x - localCenterX);
  const offsetY = Math.round(anchor.y - localCenterY);

  const placed: Record<string, NodePosition> = {};
  for (const [id, pos] of Object.entries(localLayout)) {
    placed[id] = { x: pos.x + offsetX, y: pos.y + offsetY };
  }
  return placed;
}

/** 按稳定连接键查找当前节点组中的对应连线快照。 */
export function findConnectionByKey(
  detail: NodeGroupDetailDto | null,
  key: string | null,
): GraphConnectionDto | null {
  if (!detail || !key) return null;
  return detail.connections.find((conn) => connectionKey(conn) === key) ?? null;
}

/** 不可变更新指定节点组在 `UiLayoutFile` 中的节点坐标表（保留原相机状态）。 */
export function patchGroupLayoutNodes(
  file: UiLayoutFile,
  groupId: string,
  updater: (prev: Record<string, NodePosition>) => Record<string, NodePosition>,
): UiLayoutFile {
  const existing = file.groups[groupId];
  const nextNodes = updater({ ...(existing?.nodes ?? {}) });
  const nextGroup: GroupLayoutState = existing?.camera
    ? { nodes: nextNodes, camera: existing.camera }
    : { nodes: nextNodes };
  return {
    version: 1,
    groups: { ...file.groups, [groupId]: nextGroup },
  };
}

/** 不可变更新指定节点组在 `UiLayoutFile` 中的相机状态（保留原节点坐标表）。 */
export function patchGroupLayoutCamera(
  file: UiLayoutFile,
  groupId: string,
  camera: CameraState,
): UiLayoutFile {
  const existing = file.groups[groupId];
  const nextGroup: GroupLayoutState = {
    nodes: { ...(existing?.nodes ?? {}) },
    camera,
  };
  return {
    version: 1,
    groups: { ...file.groups, [groupId]: nextGroup },
  };
}

/** 克隆源节点组的视图布局与相机到目标副本节点组（用于 `makeSingleUser` 无缝衔接）。 */
export function cloneGroupLayout(
  file: UiLayoutFile,
  sourceGroupId: string,
  targetGroupId: string,
  fallbackNodes: Record<string, NodePosition>,
  fallbackCamera: CameraState,
): UiLayoutFile {
  const src = file.groups[sourceGroupId];
  const copiedNodes: Record<string, NodePosition> = {};
  const sourceNodes = src?.nodes ?? fallbackNodes;
  for (const [id, pos] of Object.entries(sourceNodes)) {
    if (Number.isFinite(pos.x) && Number.isFinite(pos.y)) {
      copiedNodes[id] = { x: pos.x, y: pos.y };
    }
  }
  const copiedCamera = src?.camera ? { ...src.camera } : { ...fallbackCamera };
  return {
    version: 1,
    groups: {
      ...file.groups,
      [targetGroupId]: { nodes: copiedNodes, camera: copiedCamera },
    },
  };
}

/**
 * 经由 `daw.runCommand` 统一执行节点图或设备链命令：
 * 自动接入撤销/重做栈、命令日志与引擎热重编译，并将任何校验错误捕获为非阻塞横幅提示。
 */
export async function executeEditorCommand<T = Record<string, unknown>>(
  cmd: string,
  args: Record<string, unknown>,
  options: {
    gestureId?: string | null;
    skipRefresh?: boolean;
    showBannerError: (err: unknown) => void;
  },
): Promise<T | null> {
  const prevLogId = daw.commandLog[0]?.id ?? -1;
  try {
    const res = await daw.runCommand<T>(cmd, args, {
      silent: true,
      gestureId: options.gestureId ?? null,
      skipRefresh: options.skipRefresh,
    });
    if (res === null) {
      const latestLog = daw.commandLog[0];
      if (latestLog && latestLog.id !== prevLogId && !latestLog.ok) {
        options.showBannerError(latestLog.detail);
      } else {
        options.showBannerError(`命令 ${cmd} 执行失败`);
      }
      return null;
    }
    return res;
  } catch (error) {
    options.showBannerError(error);
    return null;
  }
}
