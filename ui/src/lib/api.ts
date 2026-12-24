// 桌面端 IPC 统一封装层：Tauri 环境内 100% 透传 bindings.ts，纯浏览器预览时降级为只读演示。

import {
  commands,
  events,
  type AudioDeviceDto,
  type DesktopBootstrapDto,
  type DeviceParamDto,
  type InputDeviceDto,
  type MidiInputPortDto,
  type NodeGroupDetailDto,
  type NodeTypeInfoDto,
  type PluginScanResultDto,
  type ProjectChangedEvent,
  type RecordingStatusDto,
  type Result,
  type TelemetryEvent,
  type TransportChangedEvent,
  type UserPresetDto,
  type WaveformTileDto,
} from './bindings';
import {
  createDemoDevices,
  createDemoGroupGraph,
  createDemoInputDevices,
  createDemoMidiInputs,
  createDemoNodeCatalog,
  createDemoParams,
  createDemoPluginScan,
  createDemoUserPresets,
  createDemoWaveformTile,
  discardDemoAutosave,
  executeDemoCommand,
  getDemoBootstrapState,
  getDemoPresetDirectory,
  getDemoRecordingStatus,
  patchDemoRecordingStatus,
  recoverDemoAutosave,
} from './demoFallback';

/** 统一命令返回信封（与 aurtrack-command 的 CommandResponse / ErrorResponse 对齐）。 */
export interface CommandResponseEnvelope<T = Record<string, unknown>> {
  ok: true;
  data: T;
  warnings?: string[];
  undo_token?: string | null;
  revision: number;
  dry_run: boolean;
}

export interface CommandErrorEnvelope {
  ok: false;
  error: {
    code: string;
    message: string;
    details?: unknown;
  };
}

export type CommandEnvelope<T = Record<string, unknown>> =
  | CommandResponseEnvelope<T>
  | CommandErrorEnvelope;

/** `aurtrack-core` 客观音频分析摘要结构。 */
export interface AudioAnalysisDto {
  frames: number;
  sample_rate: number;
  peak_left: number;
  peak_right: number;
  peak_db: number;
  rms_left: number;
  rms_right: number;
  integrated_lufs: number;
  clipping_samples?: number;
  bands: {
    low: number;
    mid: number;
    high: number;
  };
}

/** WAV 离线导出位深选项（与 Rust `WavBitDepth` 对齐）。 */
export type WavBitDepth = 'i16' | 'i24' | 'f32';

/** 离线导出归一化模式（与 Rust `NormalizeMode` 对齐）。 */
export type NormalizeMode = 'none' | 'peak' | 'lufs';

/** `render.wav` 命令成功返回载荷。 */
export interface RenderWavResultDto {
  output_path: string;
  sample_rate: number;
  frames: number;
  duration_seconds: number;
  bit_depth?: string;
  applied_gain?: number;
  analysis: AudioAnalysisDto | null;
}

/** `render.stems` 批量分轨导出命令请求参数。 */
export interface RenderStemsArgs {
  output_dir: string;
  track_ids?: string[];
  bus_ids?: string[];
  include_master?: boolean;
  pre_fader?: boolean;
  start_tick?: number;
  end_tick?: number;
  sample_rate?: number;
  bit_depth?: WavBitDepth;
  normalize_mode?: NormalizeMode;
  normalize_target_db?: number;
  analyze?: boolean;
}

/** 单条已导出分轨 WAV 的结果与客观分析摘要。 */
export interface StemReportDto {
  kind: 'master' | 'track' | 'bus';
  id: string;
  name: string;
  output_path: string;
  frames: number;
  duration_seconds: number;
  applied_gain?: number;
  analysis?: AudioAnalysisDto | null;
}

/** `render.stems` 命令成功返回载荷。 */
export interface RenderStemsResultDto {
  output_dir: string;
  sample_rate: number;
  bit_depth: string;
  pre_fader: boolean;
  stems: StemReportDto[];
}

/** 扩展权限等级（与 `aurtrack_extension::ExtensionPermission` 的 snake_case 序列化对齐）。 */
export type ExtensionPermission = 'read_only' | 'edit_document' | 'render_export';

