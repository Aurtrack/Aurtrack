<script lang="ts">
  // 重复区（Repeat Zone）检视器子表单：编辑静态迭代次数（1..=64）与跨迭代携带槽列表并一键同步入口/出口。

  import type {
    GraphNodeDto,
    RepeatCarrySlotDto,
    RepeatZoneSpecDto,
  } from '../../lib/bindings';
  import { SOCKET_COLORS } from '../../lib/nodes/compatibility';
  import { SOCKET_TYPES } from '../../lib/nodes/types';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import { toSocketType } from '../../lib/stores/nodeEditorOps';
  import NumberField from '../NumberField.svelte';
  import { isScalarPort, sanitizeSocketId, socketLabelKey } from './nodeUiHelpers';

  interface Props {
    node: GraphNodeDto;
    spec: RepeatZoneSpecDto;
  }

  let { node, spec }: Props = $props();

  let draftIterations = $state(4);
  let draftSlots = $state<RepeatCarrySlotDto[]>([]);
  let lastSyncedSig = '';

  const specSig = $derived(`${node.id}|${JSON.stringify(spec)}`);

  $effect(() => {
    if (specSig === lastSyncedSig) return;
    lastSyncedSig = specSig;
    draftIterations = Math.max(1, Math.min(64, Math.round(spec.iterations)));
    draftSlots = spec.carry_slots.map((slot) => ({ ...slot }));
  });

  function addCarrySlot(): void {
    const used = new Set(draftSlots.map((s) => s.id));
    let idx = draftSlots.length + 1;
    while (used.has(`carry_${idx}`)) idx += 1;
    const id = `carry_${idx}`;
    draftSlots = [
      ...draftSlots,
      { id, name: `携带 ${idx}`, socket_type: 'control', default_value: 0 },
    ];
  }

  function removeCarrySlot(index: number): void {
    draftSlots = draftSlots.filter((_, i) => i !== index);
  }

  function updateSlot(index: number, patch: Partial<RepeatCarrySlotDto>): void {
    draftSlots = draftSlots.map((slot, i) => {
      if (i !== index) return slot;
      const merged = { ...slot, ...patch };
      if (!isScalarPort(merged.socket_type)) merged.default_value = null;
      return merged;
    });
  }

  function parseOptionalNumber(raw: string): number | null {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return null;
    const parsed = Number(trimmed);
    return Number.isFinite(parsed) ? parsed : null;
  }

  async function applyChanges(): Promise<void> {
    const used = new Set<string>();
    const cleaned: RepeatCarrySlotDto[] = draftSlots.map((slot, idx) => {
      let id = sanitizeSocketId(slot.id, `carry_${idx + 1}`);
      while (used.has(id)) id = `${id}_${idx + 1}`;
      used.add(id);
      const scalar = isScalarPort(slot.socket_type);
      const defVal =
        scalar && slot.default_value !== null && Number.isFinite(slot.default_value)
          ? slot.socket_type === 'int'
            ? Math.round(slot.default_value)
            : slot.default_value
          : null;
      return {
        id,
        name: slot.name.trim() || id,
        socket_type: slot.socket_type,
        default_value: defVal,
      };
    });

    await nodeEditor.setRepeatZoneSpec(node.id, {
      zone_id: spec.zone_id,
      iterations: Math.max(1, Math.min(64, Math.round(draftIterations))),
      carry_slots: cleaned,
    });
  }
</script>

<section class="zone-editor">
  <div class="block-head">
    <span class="block-title mono">{daw.t('nodes.repeat.title')}</span>
    <span class="badge mono">{spec.zone_id}</span>
  </div>

  <div class="field-row">
    <span class="field-label">{daw.t('nodes.repeat.iterations')}</span>
    <div class="iter-field">
      <NumberField
        value={draftIterations}
        min={1}
        max={64}
        step={1}
        precision={0}
        onchange={(v) => (draftIterations = Math.max(1, Math.min(64, Math.round(v))))}
      />
    </div>
  </div>

  <div class="slots-head">
    <span class="field-label">{daw.t('nodes.repeat.carrySlots')} ({draftSlots.length})</span>
    <button type="button" class="mini" onclick={addCarrySlot}>
      {daw.t('nodes.repeat.addSlot')}
    </button>
  </div>

  <div class="slots-list">
    {#each draftSlots as slot, idx (idx)}
      {@const st = toSocketType(slot.socket_type)}
      <div class="slot-item">
        <div class="slot-top">
          <span class="type-dot" style:background={SOCKET_COLORS[st]}></span>
          <input
            type="text"
            class="mono"
            placeholder={daw.t('nodes.repeat.slotId')}
            value={slot.id}
            oninput={(e) => updateSlot(idx, { id: (e.currentTarget as HTMLInputElement).value })}
          />
          <button
            type="button"
            class="mini danger del-btn"
            title={daw.t('nodes.repeat.removeSlot')}
            onclick={() => removeCarrySlot(idx)}
          >
            ×
          </button>
        </div>

        <div class="slot-bottom">
          <input
            type="text"
            placeholder={daw.t('nodes.repeat.slotName')}
            value={slot.name}
            oninput={(e) => updateSlot(idx, { name: (e.currentTarget as HTMLInputElement).value })}
          />
          <select
            class="mono"
            value={slot.socket_type}
            onchange={(e) =>
              updateSlot(idx, { socket_type: (e.currentTarget as HTMLSelectElement).value })}
          >
            {#each SOCKET_TYPES as opt}
              <option value={opt}>{daw.t(socketLabelKey(opt))}</option>
            {/each}
          </select>
        </div>

        {#if isScalarPort(slot.socket_type)}
          <div class="slot-default">
            <span class="def-lbl mono">{daw.t('nodes.interface.defaultVal')}</span>
            <input
              type="number"
              class="mono"
              step={slot.socket_type === 'int' ? 1 : 0.01}
              value={slot.default_value ?? ''}
              oninput={(e) =>
                updateSlot(idx, {
                  default_value: parseOptionalNumber((e.currentTarget as HTMLInputElement).value),
                })}
            />
          </div>
        {/if}
      </div>
    {/each}
  </div>

  <button type="button" class="primary apply-btn" onclick={() => void applyChanges()}>
    {daw.t('nodes.repeat.apply')}
  </button>
</section>

<style>
  .zone-editor {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px;
    background: rgba(124, 58, 237, 0.05);
    border: 1px solid rgba(124, 58, 237, 0.35);
    border-radius: 3px;
  }

  .block-head,
  .slots-head,
  .field-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .block-title {
    font-size: 10px;
    font-weight: 700;
    color: #5b21b6;
    letter-spacing: 0.05em;
  }

  .field-label {
    font-size: 10.5px;
    color: var(--muted);
  }

  .iter-field { width: 96px; }
  .slots-list { display: flex; flex-direction: column; gap: 6px; }

  .slot-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: 2px;
  }

  .slot-top,
  .slot-bottom,
  .slot-default {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .slot-top input,
  .slot-bottom input,
  .slot-bottom select,
  .slot-default input {
    flex: 1;
    min-width: 0;
    height: 22px;
    padding: 1px 5px;
    font-size: 10px;
  }

  .type-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .def-lbl { font-size: 9.5px; color: var(--muted); flex-shrink: 0; }
  .mini { padding: 2px 6px; font-size: 10px; }
  .del-btn { padding: 1px 6px; height: 22px; }
  .apply-btn { width: 100%; padding: 5px 8px; font-size: 10.5px; }
</style>
