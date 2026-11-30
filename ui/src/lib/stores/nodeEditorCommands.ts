// 节点图编辑器统一命令总线动作集合：
// 全部经由 `daw.runCommand` 派发，统一接入撤销/重做、命令日志、引擎重编译与非阻塞横幅报错。

import type {
  GraphConnectionDto,
  GroupSocketDto,
  NodeGroupDetailDto,
  RepeatZoneSpecDto,
} from '../bindings';
import type { CameraState, NavFrame, NodePosition, UiLayoutFile } from '../nodes/types';
import {
  cloneGroupLayout,
  computeCentroid,
  computeUnwrappedPositions,
  executeEditorCommand,
  isBoundaryNodeType,
  patchGroupLayoutNodes,
  type AddNodeResult,
  type AddRepeatZoneResult,
  type DuplicateGroupResult,
  type DuplicateNodesResult,
  type RebindGroupResult,
  type RemoveNodesResult,
  type UnwrapNodeResult,
  type WrapSelectionResult,
} from './nodeEditorOps';

const DUPLICATE_OFFSET_PX = 36;
const REPEAT_ZONE_PAIR_GAP_X = 360;

export interface NodeEditorCmdContext {
  getCurrentFrame: () => NavFrame | null;
  getCurrentGroupId: () => string | null;
  getActiveGroup: () => NodeGroupDetailDto | null;
  getSelectedNodeIds: () => string[];
  getActiveConnection: () => GraphConnectionDto | null;
  getPositions: () => Record<string, NodePosition>;
  getCamera: () => CameraState;
  getLayoutFile: () => UiLayoutFile;
  setLayoutFile: (next: UiLayoutFile, schedule?: boolean) => void;
  setTopFrame: (frame: NavFrame) => void;
  selectNodes: (ids: string[]) => void;
  clearSelection: () => void;
  clearSelectedConn: () => void;
  showBannerError: (err: unknown) => void;
  refreshActiveGroup: (
    restoreCamera?: boolean,
    beforeApply?: (detail: NodeGroupDetailDto) => void,
  ) => Promise<NodeGroupDetailDto | null>;
}

function runCmd<T = Record<string, unknown>>(
  ctx: NodeEditorCmdContext,
  cmd: string,
  args: Record<string, unknown>,
  opts?: { gestureId?: string | null; skipRefresh?: boolean },
): Promise<T | null> {
  return executeEditorCommand<T>(cmd, args, {
    gestureId: opts?.gestureId,
    skipRefresh: opts?.skipRefresh,
    showBannerError: ctx.showBannerError,
  });
}

async function runGroupMutation(
  ctx: NodeEditorCmdContext,
  cmd: string,
  extraArgs: Record<string, unknown>,
  opts?: { gestureId?: string | null },
): Promise<boolean> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return false;
  const res = await runCmd(ctx, cmd, { group_id: gid, ...extraArgs }, opts);
  if (!res) return false;
  await ctx.refreshActiveGroup();
  return true;
}

export async function opAddNode(
  ctx: NodeEditorCmdContext,
  typeId: string,
  worldPos?: NodePosition,
  extra?: { group_ref?: string; asset_ref?: string },
): Promise<string | null> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return null;
  const res = await runCmd<AddNodeResult>(ctx, 'group.add_node', {
    group_id: gid,
    type_id: typeId,
    group_ref: extra?.group_ref,
    asset_ref: extra?.asset_ref,
  });
  if (!res?.node_id) return null;

  if (worldPos && Number.isFinite(worldPos.x) && Number.isFinite(worldPos.y)) {
    ctx.setLayoutFile(
      patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => ({
        ...prev,
        [res.node_id]: { x: worldPos.x, y: worldPos.y },
      })),
      true,
    );
  }
  await ctx.refreshActiveGroup();
  ctx.selectNodes([res.node_id]);
  return res.node_id;
}

