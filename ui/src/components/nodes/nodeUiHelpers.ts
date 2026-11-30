// 节点图编辑器前端 UI 辅助工具：分类与端口安全映射、参数步进计算、手势节流控制器与连线拖拽状态类型。

import type { GraphConnectionDto, GraphNodeDto, PortSpecDto } from '../../lib/bindings';
import { nextGestureId } from '../../lib/gesture';
import type { I18nKey } from '../../lib/i18n';
import { isSocketCompatible } from '../../lib/nodes/compatibility';
import type { Point2D } from '../../lib/nodes/geometry';
import { NODE_CATEGORIES, type NodeCategory, type SocketType } from '../../lib/nodes/types';
import { isBoundaryNodeType, toSocketType } from '../../lib/stores/nodeEditorOps';

/** 不在「添加节点」菜单中直接暴露的内部/成对特殊节点类型。 */
export const HIDDEN_CATALOG_TYPES = new Set<string>([
  'audio.input',
  'audio.output',
  'group.input',
  'group.output',
  'zone.repeat.input',
  'zone.repeat.output',
  'node.group',
]);

const CATEGORY_SET = new Set<string>(NODE_CATEGORIES);

/** 连线拖拽过程中的实时交互状态（支持正向拉线、反向拉线及已连线单输入拔出重接）。 */
export interface WireDragState {
  mode: 'from-output' | 'from-input';
  anchorNodeId: string;
  anchorPortId: string;
  anchorSocketType: SocketType;
  anchorWorld: Point2D;
  cursorWorld: Point2D;
  /** 若从已连线的单输入端口拔出重接，记录原连线以便松手时断开或替换。 */
  detachedConn: GraphConnectionDto | null;
  hoverTarget: {
    nodeId: string;
    portId: string;
    direction: 'input' | 'output';
    compatible: boolean;
    anchorWorld: Point2D;
  } | null;
}

/** 将后端字符串节点分类安全收敛为强类型 `NodeCategory`。 */
export function toCategory(raw: string): NodeCategory {
  return CATEGORY_SET.has(raw) ? (raw as NodeCategory) : 'routing';
}

/** 获取节点分类对应的国际化键名。 */
export function categoryLabelKey(cat: NodeCategory): I18nKey {
  return `nodes.cat.${cat}` as I18nKey;
}

/** 获取信号端口类型对应的国际化键名。 */
export function socketLabelKey(st: SocketType): I18nKey {
  return `nodes.socket.${st}` as I18nKey;
}

/** 判断端口信号类型是否为标量数值型（可内联或检视器数值编辑）。 */
export function isScalarPort(socketType: string): boolean {
  return socketType === 'control' || socketType === 'int';
}

/** 判断节点输入端口是否应在卡片行内渲染紧凑 `NumberField`。 */
export function isInlineEditableInput(
  node: GraphNodeDto,
  port: PortSpecDto,
  isConnected: boolean,
): boolean {
  return !isConnected && isScalarPort(port.socket_type) && !isBoundaryNodeType(node.type_id);
}

/** 获取节点指定输入端口当前生效的标量数值（优先参数覆盖，缺省回落端口默认值）。 */
export function getPortParamValue(node: GraphNodeDto, port: PortSpecDto): number {
  const entry = node.params.find((item) => item.key === port.id);
  if (entry && Number.isFinite(entry.value)) return entry.value;
  if (port.default_value !== null && Number.isFinite(port.default_value)) return port.default_value;
  return 0;
}

/** 判断节点某个参数是否存在显式覆盖值（用于启用「恢复默认」按钮）。 */
export function hasParamOverride(node: GraphNodeDto, portId: string): boolean {
  return node.params.some((item) => item.key === portId);
}

/** 根据端口信号类型与范围推算舒适的拖拽/步进增量。 */
export function stepForPort(port: PortSpecDto): number {
  if (port.socket_type === 'int') return 1;
  if (port.min !== null && port.max !== null) {
    const span = Math.abs(port.max - port.min);
    if (Number.isFinite(span) && span > 0) {
      if (span >= 1000) return 1;
      if (span >= 100) return 0.5;
      if (span >= 10) return 0.1;
      if (span >= 2) return 0.02;
      return 0.01;
    }
  }
  const base = Math.abs(port.default_value ?? 0);
  if (base >= 100) return 1;
  if (base >= 10) return 0.1;
  return 0.01;
}

/** 推算端口数值显示小数位数。 */
export function precisionForPort(port: PortSpecDto): number {
  if (port.socket_type === 'int') return 0;
  const step = stepForPort(port);
  if (step >= 1) return 0;
  if (step >= 0.1) return 1;
  return 2;
}

export type SocketDragStatus = 'idle' | 'anchor' | 'compatible' | 'hover' | 'dimmed';

