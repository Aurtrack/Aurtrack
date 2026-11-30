// Blender 风格递归二分面板树纯数学工具：无 Svelte/DOM 依赖，便于 Vitest 单元测试全部不变量。

import type { I18nKey } from '../i18n';

export const PANEL_KINDS = [
  'timeline',
  'tracks',
  'clips',
  'mixer',
  'devices',
  'transport',
  'piano',
  'log',
  'nodes',
] as const;

export type PanelKind = (typeof PANEL_KINDS)[number];
export type SplitDirection = 'row' | 'column';

export const WORKSPACE_IDS = ['layout', 'edit', 'mix', 'devices', 'nodes'] as const;
export type WorkspaceId = (typeof WORKSPACE_IDS)[number];

export const WORKSPACES: readonly { id: WorkspaceId; labelKey: I18nKey }[] = [
  { id: 'layout', labelKey: 'workspace.layout' },
  { id: 'edit', labelKey: 'workspace.edit' },
  { id: 'mix', labelKey: 'workspace.mix' },
  { id: 'devices', labelKey: 'workspace.devices' },
  { id: 'nodes', labelKey: 'workspace.nodes' },
];

export const PANEL_LABEL_KEYS: Record<PanelKind, I18nKey> = {
  timeline: 'panel.timeline',
  tracks: 'panel.tracks',
  clips: 'panel.clips',
  mixer: 'panel.mixer',
  devices: 'panel.devices',
  transport: 'panel.transport',
  piano: 'panel.piano',
  log: 'panel.log',
  nodes: 'panel.nodes',
};

export interface PaneNode {
  kind: 'pane';
  id: string;
  panel: PanelKind;
}

export interface SplitNode {
  kind: 'split';
  id: string;
  direction: SplitDirection;
  ratio: number;
  first: LayoutNode;
  second: LayoutNode;
}

export type LayoutNode = PaneNode | SplitNode;

export interface PersistedLayoutState {
  active: WorkspaceId;
  roots: Record<WorkspaceId, LayoutNode>;
}

export const MIN_SPLIT_RATIO = 0.15;
export const MAX_SPLIT_RATIO = 0.85;

let idSequence = 0;

function createNodeId(prefix: 'pane' | 'split'): string {
  idSequence += 1;
  return `${prefix}-${Date.now().toString(36)}-${idSequence}`;
}

/** 将拆分比例钳制在安全可视区间 `[0.15, 0.85]`，防御 NaN 与越界值。 */
export function clampRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return 0.5;
  return Math.min(MAX_SPLIT_RATIO, Math.max(MIN_SPLIT_RATIO, ratio));
}

export function makeLeaf(panel: PanelKind, id?: string): PaneNode {
  return { kind: 'pane', id: id ?? createNodeId('pane'), panel };
}

export function makeSplit(
  direction: SplitDirection,
  ratio: number,
  first: LayoutNode,
  second: LayoutNode,
  id?: string,
): SplitNode {
  return {
    kind: 'split',
    id: id ?? createNodeId('split'),
    direction,
    ratio: clampRatio(ratio),
    first,
    second,
  };
}

/** 构造 5 套内置工作区预设的默认递归二分树。 */
export function createDefaultWorkspace(id: WorkspaceId): LayoutNode {
  if (id === 'edit') {
    const left = makeSplit('column', 0.42, makeLeaf('timeline'), makeLeaf('piano'));
    const right = makeSplit('column', 0.55, makeLeaf('clips'), makeLeaf('transport'));
    return makeSplit('row', 0.72, left, right);
  }

  if (id === 'mix') {
    const bottom = makeSplit('row', 0.72, makeLeaf('mixer'), makeLeaf('devices'));
    return makeSplit('column', 0.4, makeLeaf('timeline'), bottom);
  }

  if (id === 'devices') {
    // 底部三列按 22% / 52% / 26% 分配：22% 为轨道，剩余 78% 按 52/78 ≈ 0.667 拆分设备链与日志。
    const rightBottom = makeSplit('row', 52 / 78, makeLeaf('devices'), makeLeaf('log'));
    const bottom = makeSplit('row', 0.22, makeLeaf('tracks'), rightBottom);
    return makeSplit('column', 0.36, makeLeaf('timeline'), bottom);
  }

  if (id === 'nodes') {
    // 「节点」工作区：左 24%（轨道 46% / 设备链 54%）；右 76%（时间线 24% / 节点图 76%）。
    const left = makeSplit('column', 0.46, makeLeaf('tracks'), makeLeaf('devices'));
    const right = makeSplit('column', 0.24, makeLeaf('timeline'), makeLeaf('nodes'));
    return makeSplit('row', 0.24, left, right);
  }

  // 默认「布局」工作区：左 64%（时间线 44% / 钢琴卷帘 56%）；右 36%（轨道 33% / 设备链 39% / 走带 28%）。
  const left = makeSplit('column', 0.44, makeLeaf('timeline'), makeLeaf('piano'));
  const rightLower = makeSplit('column', 39 / 67, makeLeaf('devices'), makeLeaf('transport'));
  const right = makeSplit('column', 0.33, makeLeaf('tracks'), rightLower);
  return makeSplit('row', 0.64, left, right);
}

export function createDefaultWorkspaceRoots(): Record<WorkspaceId, LayoutNode> {
  return {
    layout: createDefaultWorkspace('layout'),
    edit: createDefaultWorkspace('edit'),
    mix: createDefaultWorkspace('mix'),
    devices: createDefaultWorkspace('devices'),
    nodes: createDefaultWorkspace('nodes'),
  };
}