export async function opAddRepeatZone(
  ctx: NodeEditorCmdContext,
  worldPos?: NodePosition,
): Promise<AddRepeatZoneResult | null> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return null;
  const res = await runCmd<AddRepeatZoneResult>(ctx, 'group.add_repeat_zone', { group_id: gid });
  if (!res?.input_node_id || !res?.output_node_id) return null;

  if (worldPos && Number.isFinite(worldPos.x) && Number.isFinite(worldPos.y)) {
    ctx.setLayoutFile(
      patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => ({
        ...prev,
        [res.input_node_id]: { x: worldPos.x, y: worldPos.y },
        [res.output_node_id]: { x: worldPos.x + REPEAT_ZONE_PAIR_GAP_X, y: worldPos.y },
      })),
      true,
    );
  }
  await ctx.refreshActiveGroup();
  ctx.selectNodes([res.input_node_id, res.output_node_id]);
  return res;
}

export async function opRemoveSelected(ctx: NodeEditorCmdContext): Promise<void> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return;
  const selected = ctx.getSelectedNodeIds();
  if (selected.length > 0) {
    const res = await runCmd<RemoveNodesResult>(ctx, 'group.remove_nodes', {
      group_id: gid,
      node_ids: [...selected],
    });
    if (!res) return;
    ctx.setLayoutFile(
      patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => {
        for (const id of res.removed_node_ids) delete prev[id];
        return prev;
      }),
      true,
    );
    ctx.clearSelection();
    await ctx.refreshActiveGroup();
    return;
  }

  const conn = ctx.getActiveConnection();
  if (conn) {
    const ok = await opDisconnectPorts(ctx, conn.from_node, conn.from_port, conn.to_node, conn.to_port);
    if (ok) ctx.clearSelectedConn();
  }
}

export async function opDuplicateSelected(ctx: NodeEditorCmdContext): Promise<string[] | null> {
  const gid = ctx.getCurrentGroupId();
  const selected = ctx.getSelectedNodeIds();
  if (!gid || selected.length === 0) return null;
  const prevPositions = { ...ctx.getPositions() };
  const res = await runCmd<DuplicateNodesResult>(ctx, 'group.duplicate_nodes', {
    group_id: gid,
    node_ids: [...selected],
  });
  if (!res?.new_node_ids) return null;

  const offsets: Record<string, NodePosition> = {};
  for (const [oldId, newId] of Object.entries(res.node_id_map ?? {})) {
    const src = prevPositions[oldId];
    if (src && Number.isFinite(src.x) && Number.isFinite(src.y)) {
      offsets[newId] = { x: src.x + DUPLICATE_OFFSET_PX, y: src.y + DUPLICATE_OFFSET_PX };
    }
  }
  if (Object.keys(offsets).length > 0) {
    ctx.setLayoutFile(
      patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => ({ ...prev, ...offsets })),
      true,
    );
  }
  await ctx.refreshActiveGroup();
  ctx.selectNodes(res.new_node_ids);
  return res.new_node_ids;
}

export function opSetNodeParam(
  ctx: NodeEditorCmdContext,
  nodeId: string,
  param: string,
  value: number | null,
  gestureId?: string | null,
): Promise<boolean> {
  return runGroupMutation(
    ctx,
    'group.set_node_param',
    { node_id: nodeId, param, value: value === null ? undefined : value },
    { gestureId },
  );
}

export function opSetNodeAsset(
  ctx: NodeEditorCmdContext,
  nodeId: string,
  assetId: string | null,
): Promise<boolean> {
  const args: Record<string, unknown> =
    assetId === null
      ? { node_id: nodeId, clear_asset_ref: true }
      : { node_id: nodeId, asset_ref: assetId };
  return runGroupMutation(ctx, 'group.set_node_param', args);
}

export function opSetNodeGroupRef(
  ctx: NodeEditorCmdContext,
  nodeId: string,
  groupRef: string,
): Promise<boolean> {
  return runGroupMutation(ctx, 'group.set_node_param', { node_id: nodeId, group_ref: groupRef });
}

