<script lang="ts">
  // 节点端口插槽圆点按钮：精确锚定在卡片左/右边缘中点，呈现类型色标与连线拖拽兼容性高亮环。

  import type { PortSpecDto } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { SOCKET_RADIUS } from '../../lib/nodes/geometry';
  import { daw } from '../../lib/stores/daw.svelte';
  import { toSocketType } from '../../lib/stores/nodeEditorOps';
  import {
    computeSocketDragStatus,
    socketLabelKey,
    type WireDragState,
  } from './nodeUiHelpers';

  interface Props {
    nodeId: string;
    port: PortSpecDto;
    direction: 'input' | 'output';
    wireDrag: WireDragState | null;
    onPointerDown: (event: PointerEvent) => void;
  }

  let { nodeId, port, direction, wireDrag, onPointerDown }: Props = $props();

  const st = $derived(toSocketType(port.socket_type));
  const status = $derived(computeSocketDragStatus(nodeId, port, direction, wireDrag));
  const dotDiameter = SOCKET_RADIUS * 2;
  const isMulti = $derived(direction === 'input' && port.multi_input);
</script>

<button
  type="button"
  class="socket-hit"
  class:left={direction === 'input'}
  class:right={direction === 'output'}
  class:compatible={status === 'compatible'}
  class:hovered={status === 'hover'}
  class:dimmed={status === 'dimmed'}
  class:anchor={status === 'anchor'}
  aria-label={`${port.name} (${daw.t(socketLabelKey(st))})`}
  title={`${port.name} · ${daw.t(socketLabelKey(st))}`}
  data-socket-node={nodeId}
  data-socket-port={port.id}
  data-socket-dir={direction}
  data-socket-type={st}
  onpointerdown={onPointerDown}
  onclick={(e) => e.stopPropagation()}
>
  <span
    class="socket-dot"
    class:multi={isMulti}
    style:width={isMulti ? `${dotDiameter - 2}px` : `${dotDiameter}px`}
    style:height={isMulti ? `${dotDiameter + 3}px` : `${dotDiameter}px`}
    style:background={SOCKET_COLORS[st]}
  ></span>
</button>

<style>
  .socket-hit {
    position: absolute;
    top: 50%;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: crosshair;
    z-index: 6;
    transition: transform 0.08s ease, opacity 0.1s ease;
  }

  .socket-hit:hover {
    background: transparent;
    border: 0;
  }

  .socket-hit.left {
    left: 0;
    transform: translate(-50%, -50%);
  }

  .socket-hit.right {
    right: 0;
    transform: translate(50%, -50%);
  }

  .socket-dot {
    display: block;
    border-radius: 50%;
    border: 1.5px solid #ffffff;
    box-shadow: 0 0 0 1px rgba(27, 31, 38, 0.35);
    transition: transform 0.08s ease, box-shadow 0.08s ease;
  }

  .socket-dot.multi {
    border-radius: 4px;
  }

  .socket-hit:hover .socket-dot,
  .socket-hit.anchor .socket-dot {
    transform: scale(1.25);
    box-shadow: 0 0 0 2px var(--blue);
  }

  .socket-hit.compatible .socket-dot {
    transform: scale(1.22);
    box-shadow:
      0 0 0 2px #ffffff,
      0 0 0 4px var(--blue);
  }

  .socket-hit.hovered .socket-dot {
    transform: scale(1.42);
    box-shadow:
      0 0 0 2px #ffffff,
      0 0 0 5px var(--blue);
  }

  .socket-hit.dimmed {
    opacity: 0.25;
  }
</style>
