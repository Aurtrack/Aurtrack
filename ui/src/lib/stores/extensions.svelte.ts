// M6.3 命令面板与扩展系统状态仓库（Svelte 5 Runes）：管理面板显隐、扩展发现列表与动作执行。

import type { ExtensionRunResultDto, ExtensionSummary } from '../api';
import { daw } from './daw.svelte';
import { telemetry } from './telemetry.svelte';

class ExtensionsStore {
  paletteOpen = $state(false);
  items = $state<ExtensionSummary[]>([]);
  loading = $state(false);
  running = $state(false);
  lastResult = $state<ExtensionRunResultDto | null>(null);

  private refreshSeq = 0;

  /** 刷新已发现的内置、用户与工程级扩展摘要（静默执行且不污染命令日志）。 */
  async refresh(): Promise<void> {
    const seq = ++this.refreshSeq;
    this.loading = true;
    try {
      const res = await daw.runCommand<{ extensions: ExtensionSummary[] }>(
        'extension.list',
        {},
        { silent: true, skipRefresh: true, skipLog: true },
      );
      if (seq !== this.refreshSeq) return;
      if (res && Array.isArray(res.extensions)) {
        this.items = res.extensions;
      }
    } finally {
      if (seq === this.refreshSeq) this.loading = false;
    }
  }

  /** 打开命令面板并异步刷新可用扩展列表。 */
  openPalette(): void {
    this.paletteOpen = true;
    void this.refresh();
  }

  /** 关闭命令面板。 */
  closePalette(): void {
    this.paletteOpen = false;
  }

  /** 切换命令面板显隐状态（打开时自动刷新扩展列表）。 */
  togglePalette(): void {
    if (this.paletteOpen) {
      this.closePalette();
    } else {
      this.openPalette();
    }
  }

  /** 按当前编辑器上下文（选中轨道、总线与播放头刻）规划并执行指定扩展动作。 */
  async runAction(
    extensionId: string,
    actionId: string,
    params: Record<string, unknown> = {},
  ): Promise<ExtensionRunResultDto | null> {
    if (this.running) return null;
    this.running = true;
    try {
      const res = await daw.runCommand<ExtensionRunResultDto>('extension.run', {
        extension_id: extensionId,
        action_id: actionId,
        params,
        selected_track_id: daw.selectedTrackId ?? undefined,
        selected_bus_id: daw.selectedBusId ?? undefined,
        playhead_tick: Math.max(0, Math.round(telemetry.transportTick)),
      });
      if (!res) return null;
      this.lastResult = res;
      const toastText = res.message.trim()
        ? res.message
        : daw.t('palette.done', { count: res.executed_commands });
      daw.showToast(toastText, 'success');
      return res;
    } finally {
      this.running = false;
    }
  }
}

export const extensionsStore = new ExtensionsStore();
