<script module lang="ts">
  // 扩展参数表单的默认值构造与类型安全清洗纯函数（供组件与单测共用）。

  import type { ExtensionParamSpec } from '../lib/api';

  /** 根据扩展参数规范生成强类型初始表单值映射。 */
  export function buildDefaultExtensionParams(
    params: readonly ExtensionParamSpec[],
  ): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const p of params) {
      out[p.key] =
        p.kind.type === 'enum' && p.kind.options.length > 0 && !p.kind.options.includes(p.kind.default)
          ? p.kind.options[0]
          : p.kind.default;
    }
    return out;
  }

  /** 按参数规范将表单值钳制与归一化，确保发送至 Rust `extension.run` 的类型合法。 */
  export function sanitizeExtensionParams(
    params: readonly ExtensionParamSpec[],
    values: Record<string, unknown>,
  ): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const { key, kind } of params) {
      const raw = values[key];
      if (kind.type === 'number' || kind.type === 'integer') {
        let num = typeof raw === 'number' ? raw : Number(raw);
        if (!Number.isFinite(num)) num = kind.default;
        if (kind.type === 'integer') num = Math.round(num);
        if (typeof kind.min === 'number') num = Math.max(kind.type === 'integer' ? Math.ceil(kind.min) : kind.min, num);
        if (typeof kind.max === 'number') num = Math.min(kind.type === 'integer' ? Math.floor(kind.max) : kind.max, num);
        out[key] = num;
      } else if (kind.type === 'boolean') {
        out[key] = typeof raw === 'boolean' ? raw : Boolean(raw ?? kind.default);
      } else if (kind.type === 'string') {
        out[key] = typeof raw === 'string' ? raw : String(raw ?? kind.default);
      } else {
        const text = typeof raw === 'string' ? raw : kind.default;
        out[key] = kind.options.includes(text) ? text : (kind.options[0] ?? kind.default);
      }
    }
    return out;
  }
</script>

<script lang="ts">
  // 扩展动作参数表单：根据 `ExtensionParamKind` 自动渲染滑块、整数、开关、文本与枚举控件。

  import type {
    ExtensionActionSummary,
    ExtensionPermission,
    ExtensionSource,
    ExtensionSummary,
  } from '../lib/api';
  import type { I18nKey } from '../lib/i18n';
  import { daw } from '../lib/stores/daw.svelte';

  interface Props {
    extension: ExtensionSummary;
    action: ExtensionActionSummary;
    running: boolean;
    onBack: () => void;
    onSubmit: (params: Record<string, unknown>) => void;
  }

  let { extension, action, running, onBack, onSubmit }: Props = $props();
  let values = $state<Record<string, unknown>>({});

  $effect(() => {
    void extension.id;
    void action.id;
    values = buildDefaultExtensionParams(action.params);
  });

  function setField(key: string, next: unknown): void {
    values = { ...values, [key]: next };
  }

  function sourceKey(source: ExtensionSource): I18nKey {
    return source === 'user' ? 'palette.source.user' : source === 'project' ? 'palette.source.project' : 'palette.source.builtin';
  }

  function permKey(perm: ExtensionPermission): I18nKey {
    return perm === 'read_only' ? 'palette.perm.read_only' : perm === 'render_export' ? 'palette.perm.render_export' : 'palette.perm.edit_document';
  }

  function handleSubmit(event: SubmitEvent): void {
    event.preventDefault();
    if (!running) onSubmit(sanitizeExtensionParams(action.params, values));
  }
</script>

