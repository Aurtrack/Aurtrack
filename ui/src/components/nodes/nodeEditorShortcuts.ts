// 节点编辑器面板级 Blender 风格快捷键路由器：
// 严格避开输入控件与全局撤销/重做/保存/空格走带键，已消费按键一律 preventDefault + stopPropagation。

import { isEditableElement } from '../../lib/math/keyboardPiano';
import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';

export interface NodeShortcutCallbacks {
  openAddMenuAtPointer: () => void;
  enterChainGroup: () => void;
  frameAll: () => void;
  frameSelection: () => void;
}

/** 处理节点图面板内的键盘事件（返回 `true` 表示已处理并拦截冒泡）。 */
export function dispatchNodePanelKeyDown(
  event: KeyboardEvent,
  callbacks: NodeShortcutCallbacks,
): boolean {
  if (isEditableElement(event.target)) return false;

  const mod = event.ctrlKey || event.metaKey;
  const key = event.key.toLowerCase();

  // 绝不劫持全局撤销/重做/保存与走带空格播放。
  if (mod && (key === 'z' || key === 'y' || key === 's')) return false;
  if (!mod && !event.altKey && !event.shiftKey && event.code === 'Space') return false;

  const consume = (): true => {
    event.preventDefault();
    event.stopPropagation();
    return true;
  };

  if (event.key === 'Escape') {
    if (nodeEditor.addMenu.open) {
      nodeEditor.closeAddMenu();
      return consume();
    }
    if (nodeEditor.selectedNodeIds.length > 0 || nodeEditor.selectedConnKey !== null) {
      nodeEditor.clearSelection();
      return consume();
    }
    return false;
  }

  const insideGroup = nodeEditor.isInsideGroup;

  if (event.key === 'Tab' && !mod && !event.altKey) {
    if (insideGroup) {
      const node = nodeEditor.selectedNodeIds.length === 1 ? nodeEditor.activeNode : null;
      if (node && node.type_id === 'node.group' && node.group_ref) {
        void nodeEditor.enterGroup(node.group_ref, { label: node.label });
      } else {
        void nodeEditor.exitGroup();
      }
    } else {
      callbacks.enterChainGroup();
    }
    return consume();
  }

  if (!insideGroup) return false;

  if (event.shiftKey && !mod && !event.altKey && key === 'a') {
    callbacks.openAddMenuAtPointer();
    return consume();
  }

  if (event.shiftKey && !mod && !event.altKey && key === 'd') {
    void nodeEditor.duplicateSelected();
    return consume();
  }

  if (!mod && !event.altKey && !event.shiftKey && (event.key === 'Delete' || event.key === 'Backspace' || key === 'x')) {
    void nodeEditor.removeSelected();
    return consume();
  }

  if (!mod && !event.altKey && !event.shiftKey && key === 'm') {
    void nodeEditor.toggleMuteOrBypass();
    return consume();
  }

  if (mod && !event.altKey && !event.shiftKey && key === 'g') {
    void nodeEditor.wrapSelection();
    return consume();
  }

  if ((mod && event.altKey && !event.shiftKey && key === 'g') || (!mod && event.altKey && !event.shiftKey && key === 'g')) {
    void nodeEditor.unwrapSelected();
    return consume();
  }

  if (mod && !event.altKey && !event.shiftKey && key === 'a') {
    nodeEditor.selectAllNodes();
    return consume();
  }

  if (!mod && !event.altKey && !event.shiftKey && key === 'n') {
    nodeEditor.toggleInspector();
    return consume();
  }

  if (!mod && !event.altKey && !event.shiftKey && event.key === 'Home') {
    callbacks.frameAll();
    return consume();
  }

  if (!mod && !event.altKey && !event.shiftKey && key === 'f') {
    callbacks.frameSelection();
    return consume();
  }

  return false;
}