/** 计算当前端口在连线拖拽过程中的高亮/兼容/暗化视觉状态。 */
export function computeSocketDragStatus(
  nodeId: string,
  port: PortSpecDto,
  direction: 'input' | 'output',
  wireDrag: WireDragState | null,
): SocketDragStatus {
  if (!wireDrag) return 'idle';
  const isAnchor =
    wireDrag.anchorNodeId === nodeId &&
    wireDrag.anchorPortId === port.id &&
    ((wireDrag.mode === 'from-output' && direction === 'output') ||
      (wireDrag.mode === 'from-input' && direction === 'input'));
  if (isAnchor) return 'anchor';

  const wantDir: 'input' | 'output' = wireDrag.mode === 'from-output' ? 'input' : 'output';
  if (direction !== wantDir || nodeId === wireDrag.anchorNodeId) return 'dimmed';

  const st: SocketType = toSocketType(port.socket_type);
  const compatible =
    wantDir === 'input'
      ? isSocketCompatible(wireDrag.anchorSocketType, st)
      : isSocketCompatible(st, wireDrag.anchorSocketType);
  if (!compatible) return 'dimmed';

  const hovered =
    wireDrag.hoverTarget?.nodeId === nodeId &&
    wireDrag.hoverTarget.portId === port.id &&
    wireDrag.hoverTarget.direction === direction;
  return hovered ? 'hover' : 'compatible';
}

/** 按方向与端口 ID 在节点快照上查找端口规格。 */
export function findNodePort(
  node: GraphNodeDto,
  direction: 'input' | 'output',
  portId: string,
): PortSpecDto | null {
  const list = direction === 'output' ? node.outputs : node.inputs;
  return list.find((item) => item.id === portId) ?? null;
}

/** 将用户输入的端口 ID 清洗为合法标识符（字母/数字/下划线/连字符）。 */
export function sanitizeSocketId(raw: string, fallback: string): string {
  const trimmed = raw.trim().replace(/\s+/g, '_').replace(/[^a-zA-Z0-9_.-]/g, '');
  return trimmed.length > 0 ? trimmed : fallback;
}

/**
 * 节点标量参数连续拖拽手势管理器：
 * 同一端口拖拽期间复用同一个 `gesture_id` 并按 60ms 节流推送，松手时提交最终值，
 * 确保后端 `CoalesceByGesture` 将整次连续拖拽折叠为单条撤销记录。
 */
export class PortParamGestureManager {
  private readonly activeGestures = new Map<string, string>();
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private readonly pendingValues = new Map<string, number>();
  private readonly lastSentAt = new Map<string, number>();
  private readonly commitFn: (portId: string, value: number, gestureId: string) => Promise<boolean>;
  private readonly throttleMs: number;

  constructor(
    commitFn: (portId: string, value: number, gestureId: string) => Promise<boolean>,
    throttleMs = 60,
  ) {
    this.commitFn = commitFn;
    this.throttleMs = throttleMs;
  }

  /** 拖拽预览期间节流提交，共享本次拖拽手势 ID。 */
  preview(portId: string, value: number): void {
    let gestureId = this.activeGestures.get(portId);
    if (!gestureId) {
      gestureId = nextGestureId('node-param');
      this.activeGestures.set(portId, gestureId);
    }
    this.pendingValues.set(portId, value);
    const now = Date.now();
    const last = this.lastSentAt.get(portId) ?? 0;
    if (now - last >= this.throttleMs) {
      this.flushPreview(portId);
      return;
    }
    if (!this.timers.has(portId)) {
      const wait = Math.max(10, this.throttleMs - (now - last));
      const handle = setTimeout(() => {
        this.timers.delete(portId);
        this.flushPreview(portId);
      }, wait);
      this.timers.set(portId, handle);
    }
  }

  /** 松手或单次输入确认提交最终值，并关闭本次手势会话。 */
  commit(portId: string, value: number): void {
    const timer = this.timers.get(portId);
    if (timer !== undefined) {
      clearTimeout(timer);
      this.timers.delete(portId);
    }
    this.pendingValues.delete(portId);
    const gestureId = this.activeGestures.get(portId) ?? nextGestureId('node-param');
    this.activeGestures.delete(portId);
    this.lastSentAt.delete(portId);
    void this.commitFn(portId, value, gestureId);
  }

  private flushPreview(portId: string): void {
    const val = this.pendingValues.get(portId);
    const gestureId = this.activeGestures.get(portId);
    if (val === undefined || !gestureId) return;
    this.pendingValues.delete(portId);
    this.lastSentAt.set(portId, Date.now());
    void this.commitFn(portId, val, gestureId);
  }

  /** 组件卸载或切换节点时清理所有挂起定时器。 */
  dispose(): void {
    for (const timer of this.timers.values()) clearTimeout(timer);
    this.timers.clear();
    this.activeGestures.clear();
    this.pendingValues.clear();
    this.lastSentAt.clear();
  }
}
