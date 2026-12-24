// M8.3 工程模板选择器状态仓库（Svelte 5 Runes）：管理弹窗显隐、模板列表加载与错误提示。

import type { ProjectTemplateDto } from '../api';
import { listProjectTemplates } from './dawM8';

class TemplatePickerStore {
  open = $state(false);
  loading = $state(false);
  templates = $state<ProjectTemplateDto[]>([]);
  error = $state<string | null>(null);

  private loadSeq = 0;

  /** 打开工程模板选择器弹窗并异步加载最新内置模板目录。 */
  openModal(): void {
    this.open = true;
    void this.loadTemplates();
  }

  /** 关闭工程模板选择器弹窗并清除临时错误状态。 */
  closeModal(): void {
    this.open = false;
    this.error = null;
  }

  /** 拉取内置工程模板列表，使用递增序号防止并发请求旧结果覆盖新状态。 */
  async loadTemplates(): Promise<void> {
    const seq = ++this.loadSeq;
    this.loading = true;
    this.error = null;
    try {
      const list = await listProjectTemplates();
      if (seq !== this.loadSeq) return;
      this.templates = list;
    } catch (err) {
      if (seq !== this.loadSeq) return;
      this.error = err instanceof Error ? err.message : String(err);
    } finally {
      if (seq === this.loadSeq) this.loading = false;
    }
  }
}

export const templatePicker = new TemplatePickerStore();
