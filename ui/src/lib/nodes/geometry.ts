// 节点画布纯几何、端口锚点、贝塞尔曲线命中与相机变换工具。
// 零 Svelte/DOM/Tauri 依赖，供渲染层与自动布局层共用唯一尺寸真相源。

import {
  NODE_BODY_PAD_Y,
  NODE_HEADER_HEIGHT,
  NODE_WIDTH,
  PORT_ROW_HEIGHT,
  SOCKET_RADIUS,
  clampZoom,
  type CameraState,
  type NodeLayoutInput,
  type NodePosition,
  type Rect,
} from './types';

export {
  NODE_BODY_PAD_Y,
  NODE_HEADER_HEIGHT,
  NODE_WIDTH,
  PORT_ROW_HEIGHT,
  SOCKET_RADIUS,
};

export {
  REPEAT_FRAME_PAD_BOTTOM,
  REPEAT_FRAME_PAD_TOP,
  REPEAT_FRAME_PAD_X,
  computeRepeatZoneFrames,
  findRepeatZoneMembers,
  type RepeatZoneFrameBox,
  type RepeatZoneMembership,
} from './repeatZone';

/** 二维点坐标。 */
export interface Point2D {
  x: number;
  y: number;
}

interface BezierControls {
  c1x: number;
  c1y: number;
  c2x: number;
  c2y: number;
}

function formatCoord(value: number): string {
  if (!Number.isFinite(value)) return '0';
  const rounded = Math.round(value * 100) / 100;
  return Object.is(rounded, -0) ? '0' : String(rounded);
}

/**
 * 计算节点卡片确定性总高度。
 * 输出行置顶、输入行在下；未连线数值输入的内联 `NumberField` 嵌于 24px 紧凑行内，
 * 避免连线插拔导致节点高度跳变与端口锚点错位。
 */
export function computeNodeHeight(
  node: NodeLayoutInput,
  connectedInputs?: ReadonlySet<string>,
): number {
  void connectedInputs;
  const totalRows = Math.max(1, node.outputs.length + node.inputs.length);
  return NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y * 2 + totalRows * PORT_ROW_HEIGHT;
}

/** 获取节点在画布世界坐标系下的包围盒矩形。 */
export function getNodeRect(
  node: NodeLayoutInput,
  pos: NodePosition,
  connectedInputs?: ReadonlySet<string>,
): Rect {
  return {
    x: pos.x,
    y: pos.y,
    width: NODE_WIDTH,
    height: computeNodeHeight(node, connectedInputs),
  };
}

/**
 * 计算指定节点端口插槽圆心的世界坐标。
 * 输出端口位于卡片右边缘（`pos.x + NODE_WIDTH`），输入端口位于左边缘（`pos.x`）；
 * 端口不存在时返回 `null`。
 */
export function getPortAnchor(
  node: NodeLayoutInput,
  pos: NodePosition,
  direction: 'input' | 'output',
  portId: string,
): Point2D | null {
  if (direction === 'output') {
    const index = node.outputs.findIndex((port) => port.id === portId);
    if (index < 0) return null;
    return {
      x: pos.x + NODE_WIDTH,
      y:
        pos.y +
        NODE_HEADER_HEIGHT +
        NODE_BODY_PAD_Y +
        index * PORT_ROW_HEIGHT +
        PORT_ROW_HEIGHT / 2,
    };
  }
  const index = node.inputs.findIndex((port) => port.id === portId);
  if (index < 0) return null;
  return {
    x: pos.x,
    y:
      pos.y +
      NODE_HEADER_HEIGHT +
      NODE_BODY_PAD_Y +
      (node.outputs.length + index) * PORT_ROW_HEIGHT +
      PORT_ROW_HEIGHT / 2,
  };
}

function computeBezierControls(x1: number, y1: number, x2: number, y2: number): BezierControls {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const dist = Math.hypot(dx, dy);
  const handle =
    dx >= 0
      ? Math.min(220, Math.max(Math.min(48, dist * 0.45), dx * 0.5))
      : Math.min(220, Math.max(60, Math.abs(dx) * 0.45 + Math.min(80, Math.abs(dy) * 0.25)));
  return { c1x: x1 + handle, c1y: y1, c2x: x2 - handle, c2y: y2 };
}

function evalCubic(p0: number, p1: number, p2: number, p3: number, t: number): number {
  const u = 1 - t;
  return u * u * u * p0 + 3 * u * u * t * p1 + 3 * u * t * t * p2 + t * t * t * p3;
}

function pointToSegmentDistance(
  px: number,
  py: number,
  ax: number,
  ay: number,
  bx: number,
  by: number,
): number {
  const abx = bx - ax;
  const aby = by - ay;
  const lenSq = abx * abx + aby * aby;
  if (lenSq <= 1e-12) return Math.hypot(px - ax, py - ay);
  const t = Math.max(0, Math.min(1, ((px - ax) * abx + (py - ay) * aby) / lenSq));
  return Math.hypot(px - (ax + t * abx), py - (ay + t * aby));
}

