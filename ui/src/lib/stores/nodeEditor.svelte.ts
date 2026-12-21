// Aurtrack 节点图编辑器状态仓库（Svelte 5 Runes）：
// 承载面包屑导航栈、节点原语目录、当前编辑节点组快照、纯视图布局坐标（独立于撤销栈）与全部图编辑命令入口。

import { dawApi } from '../api';
import type {
  DeviceSlotDto,
  GraphConnectionDto,
  GraphNodeDto,
  GroupSocketDto,
  NodeGroupDetailDto,
  NodeTypeInfoDto,
  RepeatZoneSpecDto,
} from '../bindings';
import { computeAutoLayout, mergeWithAutoLayout } from '../nodes/autoLayout';
import { clearTimer, flushSave, loadUiLayoutFile, scheduleSave } from '../nodes/layoutPersistence';
import {
  createEmptyUiLayoutFile,
  parseUiLayoutFile,
  type CameraState,
  type NavFrame,
  type NodePosition,
  type UiLayoutFile,
} from '../nodes/types';
import { daw } from './daw.svelte';
import { MASTER_BUS_ID } from './dawHelpers';
import { hasPanel, layout } from './layout.svelte';
import * as cmds from './nodeEditorCommands';
import * as ops from './nodeEditorOps';
import type { AddRepeatZoneResult, UnwrapNodeResult, WrapSelectionResult } from './nodeEditorOps';

export interface AddMenuState { open: boolean; screenX: number; screenY: number; worldX: number; worldY: number; }
export interface ChainTargetOwner { kind: 'track' | 'bus' | 'master'; id: string; name: string; devices: DeviceSlotDto[]; }

const BANNER_AUTO_CLEAR_MS = 5000;

class NodeEditorStore {
  navStack = $state<NavFrame[]>([]);
  catalog = $state<NodeTypeInfoDto[]>([]);
  activeGroup = $state<NodeGroupDetailDto | null>(null);
  loadingGroup = $state(false);
  layoutFile = $state<UiLayoutFile>(createEmptyUiLayoutFile());
  positions = $state<Record<string, NodePosition>>({});
  camera = $state<CameraState>({ ...ops.DEFAULT_CAMERA });
  selectedNodeIds = $state<string[]>([]);
  selectedConnKey = $state<string | null>(null);
  inspectorOpen = $state(true);
  addMenu = $state<AddMenuState>({ open: false, screenX: 0, screenY: 0, worldX: 0, worldY: 0 });
  bannerError = $state<string | null>(null);
  activeRevision = $state<number>(-1);
  targetOverride = $state<{ kind: 'track' | 'bus' | 'master'; id: string } | null>(null);

  private catalogPromise: Promise<NodeTypeInfoDto[]> | null = null;
  private bannerTimer: ReturnType<typeof setTimeout> | null = null;
  private groupFetchSeq = 0;
  private layoutLoadSeq = 0;
  private layoutLoaded = false;
  private loadedProjectDir: string | null = null;
  private loadedProjectId: string | null = null;
  private loadedGroupId: string | null = null;

  get currentFrame(): NavFrame | null {
    return this.navStack.length > 0 ? this.navStack[this.navStack.length - 1] : null;
  }

  get currentGroupId(): string | null {
    const frame = this.currentFrame;
    return frame?.kind === 'group' ? frame.groupId : null;
  }

  get isInsideGroup(): boolean { return this.currentGroupId !== null; }

  /** 顶层设备链视图对应的轨道、总线或主总线（缺省跟随 `daw.activeDeviceOwner`）。 */
  get activeChainTarget(): ChainTargetOwner | null {
    if (this.targetOverride && daw.project) {
      if (this.targetOverride.kind === 'track') {
        const track = daw.project.tracks.find((item) => item.id === this.targetOverride?.id);
        if (track) return { kind: 'track', id: track.id, name: track.name, devices: track.devices };
      } else if (this.targetOverride.kind === 'master') {
        return {
          kind: 'master',
          id: MASTER_BUS_ID,
          name: daw.t('mixer.master'),
          devices: daw.project.master_devices,
        };
      } else {
        const bus = daw.project.buses.find((item) => item.id === this.targetOverride?.id);
        if (bus) return { kind: 'bus', id: bus.id, name: bus.name, devices: bus.devices };
      }
    }
    return daw.activeDeviceOwner;
  }

