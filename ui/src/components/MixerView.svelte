<script lang="ts">
  // 立体声混音台视图：编排全部轨道条、自定义总线与右侧主总线，接入实时预览与单次撤销手势。

  import { dawApi } from '../lib/api';
  import { daw } from '../lib/stores/daw.svelte';
  import { MASTER_BUS_ID, isMidiTrack } from '../lib/stores/dawHelpers';
  import { telemetry } from '../lib/stores/telemetry.svelte';
  import MixerStrip from './MixerStrip.svelte';

  const project = $derived(daw.project);
</script>

<section class="mixer-view">
  <div class="mixer-toolbar">
    <strong>{daw.t('mixer.title')}</strong>
    <button type="button" onclick={() => void daw.createBus()}>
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

      {#each project.buses as bus (bus.id)}
        <MixerStrip
          stripKind="bus"
          name={bus.name}
          mixer={bus.mixer}
          selected={daw.selectedBusId === bus.id && daw.deviceTarget === 'bus'}
          onSelect={() => daw.selectBus(bus.id)}
          onPreview={(g, p) =>
            dawApi.previewBusMixer(bus.id, g, p, bus.mixer.muted, bus.mixer.solo)}
          onCommitMixer={(patch, gid) => daw.updateBus(bus.id, patch, gid)}
          onDelete={() => void daw.deleteBus(bus.id)}
        />
      {/each}

      <MixerStrip
        stripKind="master"
        name={daw.t('mixer.master')}
        mixer={project.master}
        peakHold={telemetry.masterHold}
        onPreview={(g, p) => dawApi.previewMasterMixer(g, p, project.master.muted)}
        onCommitMixer={(patch, gid) => daw.updateBus(MASTER_BUS_ID, patch, gid)}
      />
    </div>
  {/if}
</section>

<style>
  .mixer-view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-canvas);
    overflow: hidden;
  }

  .mixer-toolbar {
    height: 32px;
    padding: 0 12px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border-hairline);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-shrink: 0;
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
