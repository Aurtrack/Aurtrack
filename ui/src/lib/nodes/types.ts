// 节点图纯 TypeScript 数据契约与本地视图布局（ui_layout.json）序列化工具。
// 零 Svelte/DOM/Tauri 依赖，确保纯数据图与视图层坐标彻底分离。

/** 统一节点图端口信号类型（与 Rust `aurtrack_graph::SocketType` 的 snake_case 序列化严格对齐）。 */
export const SOCKET_TYPES = [
  'audio_stereo',
  'audio_mono',
  'control',
  'int',
  'note',
] as const;

export type SocketType = (typeof SOCKET_TYPES)[number];

/** 节点功能分类（与 Rust `aurtrack_graph::NodeCategory` 的 snake_case 序列化严格对齐）。 */
export const NODE_CATEGORIES = [
  'input',
  'output',
  'oscillator',
  'math',
  'envelope',
  'filter',
  'dynamics',
  'delay',
  'sampler',
  'routing',
  'group',
  'zone',
] as const;

export type NodeCategory = (typeof NODE_CATEGORIES)[number];

/** 解析后的单端口元数据描述符。 */
export interface PortDescriptor {
  id: string;
  name: string;
  socket_type: SocketType;
  default_value: number | null;
  min: number | null;
  max: number | null;
  unit: string;
  multi_input: boolean;
}

/** 重复区（Repeat Zone）节点携带的最小布局元数据。 */
export interface RepeatZoneLayoutMeta {
  zone_id: string;
  iterations: number;
}

/** 几何计算与自动布局所需的最小节点输入结构。 */
export interface NodeLayoutInput {
  id: string;
  type_id: string;
  inputs: PortDescriptor[];
  outputs: PortDescriptor[];
  repeat_zone?: RepeatZoneLayoutMeta | null;
}

/** 几何计算与自动布局所需的有向连线输入结构。 */
export interface ConnectionLayoutInput {
  from_node: string;
  from_port: string;
  to_node: string;
  to_port: string;
  muted: boolean;
}

/** 节点画布世界坐标系下的节点左上角位置（单位：px）。 */
export interface NodePosition {
  x: number;
  y: number;
}

/** 节点画布二维相机状态：屏幕坐标 `s = w * zoom + t`。 */
export interface CameraState {
  tx: number;
  ty: number;
  zoom: number;
}

export const MIN_ZOOM = 0.25;
export const MAX_ZOOM = 2.5;

/** 节点卡片统一宽度（px）。 */
export const NODE_WIDTH = 224;
/** 节点标题栏高度（px）。 */
export const NODE_HEADER_HEIGHT = 28;
/** 单个输入/输出端口行高（px，与内联 NumberField 高度严格一致，连线插拔无跳动）。 */
export const PORT_ROW_HEIGHT = 24;
/** 节点主体上下内边距（px）。 */
export const NODE_BODY_PAD_Y = 8;
/** 端口插槽圆点半径（px）。 */
export const SOCKET_RADIUS = 5.5;

/** 单个节点组（或设备链顶层视图）的持久化画布布局状态。 */
export interface GroupLayoutState {
  nodes: Record<string, NodePosition>;
  camera?: CameraState;
}

/** 工程目录下 `ui_layout.json` 的纯视图布局文件模型（版本 1）。 */
export interface UiLayoutFile {
  version: 1;
  groups: Record<string, GroupLayoutState>;
}

/** 世界坐标或屏幕坐标下的轴对齐矩形。 */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 节点编辑器面包屑导航栈帧：顶层设备链或下钻的节点组内部图。 */
export type NavFrame =
  | { kind: 'chain'; targetType: 'track' | 'bus' | 'master'; targetId: string }
  | { kind: 'group'; groupId: string; slotId?: string; label?: string };

const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);

/** 将缩放倍率安全钳制在 `[MIN_ZOOM, MAX_ZOOM]`，防御 NaN 与非正数。 */
export function clampZoom(zoom: number): number {
  if (!Number.isFinite(zoom) || zoom <= 0) return 1;
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function sanitizeNodePosition(value: unknown): NodePosition | null {
  if (!isPlainRecord(value)) return null;
  const { x, y } = value;
  if (typeof x !== 'number' || typeof y !== 'number') return null;
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  return { x, y };
}

function sanitizeCameraState(value: unknown): CameraState | undefined {
  if (!isPlainRecord(value)) return undefined;
  const { tx, ty, zoom } = value;
  if (
    typeof tx !== 'number' ||
    typeof ty !== 'number' ||
    typeof zoom !== 'number' ||
    !Number.isFinite(tx) ||
    !Number.isFinite(ty) ||
    !Number.isFinite(zoom) ||
    zoom <= 0
  ) {
    return undefined;
  }
  return { tx, ty, zoom: clampZoom(zoom) };
}

function sanitizeGroupLayout(value: unknown): GroupLayoutState | null {
  if (!isPlainRecord(value)) return null;
  const nodes: Record<string, NodePosition> = {};
  if (isPlainRecord(value.nodes)) {
    for (const [nodeId, rawPos] of Object.entries(value.nodes)) {
      if (nodeId.length === 0 || FORBIDDEN_KEYS.has(nodeId)) continue;
      const pos = sanitizeNodePosition(rawPos);
      if (pos !== null) {
        nodes[nodeId] = pos;
      }
    }
  }
  const camera = sanitizeCameraState(value.camera);
  return camera !== undefined ? { nodes, camera } : { nodes };
}

/** 构造空的 v1 布局文件对象。 */
export function createEmptyUiLayoutFile(): UiLayoutFile {
  return { version: 1, groups: {} };
}

/**
 * 解析 `ui_layout.json` 原始字符串：
 * 损坏 JSON、未知版本号或非法结构一律优雅降级为空布局，并自动过滤所有 NaN/Infinity 非有限坐标。
 */
export function parseUiLayoutFile(raw: string): UiLayoutFile {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!isPlainRecord(parsed) || parsed.version !== 1 || !isPlainRecord(parsed.groups)) {
      return createEmptyUiLayoutFile();
    }
    const groups: Record<string, GroupLayoutState> = {};
    for (const [groupId, rawGroup] of Object.entries(parsed.groups)) {
      if (groupId.length === 0 || FORBIDDEN_KEYS.has(groupId)) continue;
      const sanitized = sanitizeGroupLayout(rawGroup);
      if (sanitized !== null) {
        groups[groupId] = sanitized;
      }
    }
    return { version: 1, groups };
  } catch {
    return createEmptyUiLayoutFile();
  }
}

/** 序列化 `UiLayoutFile` 为格式化 JSON 字符串，写出前同步清洗非法坐标与越界缩放。 */
export function serializeUiLayoutFile(file: UiLayoutFile): string {
  const groups: Record<string, GroupLayoutState> = {};
  if (isPlainRecord(file.groups)) {
    for (const [groupId, rawGroup] of Object.entries(file.groups)) {
      if (groupId.length === 0 || FORBIDDEN_KEYS.has(groupId)) continue;
      const sanitized = sanitizeGroupLayout(rawGroup);
      if (sanitized !== null) {
        groups[groupId] = sanitized;
      }
    }
  }
  const normalized: UiLayoutFile = { version: 1, groups };
  return JSON.stringify(normalized, null, 2);
}