  get activeNode(): GraphNodeDto | null {
    if (!this.activeGroup || this.selectedNodeIds.length === 0) return null;
    const lastId = this.selectedNodeIds[this.selectedNodeIds.length - 1];
    return this.activeGroup.nodes.find((node) => node.id === lastId) ?? null;
  }

  get activeConnection(): GraphConnectionDto | null {
    return ops.findConnectionByKey(this.activeGroup, this.selectedConnKey);
  }

  private get currentProjectDir(): string | null {
    return daw.bootstrap?.project_dir ?? this.loadedProjectDir;
  }

  private get cmdCtx(): cmds.NodeEditorCmdContext {
    return {
      getCurrentFrame: () => this.currentFrame,
      getCurrentGroupId: () => this.currentGroupId,
      getActiveGroup: () => this.activeGroup,
      getSelectedNodeIds: () => this.selectedNodeIds,
      getActiveConnection: () => this.activeConnection,
      getPositions: () => this.positions,
      getCamera: () => this.camera,
      getLayoutFile: () => this.layoutFile,
      setLayoutFile: (next, shouldSave) => {
        this.layoutFile = next;
        if (shouldSave) scheduleSave(this.currentProjectDir, next);
      },
      setTopFrame: (frame) => {
        this.navStack = this.navStack.length === 0 ? [frame] : [...this.navStack.slice(0, -1), frame];
      },
      selectNodes: (ids) => this.selectNodes(ids),
      clearSelection: () => this.clearSelection(),
      clearSelectedConn: () => { this.selectedConnKey = null; },
      showBannerError: (err) => this.showBannerError(err),
      refreshActiveGroup: (restoreCamera, beforeApply) => this.refreshActiveGroup(restoreCamera, beforeApply),
    };
  }

  private clearActiveGroupView(): void {
    this.activeGroup = null;
    this.positions = {};
    this.loadedGroupId = null;
  }

  isNodeSelected(id: string): boolean { return this.selectedNodeIds.includes(id); }

  selectNodes(ids: string[]): void {
    const unique = [...new Set(ids)];
    this.selectedNodeIds = unique;
    if (unique.length > 0) this.selectedConnKey = null;
  }

  toggleNodeSelection(id: string): void {
    this.selectedNodeIds = this.isNodeSelected(id)
      ? this.selectedNodeIds.filter((item) => item !== id)
      : [...this.selectedNodeIds, id];
    if (this.selectedNodeIds.length > 0) this.selectedConnKey = null;
  }

  selectConnection(key: string | null): void {
    this.selectedConnKey = key;
    if (key !== null) this.selectedNodeIds = [];
  }

  selectAllNodes(): void {
    if (!this.activeGroup) return;
    this.selectedNodeIds = this.activeGroup.nodes.map((node) => node.id);
    this.selectedConnKey = null;
  }

  clearSelection(): void { this.selectedNodeIds = []; this.selectedConnKey = null; }
  toggleInspector(): void { this.inspectorOpen = !this.inspectorOpen; }
  openAddMenu(screenX: number, screenY: number, worldX: number, worldY: number): void {
    this.addMenu = { open: true, screenX, screenY, worldX, worldY };
  }
  closeAddMenu(): void { if (this.addMenu.open) this.addMenu = { ...this.addMenu, open: false }; }
  setChainTarget(target: { kind: 'track' | 'bus' | 'master'; id: string } | null): void { this.targetOverride = target; }

  showBannerError(err: unknown): void {
    this.bannerError = ops.formatErrorMessage(err);
    if (this.bannerTimer !== null) clearTimeout(this.bannerTimer);
    this.bannerTimer = setTimeout(() => {
      this.bannerTimer = null;
      this.bannerError = null;
    }, BANNER_AUTO_CLEAR_MS);
  }

  clearBannerError(): void {
    if (this.bannerTimer !== null) {
      clearTimeout(this.bannerTimer);
      this.bannerTimer = null;
    }
    this.bannerError = null;
  }

