<script lang="ts">
  // [08] 命令日志面板：展示最近执行的统一命令流水，内置撤销/重做与清空控制。

  import { daw } from '../lib/stores/daw.svelte';

  const history = $derived(daw.bootstrap?.history ?? null);
</script>

<section class="log-panel">
  <div class="section-head">
    <span class="index">08</span>
    <span class="title">{daw.t('log.title')}</span>
    <span class="rule"></span>
    <span class="meta">{daw.t('log.entries', { count: daw.commandLog.length })}</span>
  </div>

  <div class="log-toolbar">
    <button
      type="button"
      class="mini"
      disabled={!history?.can_undo}
      title={history?.last_undo_label ?? daw.t('transport.undo')}
      onclick={() => void daw.undo()}
    >
      ↶ {daw.t('transport.undo')} ({history?.undo_depth ?? 0})
    </button>
    <button
      type="button"
      class="mini"
      disabled={!history?.can_redo}
      title={history?.last_redo_label ?? daw.t('transport.redo')}
      onclick={() => void daw.redo()}
    >
      ↷ {daw.t('transport.redo')} ({history?.redo_depth ?? 0})
    </button>
    <span class="spacer"></span>
    <button
      type="button"
      class="mini"
      disabled={daw.commandLog.length === 0}
      onclick={() => daw.clearCommandLog()}
    >
      {daw.t('log.clear')}
    </button>
  </div>

  <div class="log-list">
    {#if daw.commandLog.length === 0}
      <div class="empty">{daw.t('log.empty')}</div>
    {:else}
      {#each daw.commandLog as entry (entry.id)}
        <div class="log-row mono" class:failed={!entry.ok}>
          <span class="time">{entry.time}</span>
          <span class="status" class:ok={entry.ok} class:err={!entry.ok}>
            {entry.ok ? daw.t('log.ok') : daw.t('log.err')}
          </span>
          <span class="cmd">{entry.cmd}</span>
          {#if entry.detail}
            <span class="detail" title={entry.detail}>{entry.detail}</span>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
</section>

<style>
  .log-panel {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
  }

  .log-toolbar {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 5px 10px;
    border-bottom: 1px solid var(--line);
    background: var(--pane-head);
    flex-shrink: 0;
  }

  .spacer {
    flex: 1;
  }

  .mini {
    padding: 2px 6px;
    font-size: 10px;
  }

  .log-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    background: var(--surface);
  }

  .empty {
    padding: 18px 12px;
    color: var(--muted);
    font-family: var(--font-mono);
    font-size: 10px;
    text-align: center;
  }

  .log-row {
    display: flex;
    align-items: baseline;
    gap: 6px;
    padding: 4px 10px;
    border-bottom: 1px solid #e6e9ef;
    font-size: 10px;
  }

  .log-row.failed {
    background: var(--danger-tint);
  }

  .time {
    color: var(--muted);
    flex-shrink: 0;
  }

  .status {
    padding: 0 4px;
    font-size: 9px;
    font-weight: 700;
    border: 1px solid var(--line);
    flex-shrink: 0;
  }

  .status.ok {
    border-color: var(--blue);
    color: var(--blue-dark);
    background: var(--blue-tint);
  }

  .status.err {
    border-color: var(--danger);
    color: var(--danger);
    background: var(--danger-tint);
  }

  .cmd {
    color: var(--ink);
    font-weight: 600;
    flex-shrink: 0;
  }

  .detail {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
