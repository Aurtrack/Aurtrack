<script lang="ts">
  // 第三方 CLAP 插件隔离扫描与浏览器弹窗：管理扫描目录、过滤列表、显示延迟/状态与一键挂载。

  import { dawApi } from '../lib/api';
  import type { PluginSummaryDto } from '../lib/bindings';
  import { daw } from '../lib/stores/daw.svelte';

  let scanning = $state(false);
  let query = $state('');

  const filteredPlugins = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return daw.discoveredPlugins;
    return daw.discoveredPlugins.filter(
      (plugin) =>
        plugin.name.toLowerCase().includes(q) ||
        plugin.vendor.toLowerCase().includes(q) ||
        plugin.path.toLowerCase().includes(q),
    );
  });

  function isInstrument(plugin: PluginSummaryDto): boolean {
    return plugin.kind.toLowerCase().includes('instrument');
  }

  async function addFolder(): Promise<void> {
    const folder = await dawApi.pickPluginFolder().catch(() => null);
    if (!folder) return;
    if (!daw.pluginSearchPaths.includes(folder)) {
      daw.pluginSearchPaths = [...daw.pluginSearchPaths, folder];
    }
  }

  function removeFolder(folder: string): void {
    daw.pluginSearchPaths = daw.pluginSearchPaths.filter((item) => item !== folder);
  }

  async function runScan(): Promise<void> {
    scanning = true;
    try {
      await daw.scanPlugins(daw.pluginSearchPaths);
    } finally {
      scanning = false;
    }
  }

  async function mountPlugin(plugin: PluginSummaryDto): Promise<void> {
    await daw.addClapDevice(plugin);
    daw.pluginModalOpen = false;
  }
</script>

{#if daw.pluginModalOpen}
  <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label={daw.t('plugins.title')}>
    <div class="modal-panel">
      <header class="modal-header">
        <h2>{daw.t('plugins.title')}</h2>
        <button type="button" class="ghost" onclick={() => (daw.pluginModalOpen = false)}>
          ✕
        </button>
      </header>

      <div class="modal-body">
        <div class="scan-bar">
          <input
            type="text"
            class="search-input"
            placeholder={daw.t('plugins.searchPlaceholder')}
            bind:value={query}
          />
          <button type="button" onclick={addFolder}>
            {daw.t('plugins.addFolder')}
          </button>
          <button type="button" class="primary" disabled={scanning} onclick={runScan}>
            {scanning ? daw.t('plugins.scanning') : daw.t('plugins.scan')}
          </button>
        </div>

        {#if daw.pluginSearchPaths.length > 0}
          <div class="folder-chips">
            {#each daw.pluginSearchPaths as folder (folder)}
              <span class="chip mono">
                <span class="chip-text" title={folder}>{folder}</span>
                <button type="button" class="ghost chip-x" onclick={() => removeFolder(folder)}>
                  ×
                </button>
              </span>
            {/each}
          </div>
        {/if}

        {#if filteredPlugins.length === 0}
          <div class="empty-box">{daw.t('plugins.empty')}</div>
        {:else}
          <div class="plugin-list">
            {#each filteredPlugins as plugin (`${plugin.path}:${plugin.plugin_id}`)}
              {@const inst = isInstrument(plugin)}
              <div class="plugin-row">
                <div class="plugin-info">
                  <div class="row-top">
                    <span class="badge" class:midi={inst} class:audio={!inst}>
                      {inst ? daw.t('plugins.kind.instrument') : daw.t('plugins.kind.effect')}
                    </span>
                    <strong>{plugin.name}</strong>
                    <span class="muted">{plugin.vendor}</span>
                    <span class="muted mono">v{plugin.version}</span>
                  </div>
                  <div class="row-meta mono">
                    <span>{daw.t('plugins.latency', { frames: plugin.latency_frames })}</span>
                    <span>{daw.t('plugins.params', { count: plugin.parameter_count })}</span>
                    {#if plugin.has_state}
                      <span class="badge ok">{daw.t('plugins.stateSupported')}</span>
                    {/if}
                  </div>
                  <div class="plugin-path mono" title={plugin.path}>{plugin.path}</div>
                </div>

                <button
                  type="button"
                  class="accent-cyan"
                  disabled={!daw.activeDeviceOwner}
                  onclick={() => void mountPlugin(plugin)}
                >
                  {daw.t('plugins.mount')}
                </button>
              </div>
            {/each}
          </div>
        {/if}

        {#if daw.pluginScanFailures.length > 0}
          <details class="failures-box">
            <summary>
              {daw.t('plugins.failuresTitle', { count: daw.pluginScanFailures.length })}
            </summary>
            <ul>
              {#each daw.pluginScanFailures as failure}
                <li class="mono">{failure}</li>
              {/each}
            </ul>
          </details>
        {/if}
      </div>

      <footer class="modal-footer">
        <button type="button" onclick={() => (daw.pluginModalOpen = false)}>
          {daw.t('plugins.close')}
        </button>
      </footer>
    </div>
  </div>
{/if}

<style>
  .scan-bar {
    display: flex;
    gap: 8px;
  }

  .search-input {
    flex: 1;
    min-width: 0;
  }

  .folder-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    background: var(--bg-input);
    border: 1px solid var(--border-hairline);
    font-size: 10px;
    color: var(--text-secondary);
    max-width: 280px;
  }

  .chip-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chip-x {
    padding: 0 3px;
    font-size: 11px;
  }

  .empty-box {
    padding: 26px 16px;
    text-align: center;
    color: var(--text-muted);
    background: var(--bg-canvas);
    border: 1px dashed var(--border-hairline);
    border-radius: var(--radius-md);
  }

  .plugin-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .plugin-row {
    padding: 10px 12px;
    background: var(--bg-canvas);
    border: 1px solid var(--border-hairline);
    border-radius: var(--radius-md);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .plugin-info {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .row-top,
  .row-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .row-meta {
    font-size: 10px;
    color: var(--text-secondary);
  }

  .muted {
    color: var(--text-muted);
    font-size: 11px;
  }

  .plugin-path {
    font-size: 10px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .failures-box {
    background: var(--danger-dim);
    border: 1px solid rgba(239, 68, 68, 0.4);
    border-radius: var(--radius-md);
    padding: 8px 10px;
    color: #fecaca;
  }

  .failures-box summary {
    cursor: pointer;
    font-weight: 600;
  }

  .failures-box ul {
    margin: 6px 0 0;
    padding-left: 16px;
    font-size: 10px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
</style>