  /** 首次拉取静态节点原语目录并缓存（并发调用共享同一 Promise）。 */
  async ensureCatalog(): Promise<NodeTypeInfoDto[]> {
    if (this.catalog.length > 0) return this.catalog;
    if (!this.catalogPromise) {
      this.catalogPromise = dawApi
        .getNodeCatalog()
        .then((items) => { this.catalog = items; return items; })
        .catch((err) => { this.showBannerError(err); return this.catalog; })
        .finally(() => { this.catalogPromise = null; });
    }
    return this.catalogPromise;
  }

  /** 同步工程目录变更（重载 `ui_layout.json`）与文档修订号推进（刷新当前节点组）。 */
  async syncWithProject(projectDir: string | null, revision: number): Promise<void> {
    const projectId = daw.project?.id ?? null;
    const projectSwitched =
      this.loadedProjectId !== null && projectId !== null && projectId !== this.loadedProjectId;
    if (projectSwitched) {
      await flushSave();
      this.navStack = [];
      this.targetOverride = null;
      this.clearActiveGroupView();
      this.clearSelection();
      this.closeAddMenu();
    }

    let layoutChanged = false;
    if (!this.layoutLoaded || projectDir !== this.loadedProjectDir || projectSwitched) {
      if (this.layoutLoaded && projectDir !== this.loadedProjectDir && !projectSwitched) {
        await flushSave();
      }
      const prevDir = this.loadedProjectDir;
      const seq = ++this.layoutLoadSeq;
      const loaded = await loadUiLayoutFile(projectDir);
      if (seq !== this.layoutLoadSeq) return;

      const savedFreshUnsaved =
        !projectSwitched &&
        prevDir === null &&
        projectDir !== null &&
        Object.keys(loaded.groups).length === 0 &&
        Object.keys(this.layoutFile.groups).length > 0;
      if (savedFreshUnsaved) {
        scheduleSave(projectDir, this.layoutFile);
      } else {
        this.layoutFile = loaded;
        layoutChanged = true;
      }
      this.loadedProjectDir = projectDir;
      this.loadedProjectId = projectId;
      this.layoutLoaded = true;
    }

    this.reconcileNavStackWithProject();

    const gid = this.currentGroupId;
    const needRefresh =
      gid !== null &&
      (revision !== this.activeRevision || gid !== this.loadedGroupId || layoutChanged);
    this.activeRevision = revision;

    if (needRefresh) await this.refreshActiveGroup(layoutChanged);
    else if (gid === null) this.clearActiveGroupView();
  }

  private reconcileNavStackWithProject(): void {
    const groups = daw.project?.groups;
    if (!groups || this.navStack.length === 0) return;
    const existingIds = new Set(groups.map((item) => item.id));
    const badIndex = this.navStack.findIndex(
      (frame) => frame.kind === 'group' && !existingIds.has(frame.groupId),
    );
    if (badIndex >= 0) {
      this.navStack = this.navStack.slice(0, badIndex);
      this.clearSelection();
    }
  }

  /** 拉取当前栈顶节点组详情并合并已保存视图坐标（含并发过期响应防护）。 */
  async refreshActiveGroup(
    restoreCamera = false,
    beforeApply?: (detail: NodeGroupDetailDto) => void,
  ): Promise<NodeGroupDetailDto | null> {
    const gid = this.currentGroupId;
    if (!gid) {
      this.clearActiveGroupView();
      return null;
    }
    const prevGid = this.loadedGroupId;
    const seq = ++this.groupFetchSeq;
    this.loadingGroup = true;
    try {
      const detail = await dawApi.getGroupGraph(gid);
      if (seq !== this.groupFetchSeq || this.currentGroupId !== gid) return null;
      if (beforeApply) beforeApply(detail);
      this.applyFetchedGroup(gid, detail, gid !== prevGid || restoreCamera);
      return detail;
    } catch (error) {
      if (seq === this.groupFetchSeq && this.currentGroupId === gid) this.showBannerError(error);
      return null;
    } finally {
      if (seq === this.groupFetchSeq) this.loadingGroup = false;
    }
  }

