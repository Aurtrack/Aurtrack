import { describe, expect, it } from 'vitest';
import {
  MAX_SPLIT_RATIO,
  MIN_SPLIT_RATIO,
  PANEL_KINDS,
  PANEL_LABEL_KEYS,
  WORKSPACE_IDS,
  WORKSPACES,
  clampRatio,
  closePane,
  countLeaves,
  createDefaultWorkspace,
  createDefaultWorkspaceRoots,
  hasPanel,
  makeLeaf,
  makeSplit,
  parseLayoutNode,
  parsePersistedLayout,
  serializePersistedLayout,
  setPanePanel,
  setSplitRatio,
  splitPane,
  type SplitNode,
} from '../math/layoutTree';

describe('layoutTree 递归二分面板树', () => {
  it('五套内置工作区预设与九种面板构造合法且包含预期主面板', () => {
    expect(PANEL_KINDS).toContain('nodes');
    expect(PANEL_KINDS).toHaveLength(9);
    expect(PANEL_LABEL_KEYS.nodes).toBe('panel.nodes');
    expect(WORKSPACE_IDS).toEqual(['layout', 'edit', 'mix', 'devices', 'nodes']);
    expect(WORKSPACES.map((item) => item.id)).toEqual([...WORKSPACE_IDS]);

    for (const id of WORKSPACE_IDS) {
      const root = createDefaultWorkspace(id);
      expect(countLeaves(root)).toBeGreaterThanOrEqual(3);
    }

    const layoutRoot = createDefaultWorkspace('layout') as SplitNode;
    expect(layoutRoot.kind).toBe('split');
    expect(layoutRoot.direction).toBe('row');
    expect(layoutRoot.ratio).toBeCloseTo(0.64, 4);
    expect(countLeaves(layoutRoot)).toBe(5);

    const nodesRoot = createDefaultWorkspace('nodes') as SplitNode;
    expect(nodesRoot.kind).toBe('split');
    expect(nodesRoot.direction).toBe('row');
    expect(nodesRoot.ratio).toBeCloseTo(0.24, 4);
    expect(countLeaves(nodesRoot)).toBe(4);
    const leftCol = nodesRoot.first as SplitNode;
    const rightCol = nodesRoot.second as SplitNode;
    expect(leftCol.direction).toBe('column');
    expect(leftCol.ratio).toBeCloseTo(0.46, 4);
    expect(leftCol.first.kind === 'pane' && leftCol.first.panel).toBe('tracks');
    expect(leftCol.second.kind === 'pane' && leftCol.second.panel).toBe('devices');
    expect(rightCol.direction).toBe('column');
    expect(rightCol.ratio).toBeCloseTo(0.24, 4);
    expect(rightCol.first.kind === 'pane' && rightCol.first.panel).toBe('timeline');
    expect(rightCol.second.kind === 'pane' && rightCol.second.panel).toBe('nodes');
  });

  it('hasPanel 递归检测布局树中是否存在指定类型面板', () => {
    const layoutRoot = createDefaultWorkspace('layout');
    const nodesRoot = createDefaultWorkspace('nodes');
    expect(hasPanel(layoutRoot, 'nodes')).toBe(false);
    expect(hasPanel(layoutRoot, 'timeline')).toBe(true);
    expect(hasPanel(nodesRoot, 'nodes')).toBe(true);
    expect(hasPanel(nodesRoot, 'piano')).toBe(false);

    const single = makeLeaf('devices', 'p1');
    expect(hasPanel(single, 'nodes')).toBe(false);
    expect(hasPanel(setPanePanel(single, 'p1', 'nodes'), 'nodes')).toBe(true);
  });

  it('splitPane 按 row/column 拆分目标叶子并保留原面板类型', () => {
    const leaf = makeLeaf('timeline', 'p1');
    const rowSplit = splitPane(leaf, 'p1', 'row') as SplitNode;
    expect(rowSplit.kind).toBe('split');
    expect(rowSplit.direction).toBe('row');
    expect(rowSplit.ratio).toBe(0.5);
    expect(countLeaves(rowSplit)).toBe(2);
    expect(rowSplit.first).toEqual(leaf);
    expect(rowSplit.second.kind).toBe('pane');
    if (rowSplit.second.kind === 'pane') {
      expect(rowSplit.second.panel).toBe('timeline');
    }

    const nested = splitPane(rowSplit, 'p1', 'column');
    expect(countLeaves(nested)).toBe(3);
  });

  it('closePane 正确折叠父拆分节点，并在仅剩最后一片叶子时拒绝关闭', () => {
    const single = makeLeaf('piano', 'only');
    expect(closePane(single, 'only')).toBe(single);

    const a = makeLeaf('timeline', 'a');
    const b = makeLeaf('piano', 'b');
    const c = makeLeaf('mixer', 'c');
    const tree = makeSplit('row', 0.5, a, makeSplit('column', 0.5, b, c, 's2'), 's1');

    const afterCloseB = closePane(tree, 'b') as SplitNode;
    expect(countLeaves(afterCloseB)).toBe(2);
    expect(afterCloseB.second).toEqual(c);

    const afterCloseA = closePane(afterCloseB, 'a');
    expect(afterCloseA).toEqual(c);

    // 只剩最后一个面板 c，再次关闭必须保持不变。
    expect(closePane(afterCloseA, 'c')).toEqual(c);
  });

  it('setPanePanel 仅切换指定叶子面板类型，不影响其他节点', () => {
    const a = makeLeaf('timeline', 'a');
    const b = makeLeaf('tracks', 'b');
    const tree = makeSplit('row', 0.6, a, b, 's1');

    const updated = setPanePanel(tree, 'b', 'log') as SplitNode;
    expect(updated.first).toBe(a);
    expect(updated.second.kind === 'pane' && updated.second.panel).toBe('log');
  });

  it('setSplitRatio 与 clampRatio 严格钳制在 [0.15, 0.85] 并防御 NaN', () => {
    expect(clampRatio(-1)).toBe(MIN_SPLIT_RATIO);
    expect(clampRatio(0.05)).toBe(MIN_SPLIT_RATIO);
    expect(clampRatio(0.99)).toBe(MAX_SPLIT_RATIO);
    expect(clampRatio(Number.NaN)).toBe(0.5);

    const tree = makeSplit('row', 0.5, makeLeaf('timeline', 'a'), makeLeaf('piano', 'b'), 's1');
    const tooSmall = setSplitRatio(tree, 's1', 0.01) as SplitNode;
    expect(tooSmall.ratio).toBe(MIN_SPLIT_RATIO);

    const tooLarge = setSplitRatio(tree, 's1', 0.98) as SplitNode;
    expect(tooLarge.ratio).toBe(MAX_SPLIT_RATIO);

    const mid = setSplitRatio(tree, 's1', 0.7) as SplitNode;
    expect(mid.ratio).toBeCloseTo(0.7, 6);
  });

  it('序列化与反序列化严格校验字段并钳制越界比例', () => {
    const roots = createDefaultWorkspaceRoots();
    const json = serializePersistedLayout({ active: 'mix', roots });
    const restored = parsePersistedLayout(json);
    expect(restored).not.toBeNull();
    expect(restored?.active).toBe('mix');
    expect(countLeaves(restored!.roots.mix)).toBe(countLeaves(roots.mix));

    // 越界比例在反序列化时会被安全钳制。
    const clampedNode = parseLayoutNode({
      kind: 'split',
      id: 's-raw',
      direction: 'row',
      ratio: 5.0,
      first: { kind: 'pane', id: 'p1', panel: 'timeline' },
      second: { kind: 'pane', id: 'p2', panel: 'devices' },
    }) as SplitNode;
    expect(clampedNode.ratio).toBe(MAX_SPLIT_RATIO);

    // 非法面板类型与损坏 JSON 必须安全返回 null。
    expect(parseLayoutNode({ kind: 'pane', id: 'p1', panel: 'unknown_panel' })).toBeNull();
    expect(parsePersistedLayout('{bad json')).toBeNull();
    expect(parsePersistedLayout(JSON.stringify({ active: 'layout', roots: {} }))).toBeNull();
  });

  it('parsePersistedLayout 向后兼容旧版 4 工作区 JSON 并自动补齐 nodes 预设', () => {
    const customDevices = makeSplit('row', 0.4, makeLeaf('tracks', 't1'), makeLeaf('devices', 'd1'), 's-dev');
    const legacyJson = JSON.stringify({
      active: 'devices',
      roots: {
        layout: createDefaultWorkspace('layout'),
        edit: createDefaultWorkspace('edit'),
        mix: createDefaultWorkspace('mix'),
        devices: customDevices,
      },
    });

    const restored = parsePersistedLayout(legacyJson);
    expect(restored).not.toBeNull();
    expect(restored?.active).toBe('devices');
    expect(restored?.roots.devices).toEqual(customDevices);
    expect(hasPanel(restored!.roots.nodes, 'nodes')).toBe(true);
    expect(countLeaves(restored!.roots.nodes)).toBe(4);
  });
});
