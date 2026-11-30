<script lang="ts">
  // 节点图属性检视器「组接口」分页：编辑当前节点组名称、乐器标志与公开输入/输出端口列表。

  import type { GroupSocketDto } from '../../lib/bindings';
  import { daw } from '../../lib/stores/daw.svelte';
  import { nodeEditor } from '../../lib/stores/nodeEditor.svelte';
  import SocketListEditor from './SocketListEditor.svelte';
  import { isScalarPort, sanitizeSocketId } from './nodeUiHelpers';

  const activeGroup = $derived(nodeEditor.activeGroup);

  let draftName = $state('');
  let draftIsInstrument = $state(false);
  let draftInputs = $state<GroupSocketDto[]>([]);
  let draftOutputs = $state<GroupSocketDto[]>([]);
  let lastSyncedSig = '';

  const groupInterfaceSig = $derived(
    activeGroup
      ? `${activeGroup.id}|${activeGroup.name}|${activeGroup.is_instrument}|${JSON.stringify(activeGroup.inputs)}|${JSON.stringify(activeGroup.outputs)}`
      : '',
  );

  $effect(() => {
    if (!activeGroup || groupInterfaceSig === lastSyncedSig) return;
    lastSyncedSig = groupInterfaceSig;
    draftName = activeGroup.name;
    draftIsInstrument = activeGroup.is_instrument;
    draftInputs = activeGroup.inputs.map((s) => ({ ...s }));
    draftOutputs = activeGroup.outputs.map((s) => ({ ...s }));
  });

  function normalizeSockets(list: GroupSocketDto[], prefix: string): GroupSocketDto[] {
    const used = new Set<string>();
    return list.map((sock, idx) => {
      let id = sanitizeSocketId(sock.id, `${prefix}_${idx + 1}`);
      while (used.has(id)) id = `${id}_${idx + 1}`;
      used.add(id);
      const scalar = isScalarPort(sock.socket_type);
      return {
        id,
        name: sock.name.trim() || id,
        socket_type: sock.socket_type,
        default_value: scalar ? sock.default_value : null,
        min: scalar ? sock.min : null,
        max: scalar ? sock.max : null,
        unit: scalar ? sock.unit.trim() : '',
      };
    });
  }

  async function applyInterface(): Promise<void> {
    if (!activeGroup) return;
    await nodeEditor.setGroupInterface({
      name: draftName.trim() || activeGroup.name,
      is_instrument: draftIsInstrument,
      inputs: normalizeSockets(draftInputs, 'in'),
      outputs: normalizeSockets(draftOutputs, 'out'),
    });
  }
</script>

{#if activeGroup}
  <div class="iface-form">
    <div class="meta-box">
      <label class="field-col">
        <span class="field-lbl mono">{daw.t('nodes.interface.name')}</span>
        <input type="text" bind:value={draftName} />
      </label>

      <label class="check-row">
        <input type="checkbox" bind:checked={draftIsInstrument} />
        <span>{daw.t('nodes.interface.isInstrument')}</span>
      </label>
    </div>

    <SocketListEditor
      title={daw.t('nodes.interface.inputs')}
      addLabel={daw.t('nodes.interface.addInput')}
      sockets={draftInputs}
      idPrefix="in"
      onChange={(next) => (draftInputs = next)}
    />

    <SocketListEditor
      title={daw.t('nodes.interface.outputs')}
      addLabel={daw.t('nodes.interface.addOutput')}
      sockets={draftOutputs}
      idPrefix="out"
      onChange={(next) => (draftOutputs = next)}
    />

    <button type="button" class="primary apply-btn" onclick={() => void applyInterface()}>
      {daw.t('nodes.interface.apply')}
    </button>
  </div>
{/if}

<style>
  .iface-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .meta-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: 2px;
  }

  .field-col {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .field-lbl {
    font-size: 10px;
    font-weight: 700;
    color: var(--muted);
  }

  .check-row {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    color: var(--ink);
    cursor: pointer;
  }

  .apply-btn {
    width: 100%;
    padding: 6px 10px;
    font-size: 11px;
  }
</style>