export function countLeaves(node: LayoutNode): number {
  if (node.kind === 'pane') return 1;
  return countLeaves(node.first) + countLeaves(node.second);
}

/** 递归检测布局树中是否已包含指定类型的面板。 */
export function hasPanel(node: LayoutNode, panel: PanelKind): boolean {
  if (node.kind === 'pane') return node.panel === panel;
  return hasPanel(node.first, panel) || hasPanel(node.second, panel);
}

function mapLeaf(
  node: LayoutNode,
  paneId: string,
  updater: (leaf: PaneNode) => LayoutNode,
): LayoutNode {
  if (node.kind === 'pane') {
    return node.id === paneId ? updater(node) : node;
  }
  const first = mapLeaf(node.first, paneId, updater);
  const second = mapLeaf(node.second, paneId, updater);
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

function mapSplit(
  node: LayoutNode,
  splitId: string,
  updater: (split: SplitNode) => SplitNode,
): LayoutNode {
  if (node.kind === 'pane') return node;
  if (node.id === splitId) return updater(node);
  const first = mapSplit(node.first, splitId, updater);
  const second = mapSplit(node.second, splitId, updater);
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

function removeLeaf(node: LayoutNode, paneId: string): LayoutNode | null {
  if (node.kind === 'pane') {
    return node.id === paneId ? null : node;
  }
  const first = removeLeaf(node.first, paneId);
  if (first === null) return node.second;
  const second = removeLeaf(node.second, paneId);
  if (second === null) return node.first;
  if (first === node.first && second === node.second) return node;
  return { ...node, first, second };
}

/** 切换指定叶子面板的类型。 */
export function setPanePanel(root: LayoutNode, paneId: string, panel: PanelKind): LayoutNode {
  return mapLeaf(root, paneId, (leaf) => (leaf.panel === panel ? leaf : { ...leaf, panel }));
}

/** 将指定叶子面板按行或列拆分为两个等宽/等高子面板。 */
export function splitPane(
  root: LayoutNode,
  paneId: string,
  direction: SplitDirection,
): LayoutNode {
  return mapLeaf(root, paneId, (leaf) =>
    makeSplit(direction, 0.5, leaf, makeLeaf(leaf.panel)),
  );
}

/** 关闭指定叶子面板；若整棵树仅剩最后一个叶子则拒绝关闭并原样返回。 */
export function closePane(root: LayoutNode, paneId: string): LayoutNode {
  if (countLeaves(root) <= 1) return root;
  return removeLeaf(root, paneId) ?? root;
}

/** 调整指定拆分节点的比例并自动钳制在 `[0.15, 0.85]`。 */
export function setSplitRatio(root: LayoutNode, splitId: string, ratio: number): LayoutNode {
  const clamped = clampRatio(ratio);
  return mapSplit(root, splitId, (split) =>
    split.ratio === clamped ? split : { ...split, ratio: clamped },
  );
}

export function isWorkspaceId(value: unknown): value is WorkspaceId {
  return typeof value === 'string' && WORKSPACE_IDS.includes(value as WorkspaceId);
}

export function isPanelKind(value: unknown): value is PanelKind {
  return typeof value === 'string' && PANEL_KINDS.includes(value as PanelKind);
}

/** 严格反序列化与校验单棵布局节点树，损坏字段一律拒绝返回 null。 */
export function parseLayoutNode(value: unknown): LayoutNode | null {
  if (typeof value !== 'object' || value === null) return null;
  const raw = value as Record<string, unknown>;

  if (raw.kind === 'pane') {
    if (typeof raw.id !== 'string' || raw.id.length === 0 || !isPanelKind(raw.panel)) {
      return null;
    }
    return { kind: 'pane', id: raw.id, panel: raw.panel };
  }

  if (raw.kind === 'split') {
    if (
      typeof raw.id !== 'string' ||
      raw.id.length === 0 ||
      (raw.direction !== 'row' && raw.direction !== 'column') ||
      typeof raw.ratio !== 'number' ||
      !Number.isFinite(raw.ratio)
    ) {
      return null;
    }
    const first = parseLayoutNode(raw.first);
    const second = parseLayoutNode(raw.second);
    if (!first || !second) return null;
    return {
      kind: 'split',
      id: raw.id,
      direction: raw.direction,
      ratio: clampRatio(raw.ratio),
      first,
      second,
    };
  }

  return null;
}

/** 解析本地持久化 JSON 字符串；缺失的工作区自动补齐默认预设，彻底损坏时返回 null。 */
export function parsePersistedLayout(rawJson: string): PersistedLayoutState | null {
  try {
    const parsed = JSON.parse(rawJson) as Record<string, unknown>;
    if (typeof parsed !== 'object' || parsed === null) return null;
    const rawRoots = parsed.roots;
    if (typeof rawRoots !== 'object' || rawRoots === null) return null;

    const map = rawRoots as Record<string, unknown>;
    const defaults = createDefaultWorkspaceRoots();
    let anyValid = false;

    for (const id of WORKSPACE_IDS) {
      const node = parseLayoutNode(map[id]);
      if (node) {
        defaults[id] = node;
        anyValid = true;
      }
    }

    if (!anyValid) return null;
    const active = isWorkspaceId(parsed.active) ? parsed.active : 'layout';
    return { active, roots: defaults };
  } catch {
    return null;
  }
}

export function serializePersistedLayout(state: PersistedLayoutState): string {
  return JSON.stringify(state);
}
