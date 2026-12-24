<script lang="ts">
  // M8.3 工程模板库选择器弹窗（蓝图浅色主题）：支持 2×2 模板卡片网格、自定义工程名、双击直建与键盘交互。

  import { tick } from 'svelte';
  import type { ProjectTemplateDto } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { daw } from '../lib/stores/daw.svelte';
  import { createProjectFromTemplate } from '../lib/stores/dawM8';
  import { templatePicker } from '../lib/stores/templatePicker.svelte';

  const CATEGORY_KEYS: Readonly<Record<string, I18nKey>> = {
    starter: 'templates.cat.starter',
    electronic: 'templates.cat.electronic',
    lofi: 'templates.cat.lofi',
    mixing: 'templates.cat.mixing',
  };

  let selectedId = $state('');
  let customName = $state('');
  let creating = $state(false);
  let createError = $state<string | null>(null);
  let nameInput = $state<HTMLInputElement | null>(null);
  let prevOpen = false;

  const activeError = $derived(createError ?? templatePicker.error);

  function pickDefaultId(list: readonly ProjectTemplateDto[]): string {
    return list.find((tpl) => tpl.id === 'empty')?.id ?? list[0]?.id ?? '';
  }

  $effect(() => {
    const open = templatePicker.open;
    if (open && !prevOpen) {
      customName = '';
      createError = null;
      creating = false;
      selectedId = pickDefaultId(templatePicker.templates);
      void tick().then(() => nameInput?.focus());
    }
    prevOpen = open;
  });

  $effect(() => {
    const list = templatePicker.templates;
    if (!templatePicker.open) return;
    if (list.length === 0) {
      selectedId = '';
    } else if (!list.some((tpl) => tpl.id === selectedId)) {
      selectedId = pickDefaultId(list);
    }
  });

  const templateTitle = (tpl: ProjectTemplateDto): string => (daw.locale === 'en' ? tpl.name_en : tpl.name);
  const templateDescription = (tpl: ProjectTemplateDto): string => (daw.locale === 'en' ? tpl.description_en : tpl.description);
  const categoryLabel = (cat: string): string => (CATEGORY_KEYS[cat] ? daw.t(CATEGORY_KEYS[cat]) : cat);
  const categoryBadgeClass = (cat: string): string =>
    cat === 'electronic' ? 'midi' : cat === 'lofi' ? 'audio' : cat === 'mixing' ? 'ok' : '';

  function selectTemplate(id: string): void {
    if (creating) return;
    selectedId = id;
    createError = null;
  }

  function handleClose(): void {
    if (creating) return;
    createError = null;
    templatePicker.closeModal();
  }

  async function handleCreate(targetId: string): Promise<void> {
    if (creating || !targetId) return;
    selectedId = targetId;
    creating = true;
    createError = null;
    try {
      const trimmed = customName.trim();
      const res = await createProjectFromTemplate(targetId, trimmed ? trimmed : undefined);
      if (res) {
        customName = '';
        createError = null;
        templatePicker.closeModal();
        daw.showToast(
          daw.t('templates.toastCreated', { name: res.name, tracks: res.track_count, bpm: res.tempo_bpm }),
          'success',
        );
      } else {
        const lastLog = daw.commandLog[0];
        createError = daw.toast?.kind === 'error'
          ? daw.toast.text
          : lastLog && !lastLog.ok ? lastLog.detail : daw.t('templates.empty');
      }
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      createError = msg;
      daw.showToast(msg, 'error');
    } finally {
      creating = false;
    }
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (!templatePicker.open) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      handleClose();
      return;
    }
    if (event.key === 'Enter' && !event.isComposing && !creating && selectedId) {
      const target = event.target;
      if (target instanceof HTMLButtonElement && target.dataset.templateCard !== 'true') {
        return;
      }
      event.preventDefault();
      void handleCreate(selectedId);
    }
  }

  function handleBackdropPointerDown(event: PointerEvent): void {
    if (event.button === 0 && event.target === event.currentTarget) {
      handleClose();
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#if templatePicker.open}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="modal-backdrop" onpointerdown={handleBackdropPointerDown}>
    <div class="modal-panel tpl-panel" role="dialog" aria-modal="true" aria-label={daw.t('templates.title')}>
      <header class="modal-header tpl-header">
        <div class="header-copy">
          <h2>{daw.t('templates.title')}</h2>
          <p class="modal-subtitle">{daw.t('templates.subtitle')}</p>
        </div>
        <button type="button" class="ghost" disabled={creating} aria-label={daw.t('templates.close')} onclick={handleClose}>×</button>
      </header>

      <div class="modal-body">
        <label class="field-row">
          <span class="field-label mono">{daw.t('templates.projectName')}</span>
          <input
            bind:this={nameInput}
            type="text"
            class="name-input"
            placeholder={daw.t('templates.projectNamePlaceholder')}
            disabled={creating}
            bind:value={customName}
          />
        </label>

        {#if activeError}
          <div class="error-box mono" role="alert">{activeError}</div>
        {/if}

        {#if templatePicker.loading && templatePicker.templates.length === 0}
          <div class="empty-box mono">{daw.t('templates.loading')}</div>
        {:else if templatePicker.templates.length === 0}
          <div class="empty-box mono">{daw.t('templates.empty')}</div>
        {:else}
          <div class="template-grid" role="radiogroup" aria-label={daw.t('templates.title')}>
            {#each templatePicker.templates as tpl (tpl.id)}
              {@const isSelected = selectedId === tpl.id}
              <button
                type="button"
                role="radio"
                aria-checked={isSelected}
                data-template-card="true"
                class="tpl-card"
                class:selected={isSelected}
                disabled={creating}
                onclick={() => selectTemplate(tpl.id)}
                ondblclick={() => void handleCreate(tpl.id)}
              >
                <div class="tpl-card-head">
                  <span class="tpl-title">{templateTitle(tpl)}</span>
                  <span class={`badge ${categoryBadgeClass(tpl.category)}`}>
                    {categoryLabel(tpl.category)}
                  </span>
                </div>
                <p class="tpl-desc">{templateDescription(tpl)}</p>
                <div class="tpl-meta mono">
                  {daw.t('templates.meta', {
                    bpm: tpl.bpm,
                    num: tpl.time_sig_num,
                    den: tpl.time_sig_den,
                    tracks: tpl.track_count,
                    buses: tpl.bus_count,
                  })}
                </div>
              </button>
            {/each}
          </div>
        {/if}
      </div>

      <footer class="modal-footer">
        <button type="button" disabled={creating} onclick={handleClose}>{daw.t('templates.close')}</button>
        <button
          type="button"
          class="primary"
          disabled={creating || !selectedId || (templatePicker.loading && templatePicker.templates.length === 0)}
          onclick={() => void handleCreate(selectedId)}
        >{creating ? daw.t('templates.creating') : daw.t('templates.create')}</button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .tpl-panel { width: min(680px, 94vw); }
  .tpl-header { align-items: flex-start; gap: 12px; }
  .header-copy { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .modal-subtitle { margin: 0; font-size: 11px; color: var(--muted); }
  .field-row { display: flex; flex-direction: column; gap: 4px; }
  .field-label { font-size: 10px; font-weight: 600; letter-spacing: 0.04em; color: var(--muted); }
  .name-input { width: 100%; padding: 6px 9px; font-size: 12px; }
  .error-box { padding: 7px 10px; font-size: 10px; color: var(--danger); background: var(--danger-tint); border: 1px solid rgba(220, 38, 38, 0.45); }
  .empty-box { padding: 24px 16px; text-align: center; color: var(--muted); background: var(--surface); border: 1px dashed var(--line-strong); font-size: 10px; }
  .template-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .tpl-card { display: flex; flex-direction: column; align-items: stretch; justify-content: space-between; gap: 8px; width: 100%; padding: 11px 12px; text-align: left; white-space: normal; font-family: var(--font-sans); background: var(--surface); border: 1px solid var(--line); }
  .tpl-card:hover:not(:disabled) { background: var(--selected-tint); border-color: var(--blue); color: var(--ink); }
  .tpl-card.selected { background: var(--selected-tint); border-color: var(--blue); box-shadow: inset 0 0 0 1px var(--blue); color: var(--ink); }
  .tpl-card-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 8px; }
  .tpl-title { font-size: 12px; font-weight: 700; color: var(--ink); line-height: 1.3; }
  .tpl-card.selected .tpl-title { color: var(--blue-dark); }
  .tpl-desc { margin: 0; font-size: 11px; color: var(--muted); line-height: 1.45; }
  .tpl-meta { font-size: 10px; color: var(--blue-dark); padding-top: 6px; border-top: 1px solid var(--line); }
  @media (max-width: 560px) { .template-grid { grid-template-columns: 1fr; } }
</style>