export function opSetRepeatZoneSpec(
  ctx: NodeEditorCmdContext,
  nodeId: string,
  spec: RepeatZoneSpecDto,
): Promise<boolean> {
  return runGroupMutation(ctx, 'group.set_node_param', { node_id: nodeId, repeat_zone: spec });
}

export async function opToggleMuteOrBypass(ctx: NodeEditorCmdContext): Promise<void> {
  const gid = ctx.getCurrentGroupId();
  const group = ctx.getActiveGroup();
  if (!gid || !group) return;

  const selected = ctx.getSelectedNodeIds();
  if (selected.length > 0) {
    const targets = group.nodes.filter(
      (node) => selected.includes(node.id) && !isBoundaryNodeType(node.type_id),
    );
    if (targets.length === 0) return;
    let anyOk = false;
    for (let i = 0; i < targets.length; i += 1) {
      const node = targets[i];
      const res = await runCmd(
        ctx,
        'group.set_node_bypass',
        { group_id: gid, node_id: node.id, bypassed: !node.bypassed },
        { skipRefresh: i < targets.length - 1 },
      );
      if (res) anyOk = true;
    }
    if (anyOk) await ctx.refreshActiveGroup();
    return;
  }

  const conn = ctx.getActiveConnection();
  if (conn) {
    await runGroupMutation(ctx, 'group.set_connection_muted', {
      from_node: conn.from_node,
      from_port: conn.from_port,
      to_node: conn.to_node,
      to_port: conn.to_port,
      muted: !conn.muted,
    });
  }
}

export function opConnectPorts(
  ctx: NodeEditorCmdContext,
  fromNode: string,
  fromPort: string,
  toNode: string,
  toPort: string,
): Promise<boolean> {
  return runGroupMutation(ctx, 'group.connect', {
    from_node: fromNode,
    from_port: fromPort,
    to_node: toNode,
    to_port: toPort,
    replace_existing: true,
  });
}

export function opDisconnectPorts(
  ctx: NodeEditorCmdContext,
  fromNode: string,
  fromPort: string,
  toNode: string,
  toPort: string,
): Promise<boolean> {
  return runGroupMutation(ctx, 'group.disconnect', {
    from_node: fromNode,
    from_port: fromPort,
    to_node: toNode,
    to_port: toPort,
  });
}

export async function opSetGroupInterface(
  ctx: NodeEditorCmdContext,
  patch: {
    name?: string;
    is_instrument?: boolean;
    inputs?: GroupSocketDto[];
    outputs?: GroupSocketDto[];
  },
): Promise<boolean> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return false;
  const res = await runCmd(ctx, 'group.set_interface', { group_id: gid, ...patch });
  if (!res) return false;
  const frame = ctx.getCurrentFrame();
  if (patch.name && frame?.kind === 'group') {
    ctx.setTopFrame({ ...frame, label: patch.name });
  }
  await ctx.refreshActiveGroup();
  return true;
}

export async function opWrapSelection(
  ctx: NodeEditorCmdContext,
  name?: string,
): Promise<WrapSelectionResult | null> {
  const gid = ctx.getCurrentGroupId();
  const wrappedIds = [...ctx.getSelectedNodeIds()];
  if (!gid || wrappedIds.length === 0) return null;

  const centroid = computeCentroid(wrappedIds, ctx.getPositions());
  const res = await runCmd<WrapSelectionResult>(ctx, 'group.wrap_selection', {
    group_id: gid,
    node_ids: wrappedIds,
    name,
  });
  if (!res?.wrapper_node_id) return null;

  ctx.setLayoutFile(
    patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => {
      for (const id of wrappedIds) delete prev[id];
      prev[res.wrapper_node_id] = centroid;
      return prev;
    }),
    true,
  );
  await ctx.refreshActiveGroup();
  ctx.selectNodes([res.wrapper_node_id]);
  return res;
}

