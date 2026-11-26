// Aurtrack 桌面端主状态仓库（Svelte 5 Runes）：承载工程快照、选中态、核心命令与波形瓦片缓存。

import { dawApi, isTauriRuntime, type RenderWavResultDto } from '../api';
import type {
  AudioDeviceDto,
  BusDto,
  ClipDto,
  DesktopBootstrapDto,
  DeviceSlotDto,
  PluginSummaryDto,
  ProjectSnapshotDto,
  TrackDto,
  WaveformTileDto,
} from '../bindings';
import { translate, type I18nKey, type Locale } from '../i18n';
import { DEFAULT_KEYBOARD_OCTAVE, clampOctave } from '../math/keyboardPiano';
import {
  MASTER_BUS_ID,
  findSelectedClip,
  isAudioTrack,
  isMidiTrack,
  reconcileSelection,
  waveformTileKey,
} from './dawHelpers';
import {
  opExportArchive,
  opImportArchive,
  opImportAudioFile,
  opNewProject,
  opOpenProjectFolder,
  opRenderWav,
  opSaveProject,
  type DawOpsContext,
} from './dawProjectOps';
import { telemetry } from './telemetry.svelte';

export type DockTab = 'piano-roll' | 'mixer' | 'devices';

export interface ToastMessage {
  id: number;
  kind: 'info' | 'success' | 'error';
  text: string;
}

const MAX_TILE_CACHE = 96;

class DawStore {
  bootstrap = $state<DesktopBootstrapDto | null>(null);
  audioDevices = $state<AudioDeviceDto[]>([]);
  loading = $state(true);
  previewMode = $state(false);

  selectedTrackId = $state<string | null>(null);
  selectedBusId = $state<string | null>(null);
  selectedClipId = $state<string | null>(null);
  selectedNoteIds = $state<string[]>([]);
  activeTab = $state<DockTab>('piano-roll');
  deviceTarget = $state<'track' | 'bus'>('track');

  keyboardPianoEnabled = $state(true);
  pianoOctave = $state(DEFAULT_KEYBOARD_OCTAVE);
  locale = $state<Locale>('zh-CN');

  toast = $state<ToastMessage | null>(null);
  renderModalOpen = $state(false);
  pluginModalOpen = $state(false);
  renderReport = $state<RenderWavResultDto | null>(null);
  discoveredPlugins = $state<PluginSummaryDto[]>([]);
  pluginScanFailures = $state<string[]>([]);
  pluginSearchPaths = $state<string[]>([]);

  waveformTiles = $state<Record<string, WaveformTileDto>>({});
  private inFlightTiles = new Set<string>();
  private toastSeq = 0;
  private toastTimer: ReturnType<typeof setTimeout> | null = null;
  private refreshPending = false;

  get project(): ProjectSnapshotDto | null {
    return this.bootstrap?.project ?? null;
  }

  get selectedTrack(): TrackDto | null {
    if (!this.project || !this.selectedTrackId) return null;
    return this.project.tracks.find((track) => track.id === this.selectedTrackId) ?? null;
  }

  get selectedBus(): BusDto | null {
    if (!this.project || !this.selectedBusId) return null;
    return this.project.buses.find((bus) => bus.id === this.selectedBusId) ?? null;
  }

  get selectedClipContext(): { track: TrackDto; clip: ClipDto } | null {
    return findSelectedClip(this.project, this.selectedClipId);
  }

  /** 返回当前设备链视图对应的轨道或总线目标。 */
  get activeDeviceOwner():
    | { kind: 'track'; id: string; name: string; devices: DeviceSlotDto[] }
    | { kind: 'bus'; id: string; name: string; devices: DeviceSlotDto[] }
    | null {
    if (this.deviceTarget === 'bus' && this.selectedBus) {
      return { kind: 'bus', id: this.selectedBus.id, name: this.selectedBus.name, devices: this.selectedBus.devices };
    }
    if (this.selectedTrack) {
      return { kind: 'track', id: this.selectedTrack.id, name: this.selectedTrack.name, devices: this.selectedTrack.devices };
    }
    if (this.selectedBus) {
      return { kind: 'bus', id: this.selectedBus.id, name: this.selectedBus.name, devices: this.selectedBus.devices };
    }
    return null;
  }

  private get opsCtx(): DawOpsContext {
    return {
      getBootstrap: () => this.bootstrap,
      getProject: () => this.project,
      getSelectedTrack: () => this.selectedTrack,
      t: (k, p) => this.t(k, p),
      showToast: (text, kind) => this.showToast(text, kind),
      runCommand: (c, a, o) => this.runCommand(c, a, o),
      createTrack: (kind) => this.createTrack(kind),
      createClip: (tid, s, d, aid) => this.createClip(tid, s, d, aid),
      clearWaveforms: () => {
        this.waveformTiles = {};
      },
      setRenderReport: (report) => {
        this.renderReport = report;
      },
    };
  }

