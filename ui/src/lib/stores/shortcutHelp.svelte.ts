// M9 全局快捷键速查弹窗状态仓库（Svelte 5 Runes）：管理弹窗显隐开关。

class ShortcutHelpStore {
  open = $state(false);

  /** 打开快捷键速查弹窗。 */
  openModal(): void {
    this.open = true;
  }

  /** 关闭快捷键速查弹窗。 */
  closeModal(): void {
    this.open = false;
  }

  /** 切换快捷键速查弹窗显隐状态。 */
  toggle(): void {
    this.open = !this.open;
  }
}

export const shortcutHelp = new ShortcutHelpStore();