export async function opUnwrapSelected(
  ctx: NodeEditorCmdContext,
): Promise<UnwrapNodeResult | null> {
  const gid = ctx.getCurrentGroupId();
  const group = ctx.getActiveGroup();
  const selected = ctx.getSelectedNodeIds();
  if (!gid || !group || selected.length !== 1) return null;
  const wrapper = group.nodes.find((node) => node.id === selected[0]);
  if (!wrapper || wrapper.type_id !== 'node.group') return null;

  const anchor = ctx.getPositions()[wrapper.id] ?? { x: 240, y: 120 };
  const res = await runCmd<UnwrapNodeResult>(ctx, 'group.unwrap_node', {
    group_id: gid,
    node_id: wrapper.id,
  });
  if (!res?.expanded_node_ids) return null;

  await ctx.refreshActiveGroup(false, (fresh) => {
    const expandedPos = computeUnwrappedPositions(fresh, res.expanded_node_ids, anchor);
    ctx.setLayoutFile(
      patchGroupLayoutNodes(ctx.getLayoutFile(), gid, (prev) => {
        delete prev[wrapper.id];
        return { ...prev, ...expandedPos };
      }),
      true,
    );
  });
  ctx.selectNodes(res.expanded_node_ids);
  return res;
}

export async function opResetBuiltinGroup(ctx: NodeEditorCmdContext): Promise<boolean> {
  const gid = ctx.getCurrentGroupId();
  if (!gid) return false;
  const res = await runCmd(ctx, 'group.reset_builtin', { group_id: gid });
  if (!res) return false;
  ctx.setLayoutFile(patchGroupLayoutNodes(ctx.getLayoutFile(), gid, () => ({})), true);
  ctx.clearSelection();
  await ctx.refreshActiveGroup();
  return true;
}

export async function opMakeSingleUser(ctx: NodeEditorCmdContext): Promise<string | null> {
  const frame = ctx.getCurrentFrame();
  if (!frame || frame.kind !== 'group') return null;
  const oldGid = frame.groupId;

  let newGroupId: string | null = null;
  let newLabel: string | undefined;
  if (frame.slotId) {
    const res = await runCmd<RebindGroupResult>(ctx, 'device.rebind_group', {
      node_id: frame.slotId,
      make_single_user: true,
    });
    newGroupId = res?.group_id ?? null;
  } else {
    const res = await runCmd<DuplicateGroupResult>(ctx, 'group.duplicate', {
      source_group_id: oldGid,
    });
    newGroupId = res?.group_id ?? null;
    newLabel = res?.name;
  }
  if (!newGroupId) return null;

  ctx.setLayoutFile(
    cloneGroupLayout(ctx.getLayoutFile(), oldGid, newGroupId, ctx.getPositions(), ctx.getCamera()),
    true,
  );
  ctx.setTopFrame({ kind: 'group', groupId: newGroupId, slotId: frame.slotId, label: newLabel });
  const detail = await ctx.refreshActiveGroup();
  if (detail && !newLabel) {
    const top = ctx.getCurrentFrame();
    if (top?.kind === 'group') ctx.setTopFrame({ ...top, label: detail.name });
  }
  return newGroupId;
}

export async function opReorderDevice(
  ctx: NodeEditorCmdContext,
  targetId: string,
  nodeId: string,
  newIndex: number,
): Promise<boolean> {
  return (await runCmd(ctx, 'device.reorder', { target_id: targetId, node_id: nodeId, new_index: newIndex })) !== null;
}

export async function opRebindDeviceGroup(
  ctx: NodeEditorCmdContext,
  nodeId: string,
  groupId: string,
): Promise<boolean> {
  return (await runCmd(ctx, 'device.rebind_group', { node_id: nodeId, group_id: groupId, make_single_user: false })) !== null;
}
