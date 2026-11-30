import { afterEach, describe, expect, it, vi } from 'vitest';
import type { GraphConnectionDto, GraphNodeDto, NodeGroupDetailDto } from '../../bindings';
import { daw } from '../../stores/daw.svelte';
import {
  opAddNode,
  opAddRepeatZone,
  opDuplicateSelected,
  opMakeSingleUser,
  opToggleMuteOrBypass,
  opWrapSelection,
  type NodeEditorCmdContext,
} from '../../stores/nodeEditorCommands';
import { DEFAULT_CAMERA } from '../../stores/nodeEditorOps';
import type { CameraState, NavFrame, NodePosition, UiLayoutFile } from '../types';

function makeNode(id: string, typeId: string, bypassed = false): GraphNodeDto {
  return {
    id,
    type_id: typeId,
    label: id,
    category: 'math',
    bypassed,
    group_ref: null,
    asset_ref: null,
    repeat_zone: null,
    params: [],
    inputs: [],
    outputs: [],
  };
}

function createHarness(opts?: {
  frame?: NavFrame;
  nodes?: GraphNodeDto[];
  connections?: GraphConnectionDto[];
  selectedNodeIds?: string[];
  activeConn?: GraphConnectionDto | null;
  positions?: Record<string, NodePosition>;
}) {
  let topFrame: NavFrame | null = opts?.frame ?? { kind: 'group', groupId: 'g1', slotId: 'slot-1', label: 'Synth' };
  let layoutFile: UiLayoutFile = {
    version: 1,
    groups: { g1: { nodes: { ...(opts?.positions ?? {}) }, camera: { ...DEFAULT_CAMERA } } },
  };
  let selected: string[] = [...(opts?.selectedNodeIds ?? [])];
  let activeConn: GraphConnectionDto | null = opts?.activeConn ?? null;
  const errors: unknown[] = [];
  const detail: NodeGroupDetailDto = {
    id: 'g1',
    name: 'Synth',
    is_instrument: true,
    is_builtin: false,
    usage_count: 2,
    inputs: [],
    outputs: [],
    nodes: opts?.nodes ?? [makeNode('in', 'group.input'), makeNode('n1', 'math.add'), makeNode('n2', 'math.mul')],
    connections: opts?.connections ?? [],
  };
  const refreshSpy = vi.fn(async () => detail);

  const ctx: NodeEditorCmdContext = {
    getCurrentFrame: () => topFrame,
    getCurrentGroupId: () => (topFrame?.kind === 'group' ? topFrame.groupId : null),
    getActiveGroup: () => detail,
    getSelectedNodeIds: () => selected,
    getActiveConnection: () => activeConn,
    getPositions: () => opts?.positions ?? {},
    getCamera: () => ({ ...DEFAULT_CAMERA }) as CameraState,
    getLayoutFile: () => layoutFile,
    setLayoutFile: (next) => { layoutFile = next; },
    setTopFrame: (frame) => { topFrame = frame; },
    selectNodes: (ids) => { selected = [...ids]; },
    clearSelection: () => { selected = []; activeConn = null; },
    clearSelectedConn: () => { activeConn = null; },
    showBannerError: (err) => { errors.push(err); },
    refreshActiveGroup: refreshSpy,
  };

  return {
    ctx,
    getLayoutFile: () => layoutFile,
    getSelected: () => selected,
    getTopFrame: () => topFrame,
    errors,
    refreshSpy,
  };
}

