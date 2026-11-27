<script lang="ts">
  // 递归二分拆分容器：渲染任意深度的左右/上下拆分树，支持 5px 拖拽分隔条即时调比例。

  import {
    layout,
    type LayoutNode,
    type SplitNode,
  } from '../../lib/stores/layout.svelte';
  import LayoutNodeView from './LayoutNodeView.svelte';
  import Pane from './Pane.svelte';

  let { node }: { node: LayoutNode } = $props();
  let container = $state<HTMLDivElement | null>(null);

  function startResize(event: PointerEvent, splitNode: SplitNode): void {
    if (event.button !== 0 || !container) return;
    event.preventDefault();
    event.stopPropagation();

    const splitter = event.currentTarget as HTMLDivElement | null;
    splitter?.setPointerCapture(event.pointerId);
    const rect = container.getBoundingClientRect();

    const onMove = (moveEvent: PointerEvent): void => {
      if (rect.width <= 0 || rect.height <= 0) return;
      const ratio =
        splitNode.direction === 'row'
          ? (moveEvent.clientX - rect.left) / rect.width
          : (moveEvent.clientY - rect.top) / rect.height;
      layout.setRatio(splitNode.id, ratio);
    };

    const onStop = (upEvent: PointerEvent): void => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onStop);
      window.removeEventListener('pointercancel', onStop);
      if (splitter?.hasPointerCapture(upEvent.pointerId)) {
        splitter.releasePointerCapture(upEvent.pointerId);
      }
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
    };

    document.body.style.cursor = splitNode.direction === 'row' ? 'col-resize' : 'row-resize';
    document.body.style.userSelect = 'none';
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onStop);
    window.addEventListener('pointercancel', onStop);
  }
</script>

{#if node.kind === 'pane'}
  <Pane leaf={node} />
{:else}
  <div
    class="layout-split"
    class:row={node.direction === 'row'}
    class:column={node.direction === 'column'}
    bind:this={container}
  >
    <div class="layout-slot" style:flex={`${node.ratio} 1 0%`}>
      <LayoutNodeView node={node.first} />
    </div>
    <div
      class="layout-splitter"
      class:vertical={node.direction === 'column'}
      role="separator"
      aria-orientation={node.direction === 'row' ? 'vertical' : 'horizontal'}
      onpointerdown={(event) => startResize(event, node)}
    ></div>
    <div class="layout-slot" style:flex={`${1 - node.ratio} 1 0%`}>
      <LayoutNodeView node={node.second} />
    </div>
  </div>
{/if}
