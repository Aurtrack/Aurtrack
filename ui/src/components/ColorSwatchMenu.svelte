<script lang="ts">
  // M9.3 轨道与总线语义色标选择器：紧凑色点触发器 + 8 色瑞士制图蓝图色盘浮层与清除按钮。

  import { daw } from '../lib/stores/daw.svelte';
  import { TRACK_COLOR_PALETTE, resolveTrackColorHex, resolveTrackColorSwatch } from '../lib/stores/dawM9';

  interface Props {
    color: string | null | undefined;
    onSelect: (colorId: string | null) => void;
  }

  let { color, onSelect }: Props = $props();
  let open = $state(false);
  let pos = $state({ left: 0, top: 0 });
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let popoverEl = $state<HTMLDivElement | null>(null);

  const currentSwatch = $derived(resolveTrackColorSwatch(color));
  const currentHex = $derived(resolveTrackColorHex(color));
  const triggerTitle = $derived(
    currentSwatch ? `${daw.t('track.color')}: ${daw.t(currentSwatch.labelKey)}` : daw.t('track.color'),
  );

  function computePosition(): void {
    const rect = triggerEl?.getBoundingClientRect();
    if (!rect) return;
    const left = Math.min(window.innerWidth - 148, Math.max(8, rect.left));
    const top = rect.bottom + 102 > window.innerHeight ? Math.max(8, rect.top - 102) : rect.bottom + 4;
    pos = { left, top };
  }

  function toggleMenu(event: MouseEvent): void {
    event.stopPropagation();
    if (!open) computePosition();
    open = !open;
  }

  function pickColor(event: MouseEvent, next: string | null): void {
    event.stopPropagation();
    open = false;
    onSelect(next);
  }

  $effect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent): void => {
      const target = event.target as Node | null;
      if (!triggerEl?.contains(target) && !popoverEl?.contains(target)) open = false;
    };
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      open = false;
      triggerEl?.focus();
    };
    const onViewportChange = (event: Event): void => {
      if (event.type === 'scroll' && popoverEl?.contains(event.target as Node | null)) return;
      open = false;
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('scroll', onViewportChange, true);
    window.addEventListener('resize', onViewportChange);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('scroll', onViewportChange, true);
      window.removeEventListener('resize', onViewportChange);
    };
  });
</script>

<span class="swatch-host">
  <button
    bind:this={triggerEl}
    type="button"
    class="swatch-trigger"
    class:unset={!currentHex}
    title={triggerTitle}
    aria-label={triggerTitle}
    aria-haspopup="menu"
    aria-expanded={open}
    onclick={toggleMenu}
  >
    <span class="swatch-dot" style:background={currentHex ?? 'transparent'}></span>
  </button>

  {#if open}
    <div
      bind:this={popoverEl}
      class="swatch-popover"
      role="menu"
      tabindex="-1"
      aria-label={daw.t('track.color')}
      style:left={`${pos.left}px`}
      style:top={`${pos.top}px`}
      onpointerdown={(e) => e.stopPropagation()}
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.stopPropagation()}
    >
      <div class="swatch-grid">
        {#each TRACK_COLOR_PALETTE as swatch (swatch.id)}
          {@const active = currentSwatch?.id === swatch.id}
          <button
            type="button"
            role="menuitemradio"
            aria-checked={active}
            class="swatch-cell"
            class:active
            title={daw.t(swatch.labelKey)}
            aria-label={daw.t(swatch.labelKey)}
            style:background={swatch.hex}
            onclick={(e) => pickColor(e, swatch.id)}
          ></button>
        {/each}
      </div>
      <button type="button" role="menuitem" class="swatch-clear mono" disabled={!color} onclick={(e) => pickColor(e, null)}>
        {daw.t('track.colorClear')}
      </button>
    </div>
  {/if}
</span>

<style>
  .swatch-host { display: inline-flex; align-items: center; flex-shrink: 0; }
  .swatch-trigger { width: 15px; height: 15px; padding: 0; border-radius: var(--radius-sm); background: transparent; border: 1px solid transparent; }
  .swatch-trigger:hover:not(:disabled) { background: var(--selected-tint); border-color: var(--line-strong); }
  .swatch-dot { width: 9px; height: 9px; border-radius: 50%; border: 1px solid rgba(27, 31, 38, 0.25); display: block; }
  .swatch-trigger.unset .swatch-dot { border: 1px dashed var(--line-strong); }
  .swatch-popover { position: fixed; z-index: 95; width: 138px; padding: 7px; background: var(--sheet); border: 1px solid var(--line-strong); border-radius: var(--radius-md); box-shadow: 0 10px 26px rgba(27, 31, 38, 0.18); display: flex; flex-direction: column; gap: 6px; }
  .swatch-grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 5px; }
  .swatch-cell { width: 24px; height: 20px; padding: 0; border: 1px solid rgba(27, 31, 38, 0.22); border-radius: var(--radius-sm); }
  .swatch-cell:hover:not(:disabled) { border-color: var(--ink); transform: scale(1.06); }
  .swatch-cell.active { border-color: var(--ink); box-shadow: inset 0 0 0 2px var(--surface); }
  .swatch-clear { width: 100%; padding: 2px 6px; font-size: 9px; color: var(--muted); background: var(--surface); }
</style>