  private applyFetchedGroup(gid: string, detail: NodeGroupDetailDto, resetCamera: boolean): void {
    this.activeGroup = detail;
    this.loadedGroupId = gid;
    this.activeRevision = daw.bootstrap?.revision ?? this.activeRevision;

    const savedGroup = this.layoutFile.groups[gid];
    this.positions = mergeWithAutoLayout(ops.toLayoutNodes(detail.nodes), detail.connections, savedGroup?.nodes);
    if (resetCamera) {
      this.camera = savedGroup?.camera ? ops.sanitizeCamera(savedGroup.camera) : { ...ops.DEFAULT_CAMERA };
    }

    const validNodeIds = new Set(detail.nodes.map((node) => node.id));
    if (this.selectedNodeIds.some((id) => !validNodeIds.has(id))) {
      this.selectedNodeIds = this.selectedNodeIds.filter((id) => validNodeIds.has(id));
    }
    if (this.selectedConnKey && !ops.findConnectionByKey(detail, this.selectedConnKey)) {
      this.selectedConnKey = null;
    }
  }

  async enterGroup(
    groupId: string,
    opts?: { slotId?: string; label?: string; resetStack?: boolean },
  ): Promise<void> {
    const frame: NavFrame = { kind: 'group', groupId, slotId: opts?.slotId, label: opts?.label };
    if (opts?.resetStack) this.navStack = [frame];
    else if (this.currentGroupId === groupId) this.navStack = [...this.navStack.slice(0, -1), frame];
    else this.navStack = [...this.navStack, frame];
    this.clearSelection();
    this.closeAddMenu();
    void this.ensureCatalog();
    await this.refreshActiveGroup(true);
  }

  async jumpToBreadcrumb(index: number): Promise<void> {
    this.clearSelection();
    this.closeAddMenu();
    if (index < 0) {
      this.navStack = [];
      this.clearActiveGroupView();
      return;
    }
    this.navStack = this.navStack.slice(0, index + 1);
    await this.refreshActiveGroup(true);
  }

  async exitGroup(): Promise<void> {
    if (this.navStack.length === 0) return;
    this.navStack = this.navStack.slice(0, -1);
    this.clearSelection();
    this.closeAddMenu();
    if (this.currentGroupId) await this.refreshActiveGroup(true);
    else this.clearActiveGroupView();
  }

  /** 从设备链卡片直接打开目标节点组：若当前工作区不含 `nodes` 面板则自动切换至 `nodes` 工作区。 */
  async openGroupInEditor(groupId: string, slotId?: string, label?: string): Promise<void> {
    if (!hasPanel(layout.root, 'nodes')) layout.setWorkspace('nodes');
    await this.enterGroup(groupId, { slotId, label, resetStack: true });
  }

  // ---- 纯视图布局操作（绝不写入命令撤销栈） ----

  setNodePositions(updates: Record<string, NodePosition>, persistNow = false): void {
    const gid = this.currentGroupId;
    const clean = ops.sanitizePositionsMap(updates);
    if (!gid || Object.keys(clean).length === 0) return;
    this.positions = { ...this.positions, ...clean };
    this.layoutFile = ops.patchGroupLayoutNodes(this.layoutFile, gid, (prev) => ({ ...prev, ...clean }));
    scheduleSave(this.currentProjectDir, this.layoutFile);
    if (persistNow) void flushSave();
  }

  setCamera(next: CameraState): void {
    const sanitized = ops.sanitizeCamera(next, this.camera);
    this.camera = sanitized;
    const gid = this.currentGroupId;
    if (!gid) return;
    this.layoutFile = ops.patchGroupLayoutCamera(this.layoutFile, gid, sanitized);
    scheduleSave(this.currentProjectDir, this.layoutFile);
  }

  autoLayoutCurrentGroup(): void {
    const gid = this.currentGroupId;
    if (!gid || !this.activeGroup) return;
    const nextPositions = computeAutoLayout(ops.toLayoutNodes(this.activeGroup.nodes), this.activeGroup.connections);
    this.positions = nextPositions;
    this.layoutFile = ops.patchGroupLayoutNodes(this.layoutFile, gid, () => nextPositions);
    scheduleSave(this.currentProjectDir, this.layoutFile);
  }

