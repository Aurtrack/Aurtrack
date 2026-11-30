<script lang="ts">
  // 节点组对外接口端口列表编辑器：支持增删、上下排序与标量范围/默认值/单位编辑。

  import type { GroupSocketDto } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { SOCKET_TYPES } from '../../lib/nodes/types';
  import { daw } from '../../lib/stores/daw.svelte';
  import { toSocketType } from '../../lib/stores/nodeEditorOps';
  import { isScalarPort, socketLabelKey } from './nodeUiHelpers';

  interface Props {
    title: string;
    addLabel: string;
    sockets: GroupSocketDto[];
    idPrefix: string;
    onChange: (next: GroupSocketDto[]) => void;
  }

  let { title, addLabel, sockets, idPrefix, onChange }: Props = $props();

  function addSocket(): void {
    const used = new Set(sockets.map((s) => s.id));
    let n = sockets.length + 1;
    while (used.has(`${idPrefix}_${n}`)) n += 1;
    const id = `${idPrefix}_${n}`;
    onChange([
      ...sockets,
      {
        id,
        name: id,
        socket_type: 'control',
        default_value: 0,
        min: null,
        max: null,
        unit: '',
      },
    ]);
  }

  function removeAt(index: number): void {
    onChange(sockets.filter((_, i) => i !== index));
  }

  function moveAt(index: number, delta: -1 | 1): void {
    const target = index + delta;
    if (target < 0 || target >= sockets.length) return;
    const copy = [...sockets];
    const [item] = copy.splice(index, 1);
    copy.splice(target, 0, item);
    onChange(copy);
  }

  function updateAt(index: number, patch: Partial<GroupSocketDto>): void {
    onChange(
      sockets.map((sock, i) => {
        if (i !== index) return sock;
        const merged = { ...sock, ...patch };
        if (!isScalarPort(merged.socket_type)) {
          merged.default_value = null;
          merged.min = null;
          merged.max = null;
          merged.unit = '';
        }
        return merged;
      }),
    );
  }

  function parseOptNum(raw: string): number | null {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return null;
    const num = Number(trimmed);
    return Number.isFinite(num) ? num : null;
  }
</script>

<div class="socket-section">
  <div class="sec-head">
    <span class="sec-title mono">{title} ({sockets.length})</span>
    <button type="button" class="mini" onclick={addSocket}>{addLabel}</button>
  </div>

  {#if sockets.length === 0}
    <div class="sec-empty mono">—</div>
  {:else}
    <div class="sock-list">
      {#each sockets as sock, idx (idx)}
        {@const st = toSocketType(sock.socket_type)}
        <div class="sock-card">
          <div class="sock-row">
            <span class="dot" style:background={SOCKET_COLORS[st]}></span>
            <input
              type="text"
              class="mono"
              placeholder={daw.t('nodes.interface.socketId')}
              value={sock.id}
              oninput={(e) => updateAt(idx, { id: (e.currentTarget as HTMLInputElement).value })}
            />
            <button
              type="button"
              class="mini icon"
              disabled={idx === 0}
              title="上移"
              onclick={() => moveAt(idx, -1)}
            >
              ↑
            </button>
            <button
              type="button"
              class="mini icon"
              disabled={idx === sockets.length - 1}
              title="下移"
              onclick={() => moveAt(idx, 1)}
            >
              ↓
            </button>
            <button
              type="button"
              class="mini danger icon"
              title={daw.t('nodes.interface.removeSocket')}
              onclick={() => removeAt(idx)}
            >
              ×
            </button>
          </div>

          <div class="sock-row">
            <input
              type="text"
              placeholder={daw.t('nodes.interface.socketName')}
              value={sock.name}
              oninput={(e) => updateAt(idx, { name: (e.currentTarget as HTMLInputElement).value })}
            />
            <select
              class="mono"
              value={sock.socket_type}
              onchange={(e) =>
                updateAt(idx, { socket_type: (e.currentTarget as HTMLSelectElement).value })}
            >
              {#each SOCKET_TYPES as opt}
                <option value={opt}>{daw.t(socketLabelKey(opt))}</option>
              {/each}
            </select>
          </div>

          {#if isScalarPort(sock.socket_type)}
            <div class="scalar-grid">
              <label class="mini-field">
                <span class="mono">{daw.t('nodes.interface.defaultVal')}</span>
                <input
                  type="number"
                  class="mono"
                  step={sock.socket_type === 'int' ? 1 : 0.01}
                  value={sock.default_value ?? ''}
                  oninput={(e) =>
                    updateAt(idx, {
                      default_value: parseOptNum((e.currentTarget as HTMLInputElement).value),
                    })}
                />
              </label>
              <label class="mini-field">
                <span class="mono">{daw.t('nodes.interface.minVal')}</span>
                <input
                  type="number"
                  class="mono"
                  step={sock.socket_type === 'int' ? 1 : 0.01}
                  value={sock.min ?? ''}
                  oninput={(e) =>
                    updateAt(idx, {
                      min: parseOptNum((e.currentTarget as HTMLInputElement).value),
                    })}
                />
              </label>
              <label class="mini-field">
                <span class="mono">{daw.t('nodes.interface.maxVal')}</span>
                <input
                  type="number"
                  class="mono"
                  step={sock.socket_type === 'int' ? 1 : 0.01}
                  value={sock.max ?? ''}
                  oninput={(e) =>
                    updateAt(idx, {
                      max: parseOptNum((e.currentTarget as HTMLInputElement).value),
                    })}
                />
              </label>
              <label class="mini-field">
                <span class="mono">{daw.t('nodes.interface.unit')}</span>
                <input
                  type="text"
                  class="mono"
                  value={sock.unit}
                  oninput={(e) =>
                    updateAt(idx, { unit: (e.currentTarget as HTMLInputElement).value })}
                />
              </label>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .socket-section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .sec-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .sec-title {
    font-size: 10px;
    font-weight: 700;
    color: var(--muted);
    letter-spacing: 0.04em;
  }

  .sec-empty {
    text-align: center;
    color: var(--muted);
    font-size: 10px;
    padding: 6px;
    border: 1px dashed var(--line);
  }

  .sock-list { display: flex; flex-direction: column; gap: 6px; }

  .sock-card {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 6px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: 2px;
  }

  .sock-row { display: flex; align-items: center; gap: 4px; }
  .sock-row input,
  .sock-row select {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 1px 5px;
    font-size: 10px;
  }

  .dot { width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0; }
  .mini { padding: 2px 6px; font-size: 10px; }
  .icon { padding: 1px 5px; height: 22px; }

  .scalar-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px;
  }

  .mini-field {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .mini-field span { font-size: 9px; color: var(--muted); }
  .mini-field input {
    width: 100%;
    height: 20px;
    padding: 1px 4px;
    font-size: 10px;
  }
</style>