describe('stores/nodeEditorCommands 命令封装与布局联动', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('opAddNode 与 opAddRepeatZone 按世界坐标落点并选中新节点', async () => {
    const h = createHarness();
    const runSpy = vi
      .spyOn(daw, 'runCommand')
      .mockResolvedValueOnce({ group_id: 'g1', node_id: 'osc-1', type_id: 'osc.sine' })
      .mockResolvedValueOnce({
        group_id: 'g1',
        zone_id: 'zone_1',
        input_node_id: 'z-in',
        output_node_id: 'z-out',
        iterations: 4,
      });

    const nodeId = await opAddNode(h.ctx, 'osc.sine', { x: 120, y: 80 });
    expect(nodeId).toBe('osc-1');
    expect(h.getLayoutFile().groups.g1.nodes['osc-1']).toEqual({ x: 120, y: 80 });
    expect(h.getSelected()).toEqual(['osc-1']);

    await opAddRepeatZone(h.ctx, { x: 200, y: 150 });
    expect(h.getLayoutFile().groups.g1.nodes['z-in']).toEqual({ x: 200, y: 150 });
    expect(h.getLayoutFile().groups.g1.nodes['z-out']).toEqual({ x: 560, y: 150 });
    expect(h.getSelected()).toEqual(['z-in', 'z-out']);
    expect(runSpy).toHaveBeenCalledTimes(2);
  });

  it('opDuplicateSelected 按 (+36, +36) 偏移并选中克隆结果，opWrapSelection 放于质心', async () => {
    const h = createHarness({
      selectedNodeIds: ['n1', 'n2'],
      positions: { n1: { x: 100, y: 100 }, n2: { x: 300, y: 200 } },
    });
    vi.spyOn(daw, 'runCommand')
      .mockResolvedValueOnce({
        group_id: 'g1',
        node_id_map: { n1: 'n1_copy', n2: 'n2_copy' },
        new_node_ids: ['n1_copy', 'n2_copy'],
        duplicated_connection_count: 1,
      })
      .mockResolvedValueOnce({
        group_id: 'g1',
        new_group_id: 'g-sub',
        wrapper_node_id: 'wrap-1',
        name: '子组',
        wrapped_node_count: 2,
      });

    const dupIds = await opDuplicateSelected(h.ctx);
    expect(dupIds).toEqual(['n1_copy', 'n2_copy']);
    expect(h.getLayoutFile().groups.g1.nodes.n1_copy).toEqual({ x: 136, y: 136 });
    expect(h.getLayoutFile().groups.g1.nodes.n2_copy).toEqual({ x: 336, y: 236 });

    h.ctx.selectNodes(['n1', 'n2']);
    const wrapped = await opWrapSelection(h.ctx, '子组');
    expect(wrapped?.wrapper_node_id).toBe('wrap-1');
    expect(h.getLayoutFile().groups.g1.nodes['wrap-1']).toEqual({ x: 200, y: 150 });
    expect(h.getLayoutFile().groups.g1.nodes.n1).toBeUndefined();
    expect(h.getSelected()).toEqual(['wrap-1']);
  });

  it('opMakeSingleUser 有 slotId 时调用 device.rebind_group，无 slotId 时回退 group.duplicate 并复制布局', async () => {
    const hSlot = createHarness({
      frame: { kind: 'group', groupId: 'g1', slotId: 'dev-1', label: 'Shared' },
      positions: { n1: { x: 42, y: 84 } },
    });
    const runSpy = vi
      .spyOn(daw, 'runCommand')
      .mockResolvedValueOnce({ node_id: 'dev-1', old_group_id: 'g1', group_id: 'g-single', duplicated: true })
      .mockResolvedValueOnce({ source_group_id: 'g1', group_id: 'g-dup', name: 'Shared (副本)', is_instrument: true });

    const singleId = await opMakeSingleUser(hSlot.ctx);
    expect(singleId).toBe('g-single');
    expect(runSpy).toHaveBeenNthCalledWith(
      1,
      'device.rebind_group',
      { node_id: 'dev-1', make_single_user: true },
      expect.any(Object),
    );
    expect(hSlot.getLayoutFile().groups['g-single'].nodes.n1).toEqual({ x: 42, y: 84 });
    expect(hSlot.getTopFrame()).toMatchObject({ kind: 'group', groupId: 'g-single', slotId: 'dev-1' });

    const hNested = createHarness({
      frame: { kind: 'group', groupId: 'g1', label: 'Nested' },
      positions: { n1: { x: 11, y: 22 } },
    });
    const dupId = await opMakeSingleUser(hNested.ctx);
    expect(dupId).toBe('g-dup');
    expect(runSpy).toHaveBeenNthCalledWith(
      2,
      'group.duplicate',
      { source_group_id: 'g1' },
      expect.any(Object),
    );
    expect(hNested.getLayoutFile().groups['g-dup'].nodes.n1).toEqual({ x: 11, y: 22 });
  });

  it('opToggleMuteOrBypass 自动跳过边界节点，且命令失败时通过 bannerError 汇报不崩溃', async () => {
    const h = createHarness({ selectedNodeIds: ['in', 'n1'] });
    const runSpy = vi.spyOn(daw, 'runCommand').mockResolvedValueOnce({ group_id: 'g1', node_id: 'n1', bypassed: true });

    await opToggleMuteOrBypass(h.ctx);
    expect(runSpy).toHaveBeenCalledTimes(1);
    expect(runSpy).toHaveBeenCalledWith(
      'group.set_node_bypass',
      { group_id: 'g1', node_id: 'n1', bypassed: true },
      expect.any(Object),
    );

    vi.spyOn(daw, 'runCommand').mockResolvedValueOnce(null);
    const failed = await opAddNode(h.ctx, 'invalid.node');
    expect(failed).toBeNull();
    expect(h.errors).toHaveLength(1);
  });
});
