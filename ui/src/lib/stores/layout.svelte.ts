// Blender 风格递归二分多工作区状态仓库（Svelte 5 Runes），带防抖 localStorage 持久化。

import {
  closePane,
  countLeaves,
  createDefaultWorkspace,
  createDefaultWorkspaceRoots,
  parsePersistedLayout,
  serializePersistedLayout,
  setPanePanel,
  setSplitRatio,
  splitPane,
  type LayoutNode,
  type PanelKind,
  type SplitDirection,
  type WorkspaceId,
} from '../math/layoutTree';

export {
  PANEL_KINDS,
  PANEL_LABEL_KEYS,
  WORKSPACE_IDS,
  WORKSPACES,
  hasPanel,
  type LayoutNode,
  type PaneNode,
  type PanelKind,
  type SplitDirection,
  type SplitNode,
  type WorkspaceId,
} from '../math/layoutTree';

const STORAGE_KEY = 'aurtrack.v1.layout';

function readStoredLayout() {
  if (typeof window === 'undefined' || typeof localStorage === 'undefined') {
    return null;
  }
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw ? parsePersistedLayout(raw) : null;
  } catch {
    return null;
  }
}

class LayoutStore {
  activeWorkspace = $state<WorkspaceId>('layout');
  root = $state<LayoutNode>(createDefaultWorkspace('layout'));
  leafCount = $derived(countLeaves(this.root));
  canClose = $derived(this.leafCount > 1);

  private workspaceRoots: Record<WorkspaceId, LayoutNode> = createDefaultWorkspaceRoots();
  private saveTimer: ReturnType<typeof setTimeout> | null = null;

  constructor() {
    const stored = readStoredLayout();
    if (stored) {
      this.activeWorkspace = stored.active;
      this.workspaceRoots = stored.roots;
      this.root = stored.roots[stored.active];
    } else {
      this.root = this.workspaceRoots[this.activeWorkspace];
    }
  }

  setWorkspace(id: WorkspaceId): void {
    if (id === this.activeWorkspace) return;
    this.workspaceRoots[this.activeWorkspace] = this.root;
    this.activeWorkspace = id;
    this.root = this.workspaceRoots[id] ?? createDefaultWorkspace(id);
    this.persist();
  }

  setPanel(paneId: string, panel: PanelKind): void {
    this.root = setPanePanel(this.root, paneId, panel);
    this.persist();
  }

  split(paneId: string, direction: SplitDirection): void {
    this.root = splitPane(this.root, paneId, direction);
    this.persist();
  }

  close(paneId: string): void {
    if (!this.canClose) return;
    this.root = closePane(this.root, paneId);
    this.persist();
  }

  setRatio(splitId: string, ratio: number): void {
    this.root = setSplitRatio(this.root, splitId, ratio);
    this.persist();
  }

  reset(): void {
    this.root = createDefaultWorkspace(this.activeWorkspace);
    this.workspaceRoots[this.activeWorkspace] = this.root;
    this.persist();
  }

  private persist(): void {
    if (typeof window === 'undefined' || typeof localStorage === 'undefined') return;
    if (this.saveTimer !== null) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      this.saveTimer = null;
      const roots: Record<WorkspaceId, LayoutNode> = {
        ...this.workspaceRoots,
        [this.activeWorkspace]: this.root,
      };
      this.workspaceRoots = roots;
      try {
        localStorage.setItem(
          STORAGE_KEY,
          serializePersistedLayout({ active: this.activeWorkspace, roots }),
        );
      } catch {
        // 布局偏好写入失败不影响当前会话运行。
      }
    }, 150);
  }
}

export const layout = new LayoutStore();
