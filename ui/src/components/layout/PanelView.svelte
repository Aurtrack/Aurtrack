<script lang="ts">
  // 面板类型路由器：将 9 种面板标识符映射到对应独立模块化面板组件。

  import type { PanelKind } from '../../lib/stores/layout.svelte';
  import ClipInspector from '../ClipInspector.svelte';
  import CommandLogPanel from '../CommandLogPanel.svelte';
  import DeviceChainView from '../DeviceChainView.svelte';
  import MixerView from '../MixerView.svelte';
  import NodeEditorPanel from '../nodes/NodeEditorPanel.svelte';
  import PianoRollCanvas from '../PianoRollCanvas.svelte';
  import TimelineCanvas from '../TimelineCanvas.svelte';
  import TrackList from '../TrackList.svelte';
  import TransportPanel from '../TransportPanel.svelte';

  let { kind }: { kind: PanelKind } = $props();
</script>

{#if kind === 'timeline'}
  <TimelineCanvas />
{:else if kind === 'tracks'}
  <TrackList />
{:else if kind === 'clips'}
  <ClipInspector />
{:else if kind === 'mixer'}
  <MixerView />
{:else if kind === 'devices'}
  <DeviceChainView />
{:else if kind === 'transport'}
  <TransportPanel />
{:else if kind === 'piano'}
  <PianoRollCanvas />
{:else if kind === 'nodes'}
  <NodeEditorPanel />
{:else}
  <CommandLogPanel />
{/if}