  t(key: I18nKey, params?: Record<string, string | number>): string {
    return translate(this.locale, key, params);
  }

  toggleLocale(): void {
    this.locale = this.locale === 'zh-CN' ? 'en' : 'zh-CN';
  }

  setPianoOctave(octave: number): void {
    this.pianoOctave = clampOctave(octave);
  }

  showToast(text: string, kind: ToastMessage['kind'] = 'info'): void {
    this.toastSeq += 1;
    this.toast = { id: this.toastSeq, kind, text };
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => {
      this.toast = null;
    }, 3600);
  }

  selectTrack(trackId: string): void {
    this.selectedTrackId = trackId;
    this.deviceTarget = 'track';
    const track = this.project?.tracks.find((item) => item.id === trackId);
    if (track && !track.clips.some((clip) => clip.id === this.selectedClipId)) {
      this.selectedClipId = track.clips[0]?.id ?? null;
      this.selectedNoteIds = [];
    }
  }

  selectBus(busId: string): void {
    this.selectedBusId = busId;
    this.deviceTarget = 'bus';
  }

  selectClip(trackId: string, clipId: string): void {
    this.selectedTrackId = trackId;
    this.selectedClipId = clipId;
    this.selectedNoteIds = [];
    this.deviceTarget = 'track';
  }

  async init(): Promise<() => void> {
    this.previewMode = !isTauriRuntime();
    this.loading = true;
    try {
      const [boot, devices] = await Promise.all([
        dawApi.getBootstrap(),
        dawApi.listAudioDevices().catch(() => [] as AudioDeviceDto[]),
      ]);
      this.applyBootstrap(boot);
      this.audioDevices = devices;
    } catch (error) {
      this.showToast(String(error), 'error');
    } finally {
      this.loading = false;
    }

    return dawApi.subscribeEvents({
      onProjectChanged: () => void this.refreshBootstrap(),
      onTransportChanged: (ev) => telemetry.applyTransport(ev),
      onTelemetry: (ev) => telemetry.applyTelemetry(ev),
    });
  }

  private applyBootstrap(boot: DesktopBootstrapDto): void {
    this.bootstrap = boot;
    const next = reconcileSelection(boot.project, this.selectedTrackId, this.selectedClipId, this.selectedBusId);
    this.selectedTrackId = next.trackId;
    this.selectedClipId = next.clipId;
    this.selectedBusId = next.busId;
  }

  async refreshBootstrap(): Promise<void> {
    if (this.refreshPending) return;
    this.refreshPending = true;
    try {
      this.applyBootstrap(await dawApi.getBootstrap());
    } catch (error) {
      this.showToast(String(error), 'error');
    } finally {
      this.refreshPending = false;
    }
  }

  async runCommand<T = Record<string, unknown>>(
    cmd: string,
    args: Record<string, unknown> = {},
    options?: { gestureId?: string | null; silent?: boolean },
  ): Promise<T | null> {
    try {
      const res = await dawApi.executeCommand<T>(cmd, args, { gestureId: options?.gestureId ?? null });
      if (res.warnings && res.warnings.length > 0 && !options?.silent) {
        this.showToast(res.warnings[0], 'info');
      }
      await this.refreshBootstrap();
      return res.data;
    } catch (error) {
      this.showToast(error instanceof Error ? error.message : String(error), 'error');
      return null;
    }
  }

  // ---- 工程文件、归档、渲染与媒体导入 ----
  newProject(name: string): Promise<void> { return opNewProject(this.opsCtx, name); }
  openProjectFolder(): Promise<void> { return opOpenProjectFolder(this.opsCtx); }
  saveProject(saveAs = false): Promise<void> { return opSaveProject(this.opsCtx, saveAs); }
  exportArchive(): Promise<void> { return opExportArchive(this.opsCtx); }
  importArchive(): Promise<void> { return opImportArchive(this.opsCtx); }
  importAudioFile(): Promise<void> { return opImportAudioFile(this.opsCtx); }
  renderWav(args: { output_path: string; start_tick?: number; end_tick?: number; sample_rate?: number; analyze: boolean }): Promise<RenderWavResultDto | null> {
    return opRenderWav(this.opsCtx, args);
  }

  async updateProject(patch: Record<string, unknown>, gestureId?: string): Promise<void> {
    await this.runCommand('project.update', patch, { gestureId });
  }

  // ---- 走带、历史与音频设备 ----
  play(): Promise<unknown> { return this.runCommand('transport.play', {}, { silent: true }); }
  stop(rewind = false): Promise<unknown> { return this.runCommand('transport.stop', { rewind }, { silent: true }); }
  togglePlayback(): Promise<unknown> { return telemetry.isPlaying ? this.stop(false) : this.play(); }
  seekTick(tick: number): Promise<unknown> { return this.runCommand('transport.seek', { tick: Math.max(0, Math.round(tick)) }, { silent: true }); }
  toggleLoop(): Promise<void> { return this.project ? this.updateProject({ loop_enabled: !this.project.loop_enabled }) : Promise.resolve(); }
  undo(): Promise<unknown> { return this.runCommand('history.undo', {}); }
  redo(): Promise<unknown> { return this.runCommand('history.redo', {}); }

  async selectAudioDevice(deviceName: string | null): Promise<void> {
    try {
      const active = await dawApi.selectAudioDevice(deviceName);
      this.showToast(this.t('toast.deviceSelected', { name: active }), 'success');
      await this.refreshBootstrap();
    } catch (error) {
      this.showToast(error instanceof Error ? error.message : String(error), 'error');
    }
  }

  // ---- 轨道与总线 ----
  async createTrack(kind: 'midi' | 'audio'): Promise<string | null> {
    const count = (this.project?.tracks.length ?? 0) + 1;
    const res = await this.runCommand<{ track_id: string }>('track.create', {
      name: kind === 'midi' ? `MIDI ${count}` : `Audio ${count}`,
      kind,
    });
    if (res?.track_id) {
      this.selectTrack(res.track_id);
      return res.track_id;
    }
    return null;
  }

  deleteTrack(trackId: string): Promise<unknown> { return this.runCommand('track.delete', { track_id: trackId }); }
  updateTrack(trackId: string, patch: { name?: string; output_bus?: string; gain?: number; pan?: number; muted?: boolean; solo?: boolean }, gestureId?: string): Promise<unknown> {
    return this.runCommand('track.update', { track_id: trackId, ...patch }, { gestureId });
  }
  setTrackSend(trackId: string, targetBus: string, options: { gain?: number; pre_fader?: boolean; remove?: boolean }, gestureId?: string): Promise<unknown> {
    return this.runCommand('track.send_set', { track_id: trackId, target_bus: targetBus, ...options }, { gestureId });
  }

  async createBus(): Promise<void> {
    const index = (this.project?.buses.length ?? 0) + 1;
    const res = await this.runCommand<{ bus_id: string }>('bus.create', {
      name: this.t('mixer.busNameDefault', { index }),
    });
    if (res?.bus_id) this.selectBus(res.bus_id);
  }

  deleteBus(busId: string): Promise<unknown> { return this.runCommand('bus.delete', { bus_id: busId, reassign_to_master: true }); }
  updateBus(busId: string, patch: { name?: string; gain?: number; pan?: number; muted?: boolean; solo?: boolean }, gestureId?: string): Promise<unknown> {
    const args: Record<string, unknown> = { bus_id: busId, ...patch };
    if (busId === MASTER_BUS_ID) delete args.name;
    return this.runCommand('bus.update', args, { gestureId });
  }

  // ---- 片段、音符与试听 ----
  async createClip(trackId: string, startTick: number, durationTick: number, assetId?: string): Promise<void> {
    const track = this.project?.tracks.find((item) => item.id === trackId);
    if (!track) return;
    const args: Record<string, unknown> = {
      track_id: trackId,
      name: `${track.name} #${track.clips.length + 1}`,
      start: Math.max(0, Math.round(startTick)),
      duration: Math.max(240, Math.round(durationTick)),
    };
    if (isAudioTrack(track)) {
      const resolved = assetId ?? this.project?.assets[0]?.id;
      if (!resolved) {
        this.showToast(this.t('timeline.noAudioAsset'), 'info');
        return;
      }
      args.asset_id = resolved;
    }
    const res = await this.runCommand<{ clip_id: string }>('clip.create', args);
    if (res?.clip_id) this.selectClip(trackId, res.clip_id);
  }

  updateClip(trackId: string, clipId: string, patch: { name?: string; start?: number; duration?: number }, gestureId?: string): Promise<unknown> {
    return this.runCommand('clip.update', { track_id: trackId, clip_id: clipId, ...patch }, { gestureId });
  }
  deleteClip(trackId: string, clipId: string): Promise<unknown> { return this.runCommand('clip.delete', { track_id: trackId, clip_id: clipId }); }

  addNote(trackId: string, clipId: string, pitch: number, startTick: number, durationTick: number, velocity = 0.82): Promise<unknown> {
    return this.runCommand('note.add', {
      track_id: trackId,
      clip_id: clipId,
      note: {
        pitch: Math.max(0, Math.min(127, Math.round(pitch))),
        start: Math.max(0, Math.round(startTick)),
        duration: Math.max(60, Math.round(durationTick)),
        velocity: Math.max(0.05, Math.min(1, velocity)),
      },
    });
  }

  updateNote(trackId: string, clipId: string, noteId: string, patch: { pitch?: number; start?: number; duration?: number; velocity?: number }, gestureId?: string): Promise<unknown> {
    return this.runCommand('note.update', { track_id: trackId, clip_id: clipId, note_id: noteId, ...patch }, { gestureId });
  }

  async deleteNotes(trackId: string, clipId: string, noteIds: string[]): Promise<void> {
    if (noteIds.length === 0) return;
    const args: Record<string, unknown> = { track_id: trackId, clip_id: clipId };
    if (noteIds.length === 1) args.note_id = noteIds[0];
    else args.note_ids = noteIds;
    await this.runCommand('note.delete', args);
    this.selectedNoteIds = [];
  }

  async deleteSelection(): Promise<void> {
    const ctx = this.selectedClipContext;
    if (!ctx) return;
    if (this.activeTab === 'piano-roll' && this.selectedNoteIds.length > 0) {
      await this.deleteNotes(ctx.track.id, ctx.clip.id, [...this.selectedNoteIds]);
      return;
    }
    await this.deleteClip(ctx.track.id, ctx.clip.id);
  }

  async auditionSelectedTrack(pitch: number, on: boolean, velocity = 0.82): Promise<void> {
    const track = this.selectedTrack;
    if (!track || !isMidiTrack(track)) return;
    await dawApi.auditionNote(track.id, pitch, velocity, on).catch(() => {});
  }

  // ---- 设备与 CLAP 插件 ----
  async addPresetDevice(groupId: string): Promise<void> {
    const owner = this.activeDeviceOwner;
    if (!owner) {
      this.showToast(this.t('toast.noTrackSelected'), 'info');
      return;
    }
    const args: Record<string, unknown> = { group_id: groupId };
    if (owner.kind === 'track') args.track_id = owner.id;
    else args.bus_id = owner.id;
    await this.runCommand('device.add_group', args);
  }

  async addClapDevice(plugin: PluginSummaryDto): Promise<void> {
    const owner = this.activeDeviceOwner;
    if (!owner) {
      this.showToast(this.t('toast.noTrackSelected'), 'info');
      return;
    }
    const args: Record<string, unknown> = {
      plugin_id: plugin.plugin_id,
      plugin_path: plugin.path,
      name: plugin.name,
    };
    if (owner.kind === 'track') args.track_id = owner.id;
    else args.bus_id = owner.id;
    const ok = await this.runCommand('device.add_clap', args);
    if (ok) this.showToast(this.t('toast.pluginMounted', { name: plugin.name }), 'success');
  }

  removeDevice(deviceId: string): Promise<unknown> { return this.runCommand('device.remove', { device_id: deviceId }); }
  setDeviceBypass(deviceId: string, bypassed: boolean): Promise<unknown> { return this.runCommand('device.set_bypass', { device_id: deviceId, bypassed }); }
  setDevicePolyphony(deviceId: string, polyphony: number): Promise<unknown> { return this.runCommand('device.set_polyphony', { device_id: deviceId, polyphony }); }
  setDeviceParam(deviceId: string, param: string, value: number, gestureId?: string): Promise<unknown> {
    return this.runCommand('device.set_param', { device_id: deviceId, param, value }, { gestureId });
  }

  async scanPlugins(extraPaths?: string[]): Promise<void> {
    try {
      const result = await dawApi.scanPlugins(extraPaths ?? this.pluginSearchPaths);
      this.discoveredPlugins = result.plugins;
      this.pluginScanFailures = result.failures;
    } catch (error) {
      this.showToast(error instanceof Error ? error.message : String(error), 'error');
    }
  }

  requestWaveformTile(assetId: string, levelIndex: number, startBin: number, count: number): WaveformTileDto | null {
    const key = waveformTileKey(assetId, levelIndex, startBin, count);
    const cached = this.waveformTiles[key];
    if (cached) return cached;
    if (this.inFlightTiles.has(key)) return null;

    this.inFlightTiles.add(key);
    void dawApi
      .getWaveformTile(assetId, levelIndex, startBin, count)
      .then((tile) => {
        const keys = Object.keys(this.waveformTiles);
        if (keys.length >= MAX_TILE_CACHE) {
          const trimmed: Record<string, WaveformTileDto> = {};
          for (const keep of keys.slice(keys.length - MAX_TILE_CACHE + 16)) {
            trimmed[keep] = this.waveformTiles[keep];
          }
          trimmed[key] = tile;
          this.waveformTiles = trimmed;
        } else {
          this.waveformTiles = { ...this.waveformTiles, [key]: tile };
        }
      })
      .catch(() => {})
      .finally(() => this.inFlightTiles.delete(key));
    return null;
  }
}

export const daw = new DawStore();
