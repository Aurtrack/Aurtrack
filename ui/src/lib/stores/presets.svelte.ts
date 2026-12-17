// 透明预设库状态仓库（Svelte 5 Runes）：管理弹窗显隐、用户目录扫描与 .aurpreset 导入/导出/挂载。

import { dawApi } from '../api';
import type { UserPresetDto } from '../bindings';
import { serializeUiLayoutFile } from '../nodes/types';
import { daw } from './daw.svelte';
import { nodeEditor } from './nodeEditor.svelte';

export interface PresetExportResult {
  group_id: string;
  output_path: string;
  group_count: number;
  asset_count: number;
  total_bytes: number;
  has_ui_layout: boolean;
}

export interface PresetImportResult {
  root_group_id: string;
  original_root_group_id: string;
  name: string;
  is_instrument: boolean;
  group_count: number;
  asset_count: number;
  renamed_groups?: Record<string, string>;
  mounted_device_id?: string | null;
  ui_layout_json?: string | null;
  warnings?: string[];
}

function buildSuggestedPresetName(groupId: string, defaultName?: string): string {
  const base = defaultName?.trim() || groupId;
  return base.toLowerCase().endsWith('.aurpreset') ? base : `${base}.aurpreset`;
}

class PresetsStore {
  modalOpen = $state(false);
  userPresets = $state<UserPresetDto[]>([]);
  presetDir = $state<string | null>(null);
  loading = $state(false);
  busy = $state(false);

  private refreshSeq = 0;

  open(): void {
    this.modalOpen = true;
    void this.refresh();
  }

  close(): void {
    this.modalOpen = false;
  }

  async refresh(): Promise<void> {
    const seq = ++this.refreshSeq;
    this.loading = true;
    try {
      const [dir, list] = await Promise.all([
        dawApi.getPresetDirectory().catch(() => this.presetDir),
        dawApi.listUserPresets(),
      ]);
      if (seq !== this.refreshSeq) return;
      this.presetDir = dir;
      this.userPresets = list;
    } catch (error) {
      if (seq === this.refreshSeq) {
        daw.showToast(error instanceof Error ? error.message : String(error), 'error');
      }
    } finally {
      if (seq === this.refreshSeq) this.loading = false;
    }
  }

  async exportGroupPreset(
    groupId: string,
    opts?: { deviceId?: string; defaultName?: string },
  ): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    try {
      const suggested = buildSuggestedPresetName(groupId, opts?.defaultName);
      const path = await dawApi.pickPresetPath(true, suggested).catch(() => null);
      if (!path) return false;

      // 仅当内存中存在已加载或未落盘的节点布局时显式传入，否则留空由后端回退读取工程目录 ui_layout.json。
      const hasLayout = Object.keys(nodeEditor.layoutFile.groups).length > 0;
      const uiLayoutJson = hasLayout ? serializeUiLayoutFile(nodeEditor.layoutFile) : undefined;
      const res = await daw.runCommand<PresetExportResult>(
        'preset.export',
        {
          group_id: groupId,
          device_id: opts?.deviceId,
          output_path: path,
          include_samples: true,
          ui_layout_json: uiLayoutJson,
        },
        { skipRefresh: true },
      );
      if (!res) return false;
      daw.showToast(
        daw.t('presets.toast.exported', {
          groups: res.group_count,
          assets: res.asset_count,
        }),
        'success',
      );
      if (this.modalOpen) void this.refresh();
      return true;
    } finally {
      this.busy = false;
    }
  }

  async importPresetFile(archivePath?: string, mountToActiveOwner = true): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    try {
      const path = archivePath ?? (await dawApi.pickPresetPath(false).catch(() => null));
      if (!path) return false;

      const mountTargetId = mountToActiveOwner ? daw.activeDeviceOwner?.id : undefined;
      const res = await daw.runCommand<PresetImportResult>('preset.import', {
        archive_path: path,
        mount_target_id: mountTargetId,
      });
      if (!res) return false;

      if (typeof res.ui_layout_json === 'string' && res.ui_layout_json.trim().length > 0) {
        nodeEditor.mergeImportedLayout(res.ui_layout_json);
      }

      const base = res.mounted_device_id
        ? daw.t('presets.toast.importedMounted', { name: res.name })
        : daw.t('presets.toast.imported', { name: res.name });
      const warnings = Array.isArray(res.warnings)
        ? res.warnings.filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
        : [];
      const text = warnings.length > 0 ? `${base} — ${warnings.join('；')}` : base;
      daw.showToast(text, 'success');
      return true;
    } finally {
      this.busy = false;
    }
  }

  async mountExistingGroup(groupId: string, label?: string): Promise<boolean> {
    const owner = daw.activeDeviceOwner;
    if (!owner) {
      daw.showToast(daw.t('toast.noTrackSelected'), 'info');
      return false;
    }
    if (this.busy) return false;
    this.busy = true;
    try {
      // 与 DeviceChainView / daw.addPresetDevice 及 DeviceAddGroupArgs（deny_unknown_fields）严格对齐。
      const args: Record<string, unknown> =
        owner.kind === 'track'
          ? { track_id: owner.id, group_id: groupId }
          : { bus_id: owner.id, group_id: groupId };
      const res = await daw.runCommand('device.add_group', args);
      if (!res) return false;
      if (label) daw.showToast(daw.t('presets.toast.loaded', { name: label }), 'success');
      return true;
    } finally {
      this.busy = false;
    }
  }
}

export const presetsStore = new PresetsStore();
