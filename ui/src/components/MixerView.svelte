<script lang="ts">
  // [04] 立体声混音台独立模块化面板：编排轨道条、自定义总线与右侧主总线，支持实时预览与单次撤销手势。

  import { dawApi } from '../lib/api';
  import { daw } from '../lib/stores/daw.svelte';
  import { MASTER_BUS_ID, isMidiTrack } from '../lib/stores/dawHelpers';
  import { reachableBusTargets } from '../lib/stores/dawM6';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import MasterMeterPanel from './MasterMeterPanel.svelte';
  import MixerStrip from './MixerStrip.svelte';

  const project = $derived(daw.project);
  let showAnalyzer = $state(true);
</script>

<section class="mixer-view">
  <div class="section-head">
    <span class="index">04</span>
    <span class="title">{daw.t('mixer.title')}</span>
    <span class="rule"></span>
    <button
      type="button"
      class="mini"
      class:active={showAnalyzer}
      onclick={() => (showAnalyzer = !showAnalyzer)}
    >
      {daw.t('meter.toggle')}
    </button>
    <button type="button" class="mini" onclick={() => void daw.createBus()}>
      {daw.t('mixer.addBus')}
    </button>
  </div>

  {#if project}
    <div class="strips-container">
      {#each project.tracks as track, idx (track.id)}
        <MixerStrip
          stripKind={isMidiTrack(track) ? 'midi' : 'audio'}
          name={track.name}
          mixer={track.mixer}
          selected={daw.selectedTrackId === track.id && daw.deviceTarget === 'track'}
          peakHold={telemetry.trackHolds[idx]}
          buses={project.buses}
          outputBusId={track.output_bus_id}
          sends={track.sends}
          onSelect={() => daw.selectTrack(track.id)}
          onPreview={(g, p) =>
            dawApi.previewTrackMixer(track.id, g, p, track.mixer.muted, track.mixer.solo)}
          onCommitMixer={(patch, gid) => daw.updateTrack(track.id, patch, gid)}
          onOutputBusChange={(busId) => void daw.updateTrack(track.id, { output_bus: busId })}
          onSetSend={(targetBus, opts) => void daw.setTrackSend(track.id, targetBus, opts)}
        />
      {/each}

      {#each project.buses as bus, busIdx (bus.id)}
        <MixerStrip
          stripKind="bus"
          name={bus.name}
          mixer={bus.mixer}
          selected={daw.selectedBusId === bus.id && daw.deviceTarget === 'bus'}
          peakHold={telemetry.busHolds[busIdx]}
          buses={reachableBusTargets(bus.id, project.buses)}
          allBuses={project.buses}
          outputBusId={bus.output_bus_id}
          sends={bus.sends}
          onSelect={() => daw.selectBus(bus.id)}
          onPreview={(g, p) =>
            dawApi.previewBusMixer(bus.id, g, p, bus.mixer.muted, bus.mixer.solo)}
          onCommitMixer={(patch, gid) => daw.updateBus(bus.id, patch, gid)}
          onOutputBusChange={(busId) => void daw.updateBus(bus.id, { output_bus: busId })}
          onSetSend={(targetBus, opts) => void daw.setBusSend(bus.id, targetBus, opts)}
          onDelete={() => void daw.deleteBus(bus.id)}
        />
      {/each}

      <MixerStrip
        stripKind="master"
        name={daw.t('mixer.master')}
        mixer={project.master}
        selected={daw.deviceTarget === 'master'}
        peakHold={telemetry.masterHold}
        deviceCount={project.master_devices.length}
        onSelect={() => daw.selectMaster()}
        onPreview={(g, p) => dawApi.previewMasterMixer(g, p, project.master.muted)}
        onCommitMixer={(patch, gid) => daw.updateBus(MASTER_BUS_ID, patch, gid)}
      />

      {#if showAnalyzer}
        <MasterMeterPanel />
      {/if}
    </div>
  {/if}
</section>

<style>
  .mixer-view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--sheet);
    overflow: hidden;
  }

  .mini {
    padding: 2px 7px;
    font-size: 10px;
  }

  .strips-container {
    flex: 1;
    min-height: 0;
    padding: 8px;
    display: flex;
    gap: 8px;
    overflow-x: auto;
    overflow-y: hidden;
  }
</style>