<form class="ext-form" onsubmit={handleSubmit}>
  <div class="ext-head">
    <div class="ext-title-row">
      <strong class="ext-action-title">{action.label}</strong>
      <span class="badge">{daw.t(sourceKey(extension.source))}</span>
      <span
        class="badge"
        class:ok={extension.permissions === 'read_only'}
        class:midi={extension.permissions === 'edit_document'}
        class:audio={extension.permissions === 'render_export'}
      >{daw.t(permKey(extension.permissions))}</span>
    </div>
    <div class="ext-sub mono">{extension.name} · v{extension.version}</div>
    {#if action.description || extension.description}
      <p class="ext-desc">{action.description || extension.description}</p>
    {/if}
  </div>

  {#if action.params.length === 0}
    <div class="no-params mono">{daw.t('palette.noParams')}</div>
  {:else}
    <div class="fields-list">
      {#each action.params as param (param.key)}
        {@const kind = param.kind}
        <div class="field-card">
          {#if kind.type === 'boolean'}
            <label class="bool-row">
              <input type="checkbox" checked={Boolean(values[param.key])} onchange={(e) => setField(param.key, e.currentTarget.checked)} />
              <span class="field-label">{param.label}</span>
            </label>
          {:else}
            <label class="field-label" for={`ext-param-${param.key}`}>{param.label}</label>
            {#if kind.type === 'number'}
              {@const cur = Number(values[param.key] ?? kind.default)}
              {@const hasRange = typeof kind.min === 'number' && typeof kind.max === 'number' && kind.max > kind.min}
              <div class="number-row">
                {#if hasRange}
                  <input type="range" class="range-input" min={kind.min ?? undefined} max={kind.max ?? undefined} step={kind.step ?? 'any'} value={cur} oninput={(e) => setField(param.key, Number(e.currentTarget.value))} />
                {/if}
                <input id={`ext-param-${param.key}`} type="number" class="mono num-input" min={kind.min ?? undefined} max={kind.max ?? undefined} step={kind.step ?? 'any'} value={cur} oninput={(e) => setField(param.key, Number(e.currentTarget.value))} />
              </div>
            {:else if kind.type === 'integer'}
              <input id={`ext-param-${param.key}`} type="number" class="mono" step="1" min={kind.min ?? undefined} max={kind.max ?? undefined} value={Number(values[param.key] ?? kind.default)} oninput={(e) => setField(param.key, Math.round(Number(e.currentTarget.value)))} />
            {:else if kind.type === 'string'}
              <input id={`ext-param-${param.key}`} type="text" class="mono" value={String(values[param.key] ?? '')} oninput={(e) => setField(param.key, e.currentTarget.value)} />
            {:else}
              <select id={`ext-param-${param.key}`} class="mono" value={String(values[param.key] ?? kind.default)} onchange={(e) => setField(param.key, e.currentTarget.value)}>
                {#each kind.options as opt (opt)}
                  <option value={opt}>{opt}</option>
                {/each}
              </select>
            {/if}
          {/if}
          {#if param.description}
            <div class="field-desc">{param.description}</div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}

  <div class="form-actions">
    <button type="button" disabled={running} onclick={onBack}>{daw.t('palette.back')}</button>
    <button type="submit" class="primary" disabled={running}>
      {running ? daw.t('palette.running') : daw.t('palette.run')}
    </button>
  </div>
</form>

<style>
  .ext-form { display: flex; flex-direction: column; gap: 10px; }
  .ext-head { background: var(--surface); border: 1px solid var(--line); padding: 10px 12px; display: flex; flex-direction: column; gap: 4px; }
  .ext-title-row { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; }
  .ext-action-title { font-size: 13px; color: var(--ink); }
  .ext-sub { font-size: 10px; color: var(--muted); }
  .ext-desc { margin: 2px 0 0; font-size: 11px; color: var(--muted); }
  .no-params { padding: 12px; background: var(--surface); border: 1px dashed var(--line-strong); font-size: 11px; color: var(--muted); text-align: center; }
  .fields-list { display: flex; flex-direction: column; gap: 8px; max-height: 44vh; overflow-y: auto; }
  .field-card { background: var(--surface); border: 1px solid var(--line); padding: 8px 10px; display: flex; flex-direction: column; gap: 5px; }
  .field-label { font-family: var(--font-mono); font-size: 10px; font-weight: 700; color: var(--ink); }
  .field-desc { font-size: 10px; color: var(--muted); }
  .bool-row { display: inline-flex; align-items: center; gap: 7px; cursor: pointer; }
  .number-row { display: flex; align-items: center; gap: 8px; }
  .range-input { flex: 1; min-width: 0; }
  .num-input { width: 92px; flex-shrink: 0; }
  .form-actions { display: flex; align-items: center; justify-content: space-between; padding-top: 4px; }
</style>