/** 扩展来源层级（与 `aurtrack_extension::ExtensionSource` 的 snake_case 序列化对齐）。 */
export type ExtensionSource = 'builtin' | 'user' | 'project';

/** 扩展动作参数强类型声明（与 `aurtrack_extension::ExtensionParamKind` 对齐）。 */
export type ExtensionParamKind =
  | { type: 'number'; min?: number | null; max?: number | null; step?: number | null; default: number }
  | { type: 'integer'; min?: number | null; max?: number | null; default: number }
  | { type: 'boolean'; default: boolean }
  | { type: 'string'; default: string }
  | { type: 'enum'; options: string[]; default: string };

/** 单个扩展动作参数元数据规范。 */
export interface ExtensionParamSpec {
  key: string;
  label: string;
  description: string;
  kind: ExtensionParamKind;
}

/** 脱敏后的扩展动作摘要。 */
export interface ExtensionActionSummary {
  id: string;
  label: string;
  description: string;
  kind: string;
  params: ExtensionParamSpec[];
}

/** `extension.list` 返回的脱敏扩展摘要。 */
export interface ExtensionSummary {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string;
  permissions: ExtensionPermission;
  source: ExtensionSource;
  actions: ExtensionActionSummary[];
}

/** `extension.run` 命令成功返回载荷。 */
export interface ExtensionRunResultDto {
  extension_id: string;
  action_id: string;
  message: string;
  executed_commands: number;
  results: unknown[];
}

/** MIDI 表情控制器事件种类输入（与 Rust `MidiExpressionKind` 对齐）。 */
export type MidiExpressionKindInput =
  | { type: 'cc'; controller: number }
  | { type: 'pitch_bend' };

/** 内置工程模板摘要（与 Rust `TemplateSummary` 对齐）。 */
export interface ProjectTemplateDto {
  id: string;
  name: string;
  name_en: string;
  description: string;
  description_en: string;
  bpm: number;
  time_sig_num: number;
  time_sig_den: number;
  track_count: number;
  bus_count: number;
  category: string;
}

/** 音频瞬态检测切分模式。 */
export type SliceTransientsMode = 'split_clips' | 'create_midi_groove';

/** `clip.slice_transients` 命令请求参数。 */
export interface SliceTransientsArgs {
  track_id: string;
  clip_id: string;
  sensitivity?: number;
  min_gap_ms?: number;
  mode?: SliceTransientsMode;
}

/** `clip.slice_transients` 命令成功返回载荷。 */
export type SliceTransientsResultDto =
  | {
      mode: 'split_clips';
      transient_count: number;
      created_clips: number;
      created_clip_ids: string[];
      slice_ticks: number[];
    }
  | {
      mode: 'create_midi_groove';
      transient_count: number;
      created_track_id: string;
      created_clip_id: string;
      note_count: number;
      slice_ticks: number[];
    };

/** 判断当前是否运行在真实 Tauri WebView 宿主内。 */
export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/** 将 specta `Result<T, string>` 解包为异常或数据值，确保调用方无静默吞错。 */
export function unwrapResult<T>(result: Result<T, string>): T {
  if (result.status === 'ok') {
    return result.data;
  }
  throw new Error(result.error);
}

/** 清理参数对象中的 `undefined` 字段，避免触发 Rust `#[serde(deny_unknown_fields)]` 或冗余 null。 */
function stripUndefined(args: Record<string, unknown>): Record<string, unknown> {
  const cleaned: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(args)) {
    if (value !== undefined) {
      cleaned[key] = value;
    }
  }
  return cleaned;
}

