<script lang="ts">
  // Blender 风格数值拖动控件（‹ value ›）：左右拖拽平滑调值、单击内联键入、支持实时预览回调。

  import { tick } from 'svelte';
  import { daw } from '../lib/stores/daw.svelte';

  interface Props {
    value: number;
    min?: number;
    max?: number;
    step?: number;
    precision?: number;
    suffix?: string;
    disabled?: boolean;
    onPreview?: (value: number) => void;
    onchange: (value: number) => void;
  }

  let {
    value,
    min = -Infinity,
    max = Infinity,
    step = 1,
    precision,
    suffix = '',
    disabled = false,
    onPreview,
    onchange,
  }: Props = $props();

  type Drag = {
    startX: number;
    startValue: number;
    moved: boolean;
  };

  // svelte-ignore state_referenced_locally
  let current = $state(value);
  let editing = $state(false);
  let inputValue = $state('');
  let inputElement = $state<HTMLInputElement | null>(null);
  let dragging = $state(false);
  let dirty = $state(false);
  let drag: Drag | null = null;

  function stepDecimals(stepVal: number): number {
    if (!(stepVal > 0) || !Number.isFinite(stepVal)) return 2;
    return Math.max(0, Math.min(6, Math.ceil(-Math.log10(stepVal))));
  }

  let decimals = $derived(precision ?? stepDecimals(step));

  $effect(() => {
    if (editing || dragging) return;
    if (dirty) {
      if (Math.abs(value - current) < 1e-9) dirty = false;
      return;
    }
    current = value;
  });

  function clamp(next: number): number {
    const safeMin = Number.isFinite(min) ? min : -Infinity;
    const safeMax = Number.isFinite(max) ? max : Infinity;
    const lo = Math.min(safeMin, safeMax);
    const hi = Math.max(safeMin, safeMax);
    return Math.min(hi, Math.max(lo, next));
  }

  function normalize(next: number): number {
    if (!Number.isFinite(next)) return current;
    let result = clamp(next);
    if (step > 0) result = Math.round(result / step) * step;
    result = clamp(result);
    return Number(result.toFixed(6));
  }

  function display(val: number): string {
    const safe = Number.isFinite(val) ? val : 0;
    return `${safe.toFixed(decimals)}${suffix}`;
  }

  function commitValue(next: number): void {
    current = next;
    dirty = true;
    onchange(next);
  }

  function startEdit(): void {
    if (disabled) return;
    editing = true;
    inputValue = current.toFixed(decimals);
    void tick().then(() => {
      inputElement?.focus();
      inputElement?.select();
    });
  }

  function commitEdit(): void {
    if (!editing) return;
    const parsed = Number(inputValue.replace(',', '.').trim());
    editing = false;
    if (Number.isFinite(parsed)) {
      commitValue(normalize(parsed));
    }
  }

  function cancelEdit(): void {
    editing = false;
    dirty = false;
    current = value;
  }

  function stepBy(delta: number): void {
    if (disabled) return;
    commitValue(normalize(current + delta * step));
  }

  function dragStepFor(valueToDrag: number): number {
    if (step <= 0) return 1;
    const magnitude = Math.abs(valueToDrag);
    if (magnitude < 20) return step;
    // 大范围数值按数量级适度放大拖拽灵敏度，避免拖拽 1000+ 数值时过于缓慢。
    return step * Math.max(1, 10 ** Math.floor(Math.log10(magnitude) - 1));
  }

  function handlePointerDown(event: PointerEvent): void {
    if (disabled || event.button !== 0) return;
    event.preventDefault();
    const target = event.currentTarget as HTMLButtonElement | null;
    target?.setPointerCapture(event.pointerId);

    drag = { startX: event.clientX, startValue: current, moved: false };
    dragging = false;
    const dragStep = dragStepFor(current);

    const onMove = (moveEvent: PointerEvent): void => {
      if (!drag) return;
      const delta = moveEvent.clientX - drag.startX;
      if (!drag.moved && Math.abs(delta) < 3) return;
      drag.moved = true;
      dragging = true;
      const fine = moveEvent.shiftKey ? 0.2 : 1;
      const next = normalize(drag.startValue + (delta / 4) * dragStep * fine);
      if (next !== current) {
        current = next;
        onPreview?.(next);
      }
      moveEvent.preventDefault();
    };

    const onUp = (upEvent: PointerEvent): void => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      if (target?.hasPointerCapture(upEvent.pointerId)) {
        target.releasePointerCapture(upEvent.pointerId);
      }
      const wasDragging = drag?.moved ?? false;
      const next = current;
      drag = null;
      dragging = false;
      if (wasDragging) {
        commitValue(next);
      } else {
        startEdit();
      }
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (event.key === 'Enter') {
      commitEdit();
      event.preventDefault();
    } else if (event.key === 'Escape') {
      cancelEdit();
      event.preventDefault();
    } else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault();
      const direction = event.key === 'ArrowUp' ? 1 : -1;
      const next = normalize(current + direction * step);
      inputValue = next.toFixed(decimals);
      commitValue(next);
    }
  }
</script>

<div
  class="number-field"
  class:disabled
  class:dragging
  role="group"
  aria-label={suffix || undefined}
>
  <button
    type="button"
    class="number-step"
    tabindex="-1"
    title={daw.t('number.decrease')}
    {disabled}
    onclick={() => stepBy(-1)}
  >
    ‹
  </button>

  {#if editing}
    <input
      class="number-input mono"
      bind:this={inputElement}
      bind:value={inputValue}
      inputmode="decimal"
      {disabled}
      onblur={commitEdit}
      onkeydown={handleKeydown}
    />
    {#if suffix}<span class="number-suffix mono">{suffix}</span>{/if}
  {:else}
    <button
      type="button"
      class="number-value mono"
      title={daw.t('number.dragHint')}
      {disabled}
      onpointerdown={handlePointerDown}
    >
      <span>{display(current)}</span>
    </button>
  {/if}

  <button
    type="button"
    class="number-step"
    tabindex="-1"
    title={daw.t('number.increase')}
    {disabled}
    onclick={() => stepBy(1)}
  >
    ›
  </button>
</div>

<style>
  .number-field {
    display: flex;
    align-items: stretch;
    min-width: 0;
    height: 24px;
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    background: var(--surface);
    user-select: none;
  }

  .number-field:focus-within,
  .number-field.dragging {
    border-color: var(--blue);
  }

  .number-field.disabled {
    opacity: 0.45;
  }

  .number-step {
    flex: 0 0 15px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--muted);
    font-size: 11px;
    line-height: 1;
    padding: 0;
    opacity: 0.45;
  }

  .number-field:hover .number-step,
  .number-field:focus-within .number-step {
    opacity: 1;
  }

  .number-step:hover:not(:disabled) {
    background: var(--selected-tint);
    color: var(--blue);
    border: 0;
  }

  .number-value {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--ink);
    font-size: 10px;
    line-height: 1;
    text-align: center;
    text-overflow: ellipsis;
    white-space: nowrap;
    padding: 0 3px;
    cursor: ew-resize;
    touch-action: none;
  }

  .number-value:hover:not(:disabled),
  .number-field.dragging .number-value {
    background: transparent;
    color: var(--blue);
    border: 0;
  }

  .number-input {
    flex: 1;
    min-width: 0;
    border: 0;
    background: transparent;
    color: var(--ink);
    font-size: 10px;
    line-height: 1;
    text-align: center;
    padding: 0 3px;
    outline: none;
    user-select: text;
  }

  .number-suffix {
    align-self: center;
    padding-right: 3px;
    color: var(--muted);
    font-size: 9px;
  }
</style>