  /** 将导入预设包附带的 `ui_layout.json` 安全合并到当前视图布局并预约落盘（过滤原型污染键）。 */
  mergeImportedLayout(rawJson: string): void {
    const imported = parseUiLayoutFile(rawJson);
    if (Object.keys(imported.groups).length === 0) return;
    const dir = this.currentProjectDir;
    this.layoutFile = { version: 1, groups: { ...this.layoutFile.groups, ...imported.groups } };
    if (this.layoutLoaded || dir === null) {
      scheduleSave(dir, this.layoutFile);
      return;
    }
    const seq = ++this.layoutLoadSeq;
    void loadUiLayoutFile(dir).then((loaded) => {
      if (seq !== this.layoutLoadSeq || this.currentProjectDir !== dir) return;
      this.loadedProjectDir = dir;
      this.loadedProjectId = daw.project?.id ?? this.loadedProjectId;
      this.layoutLoaded = true;
      this.layoutFile = { version: 1, groups: { ...loaded.groups, ...this.layoutFile.groups } };
      scheduleSave(dir, this.layoutFile);
    });
  }

  // ---- 统一命令总线动作 ----

  addNode(typeId: string, worldPos?: NodePosition, extra?: { group_ref?: string; asset_ref?: string }): Promise<string | null> {
    return cmds.opAddNode(this.cmdCtx, typeId, worldPos, extra);
  }
  addRepeatZone(worldPos?: NodePosition): Promise<AddRepeatZoneResult | null> {
    return cmds.opAddRepeatZone(this.cmdCtx, worldPos);
  }
  removeSelected(): Promise<void> { return cmds.opRemoveSelected(this.cmdCtx); }
  duplicateSelected(): Promise<string[] | null> { return cmds.opDuplicateSelected(this.cmdCtx); }
  setNodeParam(nodeId: string, param: string, value: number | null, gestureId?: string | null): Promise<boolean> {
    return cmds.opSetNodeParam(this.cmdCtx, nodeId, param, value, gestureId);
  }
  setNodeAsset(nodeId: string, assetId: string | null): Promise<boolean> {
    return cmds.opSetNodeAsset(this.cmdCtx, nodeId, assetId);
  }
  setNodeGroupRef(nodeId: string, groupRef: string): Promise<boolean> {
    return cmds.opSetNodeGroupRef(this.cmdCtx, nodeId, groupRef);
  }
  setRepeatZoneSpec(nodeId: string, spec: RepeatZoneSpecDto): Promise<boolean> {
    return cmds.opSetRepeatZoneSpec(this.cmdCtx, nodeId, spec);
  }
  toggleMuteOrBypass(): Promise<void> { return cmds.opToggleMuteOrBypass(this.cmdCtx); }
  connectPorts(fromNode: string, fromPort: string, toNode: string, toPort: string): Promise<boolean> {
    return cmds.opConnectPorts(this.cmdCtx, fromNode, fromPort, toNode, toPort);
  }
  disconnectPorts(fromNode: string, fromPort: string, toNode: string, toPort: string): Promise<boolean> {
    return cmds.opDisconnectPorts(this.cmdCtx, fromNode, fromPort, toNode, toPort);
  }
  setGroupInterface(patch: {
    name?: string;
    is_instrument?: boolean;
    inputs?: GroupSocketDto[];
    outputs?: GroupSocketDto[];
  }): Promise<boolean> {
    return cmds.opSetGroupInterface(this.cmdCtx, patch);
  }
  wrapSelection(name?: string): Promise<WrapSelectionResult | null> {
    return cmds.opWrapSelection(this.cmdCtx, name);
  }
  unwrapSelected(): Promise<UnwrapNodeResult | null> { return cmds.opUnwrapSelected(this.cmdCtx); }
  resetBuiltinGroup(): Promise<boolean> { return cmds.opResetBuiltinGroup(this.cmdCtx); }
  makeSingleUser(): Promise<string | null> { return cmds.opMakeSingleUser(this.cmdCtx); }
  reorderDevice(targetId: string, nodeId: string, newIndex: number): Promise<boolean> {
    return cmds.opReorderDevice(this.cmdCtx, targetId, nodeId, newIndex);
  }
  rebindDeviceGroup(nodeId: string, groupId: string): Promise<boolean> {
    return cmds.opRebindDeviceGroup(this.cmdCtx, nodeId, groupId);
  }

  /** 清理防抖与横幅定时器（供测试隔离或卸载清理使用）。 */
  disposeTimers(): void {
    clearTimer();
    this.clearBannerError();
  }
}

export const nodeEditor = new NodeEditorStore();