export const dawApi = {
  async getBootstrap(): Promise<DesktopBootstrapDto> {
    if (!isTauriRuntime()) {
      return getDemoBootstrapState();
    }
    return unwrapResult(await commands.getBootstrap());
  },

  async recoverAutosave(): Promise<DesktopBootstrapDto> {
    if (!isTauriRuntime()) {
      return recoverDemoAutosave();
    }
    return unwrapResult(await commands.recoverAutosave());
  },

  async discardAutosave(): Promise<void> {
    if (!isTauriRuntime()) {
      discardDemoAutosave();
      return;
    }
    unwrapResult(await commands.discardAutosave());
  },

  async executeCommand<T = Record<string, unknown>>(
    cmd: string,
    args: Record<string, unknown> = {},
    options?: { dryRun?: boolean; gestureId?: string | null },
  ): Promise<CommandResponseEnvelope<T>> {
    if (!isTauriRuntime()) {
      const demo = executeDemoCommand<T>(cmd, stripUndefined(args), options?.dryRun ?? false);
      if (demo) return demo;
      throw new Error(`浏览器预览模式不支持写入命令：${cmd}`);
    }
    const payloadJson = JSON.stringify(stripUndefined(args));
    const raw = unwrapResult(
      await commands.executeCommand(
        cmd,
        payloadJson,
        options?.dryRun ?? null,
        options?.gestureId ?? null,
      ),
    );
    const parsed = JSON.parse(raw) as CommandEnvelope<T>;
    if (!parsed.ok) {
      throw new Error(parsed.error?.message || `命令 ${cmd} 执行失败`);
    }
    return parsed;
  },

  async previewTrackMixer(
    trackId: string,
    gain: number,
    pan: number,
    muted: boolean,
    solo: boolean,
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.previewTrackMixer(trackId, gain, pan, muted, solo));
  },

  async previewBusMixer(
    busId: string,
    gain: number,
    pan: number,
    muted: boolean,
    solo: boolean,
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.previewBusMixer(busId, gain, pan, muted, solo));
  },

  async previewMasterMixer(gain: number, pan: number, muted: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.previewMasterMixer(gain, pan, muted));
  },

  async previewDeviceParam(nodeId: string, paramId: number, value: number): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.previewDeviceParam(nodeId, paramId, value));
  },

  async auditionNote(trackId: string, pitch: number, velocity: number, on: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.auditionNote(trackId, pitch, velocity, on));
  },

  async getDeviceParameters(nodeId: string): Promise<DeviceParamDto[]> {
    if (!isTauriRuntime()) {
      return createDemoParams(nodeId);
    }
    return unwrapResult(await commands.getDeviceParameters(nodeId));
  },

  async getWaveformTile(
    assetId: string,
    levelIndex: number,
    startBin: number,
    count: number,
  ): Promise<WaveformTileDto> {
    if (!isTauriRuntime()) {
      return createDemoWaveformTile(assetId, levelIndex, startBin, count);
    }
    return unwrapResult(await commands.getWaveformTile(assetId, levelIndex, startBin, count));
  },

  async getNodeCatalog(): Promise<NodeTypeInfoDto[]> {
    if (!isTauriRuntime()) {
      return createDemoNodeCatalog();
    }
    return unwrapResult(await commands.getNodeCatalog());
  },

  async getGroupGraph(groupId: string): Promise<NodeGroupDetailDto> {
    if (!isTauriRuntime()) {
      return createDemoGroupGraph(groupId);
    }
    return unwrapResult(await commands.getGroupGraph(groupId));
  },

  async loadUiLayout(): Promise<string | null> {
    if (!isTauriRuntime()) {
      return null;
    }
    return unwrapResult(await commands.loadUiLayout());
  },

  async saveUiLayout(layoutJson: string): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.saveUiLayout(layoutJson));
  },

  async listUserPresets(): Promise<UserPresetDto[]> {
    if (!isTauriRuntime()) {
      return createDemoUserPresets();
    }
    return unwrapResult(await commands.listUserPresets());
  },

  async getPresetDirectory(): Promise<string | null> {
    if (!isTauriRuntime()) {
      return getDemoPresetDirectory();
    }
    return unwrapResult(await commands.getPresetDirectory());
  },

  async listAudioDevices(): Promise<AudioDeviceDto[]> {
    if (!isTauriRuntime()) {
      return createDemoDevices();
    }
    return unwrapResult(await commands.listAudioDevices());
  },

  async selectAudioDevice(deviceName: string | null): Promise<string> {
    if (!isTauriRuntime()) {
      return deviceName ?? 'Browser Preview (Silent)';
    }
    return unwrapResult(await commands.selectAudioDevice(deviceName));
  },

  async listAudioInputDevices(): Promise<InputDeviceDto[]> {
    if (!isTauriRuntime()) {
      return createDemoInputDevices();
    }
    return unwrapResult(await commands.listAudioInputDevices());
  },

  async selectAudioInputDevice(deviceName: string | null): Promise<RecordingStatusDto> {
    if (!isTauriRuntime()) {
      return patchDemoRecordingStatus({ selected_input_device: deviceName });
    }
    return unwrapResult(await commands.selectAudioInputDevice(deviceName));
  },

  async listMidiInputs(): Promise<MidiInputPortDto[]> {
    if (!isTauriRuntime()) {
      return createDemoMidiInputs();
    }
    return unwrapResult(await commands.listMidiInputs());
  },

  async selectMidiInput(portName: string | null): Promise<RecordingStatusDto> {
    if (!isTauriRuntime()) {
      return patchDemoRecordingStatus({ selected_midi_port: portName });
    }
    return unwrapResult(await commands.selectMidiInput(portName));
  },

  async setArmedTrack(trackId: string | null): Promise<RecordingStatusDto> {
    if (!isTauriRuntime()) {
      return patchDemoRecordingStatus({ armed_track_id: trackId });
    }
    return unwrapResult(await commands.setArmedTrack(trackId));
  },

  async getRecordingStatus(): Promise<RecordingStatusDto> {
    if (!isTauriRuntime()) {
      return getDemoRecordingStatus();
    }
    return unwrapResult(await commands.getRecordingStatus());
  },

  async resetLoudnessMeter(): Promise<void> {
    if (!isTauriRuntime()) return;
    unwrapResult(await commands.resetLoudnessMeter());
  },

  async scanPlugins(searchPaths: string[]): Promise<PluginScanResultDto> {
    if (!isTauriRuntime()) {
      return createDemoPluginScan();
    }
    return unwrapResult(await commands.scanPlugins(searchPaths));
  },

  async openPluginGui(nodeId: string): Promise<void> {
    if (!isTauriRuntime()) {
      throw new Error('浏览器预览模式不支持打开 CLAP 原生插件界面');
    }
    unwrapResult(await commands.openPluginGui(nodeId));
  },

  async closePluginGui(nodeId: string): Promise<void> {
    if (!isTauriRuntime()) {
      throw new Error('浏览器预览模式不支持关闭 CLAP 原生插件界面');
    }
    unwrapResult(await commands.closePluginGui(nodeId));
  },

  async pickProjectFolder(saveMode: boolean): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickProjectFolder(saveMode));
  },

  async pickAudioFile(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickAudioFile());
  },

  async pickMidiFile(saveMode: boolean, defaultName?: string | null): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickMidiFile(saveMode, defaultName ?? null));
  },

  async pickSaveWavPath(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickSaveWavPath());
  },

  async pickArchivePath(saveMode: boolean): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickArchivePath(saveMode));
  },

  async pickPresetPath(saveMode: boolean, defaultName?: string | null): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickPresetPath(saveMode, defaultName ?? null));
  },

  async pickPluginFolder(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickPluginFolder());
  },

  async pickExportDirectory(): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return unwrapResult(await commands.pickExportDirectory());
  },

  async subscribeEvents(handlers: {
    onProjectChanged: (event: ProjectChangedEvent) => void;
    onTransportChanged: (event: TransportChangedEvent) => void;
    onTelemetry: (event: TelemetryEvent) => void;
  }): Promise<() => void> {
    if (!isTauriRuntime()) {
      return () => {};
    }
    const unlisteners = await Promise.all([
      events.projectChangedEvent.listen((e) => handlers.onProjectChanged(e.payload)),
      events.transportChangedEvent.listen((e) => handlers.onTransportChanged(e.payload)),
      events.telemetryEvent.listen((e) => handlers.onTelemetry(e.payload)),
    ]);
    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  },
};