/** 构造 Blender 风格水平进出三次贝塞尔 SVG 路径字符串。 */
export function buildBezierPath(x1: number, y1: number, x2: number, y2: number): string {
  const { c1x, c1y, c2x, c2y } = computeBezierControls(x1, y1, x2, y2);
  return `M ${formatCoord(x1)} ${formatCoord(y1)} C ${formatCoord(c1x)} ${formatCoord(c1y)}, ${formatCoord(c2x)} ${formatCoord(c2y)}, ${formatCoord(x2)} ${formatCoord(y2)}`;
}

/**
 * 计算点 `(px, py)` 到连线三次贝塞尔曲线的最短欧氏距离（用于连线点击命中测试）。
 * 使用分段折线点到线段距离逼近，兼顾精度与零分配高性能。
 */
export function distanceToBezier(
  px: number,
  py: number,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  samples = 32,
): number {
  const { c1x, c1y, c2x, c2y } = computeBezierControls(x1, y1, x2, y2);
  const steps = Math.max(4, Math.round(Number.isFinite(samples) ? samples : 32));
  let minDist = Infinity;
  let prevX = x1;
  let prevY = y1;
  for (let i = 1; i <= steps; i += 1) {
    const t = i / steps;
    const currX = evalCubic(x1, c1x, c2x, x2, t);
    const currY = evalCubic(y1, c1y, c2y, y2, t);
    const dist = pointToSegmentDistance(px, py, prevX, prevY, currX, currY);
    if (dist < minDist) minDist = dist;
    prevX = currX;
    prevY = currY;
  }
  return minDist;
}

/** 将任意两点对角坐标规范化为非负宽高的轴对齐矩形（用于框选矩形）。 */
export function normalizeRect(x1: number, y1: number, x2: number, y2: number): Rect {
  return {
    x: Math.min(x1, x2),
    y: Math.min(y1, y2),
    width: Math.abs(x2 - x1),
    height: Math.abs(y2 - y1),
  };
}

/** 判断两个轴对齐矩形是否发生相交（仅边线相切不视为重叠；位于矩形内部的零面积点矩形视为相交）。 */
export function rectsIntersect(a: Rect, b: Rect): boolean {
  return (
    a.x < b.x + b.width &&
    a.x + a.width > b.x &&
    a.y < b.y + b.height &&
    a.y + a.height > b.y
  );
}

/** 屏幕像素坐标 → 节点画布世界坐标。 */
export function screenToWorld(sx: number, sy: number, camera: CameraState): Point2D {
  const zoom = clampZoom(camera.zoom);
  return { x: (sx - camera.tx) / zoom, y: (sy - camera.ty) / zoom };
}

/** 节点画布世界坐标 → 屏幕像素坐标。 */
export function worldToScreen(wx: number, wy: number, camera: CameraState): Point2D {
  const zoom = clampZoom(camera.zoom);
  return { x: wx * zoom + camera.tx, y: wy * zoom + camera.ty };
}

/**
 * 以屏幕锚点 `(screenX, screenY)` 为不动点缩放相机：
 * 缩放前后鼠标下方的世界坐标严格保持在屏幕同一位置。
 */
export function zoomCameraAtPoint(
  camera: CameraState,
  screenX: number,
  screenY: number,
  zoomFactor: number,
): CameraState {
  const oldZoom = clampZoom(camera.zoom);
  const safeFactor = Number.isFinite(zoomFactor) && zoomFactor > 0 ? zoomFactor : 1;
  const newZoom = clampZoom(oldZoom * safeFactor);
  const worldX = (screenX - camera.tx) / oldZoom;
  const worldY = (screenY - camera.ty) / oldZoom;
  return {
    tx: screenX - worldX * newZoom,
    ty: screenY - worldY * newZoom,
    zoom: newZoom,
  };
}

/** 计算将一组世界坐标矩形居中适配进视口的目标相机（用于 `Home` 与 `F` 框选聚焦）。 */
export function fitRectsInViewport(
  rects: readonly Rect[],
  viewportWidth: number,
  viewportHeight: number,
  padding = 48,
): CameraState {
  if (
    rects.length === 0 ||
    !Number.isFinite(viewportWidth) ||
    !Number.isFinite(viewportHeight) ||
    viewportWidth <= 0 ||
    viewportHeight <= 0
  ) {
    return { tx: 0, ty: 0, zoom: 1 };
  }

  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const rect of rects) {
    minX = Math.min(minX, rect.x);
    minY = Math.min(minY, rect.y);
    maxX = Math.max(maxX, rect.x + rect.width);
    maxY = Math.max(maxY, rect.y + rect.height);
  }

  const safePadding = Math.max(0, Number.isFinite(padding) ? padding : 48);
  const availWidth = Math.max(1, viewportWidth - safePadding * 2);
  const availHeight = Math.max(1, viewportHeight - safePadding * 2);
  const boxWidth = Math.max(1, maxX - minX);
  const boxHeight = Math.max(1, maxY - minY);

  const zoom = clampZoom(Math.min(availWidth / boxWidth, availHeight / boxHeight, 1.25));
  const centerX = (minX + maxX) / 2;
  const centerY = (minY + maxY) / 2;
  return {
    tx: viewportWidth / 2 - centerX * zoom,
    ty: viewportHeight / 2 - centerY * zoom,
    zoom,
  };
}
