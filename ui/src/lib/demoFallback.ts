// 独立浏览器预览模式（无 Tauri 运行时）下的演示数据与本地只读模拟层，
// 避免在纯 `vite dev` 预览界面时因缺少 `__TAURI_INTERNALS__` 而崩溃。

import type {
  AudioDeviceDto,
  DesktopBootstrapDto,
  DeviceParamDto,
  InputDeviceDto,
  MidiInputPortDto,
  NodeGroupDetailDto,
  NodeTypeInfoDto,
  PluginScanResultDto,
  PortSpecDto,
  PresetSummaryDto,
  RecordingStatusDto,
  RecoverySummaryDto,
  UserPresetDto,
  WaveformTileDto,
} from './bindings';
import type { CommandResponseEnvelope } from './api';
import {
  cloneSnapshot,
  createDemoExtensions,
  ensureDemoState,
  executeDemoCommand as runDemoM6Command,
  getDemoBootstrapState as readDemoBootstrapState,
  resetDemoBootstrapState as resetDemoM6State,
} from './demoM6';
import {
  discardDemoAutosaveState,
  executeDemoM8Command,
  recoverDemoAutosaveState,
  resetDemoM8Seq,
} from './demoM8';
import { executeDemoM9Command, resetDemoM9Seq } from './demoM9';

export { createDemoExtensions };

export function resetDemoBootstrapState(): void {
  resetDemoM6State();
  resetDemoM8Seq();
  resetDemoM9Seq();
}

const mkPreset = (
  group_id: string, name: string, description: string, category: 'instrument' | 'effect', node_count: number,
): PresetSummaryDto => ({ group_id, name, description, category, node_count });

/** 与 Rust `built_in_preset_summaries` 100% 对齐的 22 项内置透明预设（乐器在前、效果器在后）。 */
const DEMO_PRESETS: PresetSummaryDto[] = [
  mkPreset('preset.piano.transparent', '透明多泛音钢琴', '8 阶非谐性泛音重复区钢琴，公开节点原语直出立体声', 'instrument', 14),
  mkPreset('preset.synth.basic', '基础减法合成器', '锯齿波与失谐副正弦减法合成器，内置低通滤波与 ADSR 包络', 'instrument', 8),
  mkPreset('preset.synth.fm', '透明双算子 FM 合成器', '透明双算子 FM 合成器，包络与力度联动调制指数并驱动载波正弦', 'instrument', 12),
  mkPreset('preset.synth.lead', '透明减法方波主音', 'LFO 脉宽调制方波叠加低八度三角波减法主音，配谐振低通与双曲正切染色', 'instrument', 15),
  mkPreset('preset.synth.pad', '透明宽声场铺底', '4 阶重复区失谐锯齿/三角波宽声场铺底，配立体声低通与 M/S 宽度控制', 'instrument', 16),
  mkPreset('preset.drum.kick', '透明合成底鼓', '指数音高扫描正弦主体叠加带通噪声敲击瞬态与软削波驱动的透明合成底鼓', 'instrument', 18),
  mkPreset('preset.drum.kit', '透明合成鼓组', '按 GM 音高分区的透明合成鼓组（底鼓、军鼓、闭镲与开镲），全由公开原语拼装', 'instrument', 50),
  mkPreset('preset.synth.pluck', '透明拨弦合成器', '5 阶谐波正弦重复区叠加拨片瞬态噪声，配明亮度低通滤波的透明拨弦合成器', 'instrument', 37),
  mkPreset('preset.sampler.basic', '基础立体声采样器', '立体声音频采样回放乐器，支持根频映射与包络调制', 'instrument', 6),
  mkPreset('preset.fx.eq3', '透明三段参数均衡器', '双声道独立三段 RBJ 参数均衡器（低架、中频峰值、高架）', 'effect', 10),
  mkPreset('preset.fx.compressor', '透明立体声压缩器', '立体声联动软拐点前馈压缩器，支持干湿平行混合与补偿增益', 'effect', 9),
  mkPreset('preset.fx.sidechain_compressor', '透明侧链压缩器', '支持外部轨道或总线侧链触发的立体声压缩器，适用于底鼓闪避与动态避让', 'effect', 10),
  mkPreset('preset.fx.limiter', '透明母带限制器', '立体声峰值母带限制器，支持输入驱动、输出上限、释放时间与干湿比', 'effect', 7),
  mkPreset('preset.fx.gate', '透明噪声门', '支持外部侧链触发的立体声噪声门，配备保持时间、衰减深度与干湿比', 'effect', 8),
  mkPreset('preset.fx.saturator', '透明温暖饱和器', '前级增益驱动双声道双曲正切软削波，配高频音色低通滤波与干湿比', 'effect', 8),
  mkPreset('preset.fx.bitcrusher', '透明降采样破碎器', '位深量化与降采样破碎效果器，串联双声道音色低通滤波与干湿混合', 'effect', 13),
  mkPreset('preset.fx.lowpass', '立体声低通滤波', '双声道独立二阶低通滤波器，可调截止频率与共振 Q 值', 'effect', 5),
  mkPreset('preset.fx.delay', '立体声反馈延迟', '立体声反馈延迟效果器，支持延迟时间、反馈量与干湿比', 'effect', 7),
  mkPreset('preset.fx.reverb', '透明多抽头立体声混响', '6 阶重复区错峰反馈梳状延迟混响，内置高频低通阻尼与干湿比', 'effect', 14),
  mkPreset('preset.fx.chorus', '透明立体声合唱', '反相双正弦 LFO 调制双路短延迟合唱效果器，支持速率深度与干湿比', 'effect', 11),
  mkPreset('preset.fx.phaser', '透明四级移相器', '4 阶全通滤波重复区级联反相立体声 LFO 扫频移相器，支持中心频率与共振 Q 值', 'effect', 30),
  mkPreset('preset.fx.gain', '立体声增益', '透明立体声线性增益级，零染色调整轨道与总线电平', 'effect', 3),
];

export function createDemoBootstrap(): DesktopBootstrapDto {
  return {
    revision: 1,
    project_dir: null,
    audio_output_active: false,
    active_audio_device: 'Browser Preview (Silent)',
    last_audio_error: null,
    ipc_session_file: null,
    built_in_presets: DEMO_PRESETS,
    recovery_snapshot: null,
    history: {
      undo_depth: 0,
      redo_depth: 0,
      can_undo: false,
      can_redo: false,
      last_undo_label: null,
      last_redo_label: null,
    },
    project: {
      id: 'proj-demo-01',
      name: 'Aurtrack 演示工程',
      sample_rate: 48_000,
      tempo_bpm: 120,
      time_sig_num: 4,
      time_sig_den: 4,
      length_ticks: 3840 * 8,
      loop_enabled: true,
      loop_start_tick: 0,
      loop_end_tick: 3840 * 4,
      auto_crossfade: true,
      master: { gain: 1, pan: 0, muted: false, solo: false },
      master_devices: [],
      buses: [
        {
          id: 'bus-reverb-aux',
          name: '空间延迟总线',
          color: null,
          mixer: { gain: 0.72, pan: 0, muted: false, solo: false },
          output_bus_id: 'bus-master',
          sends: [],
          devices: [
            {
              id: 'dev-demo-delay',
              kind: 'node_group',
              name: '立体声回声延迟',
              bypassed: false,
              group_id: 'preset.fx.delay',
              polyphony: null,
              plugin_path: null,
              plugin_id: null,
              has_gui: false,
              gui_open: false,
              params: [],
              sidechain_source: null,
              has_sidechain_input: false,
            },
          ],
        },
      ],
      tracks: [
        {
          id: 'trk-demo-piano',
          name: '主奏钢琴',
          kind: 'midi',
          color: null,
          mixer: { gain: 0.88, pan: -0.08, muted: false, solo: false },
          output_bus_id: 'bus-master',
          sends: [{ target_bus_id: 'bus-reverb-aux', gain: 0.28, pre_fader: false }],
          devices: [
            {
              id: 'dev-demo-piano',
              kind: 'node_group',
              name: '透明多泛音钢琴',
              bypassed: false,
              group_id: 'preset.piano.transparent',
              polyphony: 16,
              plugin_path: null,
              plugin_id: null,
              has_gui: false,
              gui_open: false,
              params: [{ id: 0, value: 0.75 }],
              sidechain_source: null,
              has_sidechain_input: false,
            },
          ],
          clips: [
            {
              id: 'clip-demo-melody',
              name: '主题旋律 A',
              kind: 'midi',
              start_tick: 0,
              duration_tick: 3840 * 4,
              muted: false,
              loop_enabled: false,
              loop_length_tick: null,
              asset_id: null,
              source_offset_frames: null,
              gain: null,
              fade_in_frames: null,
              fade_out_frames: null,
              fade_in_curve: null,
              fade_out_curve: null,
              reversed: false,
              playback_rate: 1,
              pitch_semitones: 0,
              preserve_pitch: false,
              cc_events: [],
              notes: [
                { id: 'n1', pitch: 60, start_tick: 0, duration_tick: 960, velocity: 0.82 },
                { id: 'n2', pitch: 64, start_tick: 960, duration_tick: 960, velocity: 0.78 },
                { id: 'n3', pitch: 67, start_tick: 1920, duration_tick: 960, velocity: 0.86 },
                { id: 'n4', pitch: 72, start_tick: 2880, duration_tick: 960, velocity: 0.9 },
                { id: 'n5', pitch: 71, start_tick: 3840, duration_tick: 1440, velocity: 0.8 },
                { id: 'n6', pitch: 67, start_tick: 5280, duration_tick: 480, velocity: 0.74 },
                { id: 'n7', pitch: 69, start_tick: 5760, duration_tick: 1920, velocity: 0.84 },
              ],
            },
          ],
          frozen: false,
          freeze_frames: null,
        },
        {
          id: 'trk-demo-audio',
          name: '鼓组循环',
          kind: 'audio',
          color: null,
          mixer: { gain: 0.82, pan: 0, muted: false, solo: false },
          output_bus_id: 'bus-master',
          sends: [],
          devices: [
            {
              id: 'dev-demo-lp',
              kind: 'node_group',
              name: '立体声低通滤波',
              bypassed: false,
              group_id: 'preset.fx.lowpass',
              polyphony: null,
              plugin_path: null,
              plugin_id: null,
              has_gui: false,
              gui_open: false,
              params: [],
              sidechain_source: null,
              has_sidechain_input: false,
            },
          ],
          clips: [
            {
              id: 'clip-demo-drums',
              name: 'Drum Loop 120.wav',
              kind: 'audio',
              start_tick: 0,
              duration_tick: 3840 * 4,
              muted: false,
              loop_enabled: false,
              loop_length_tick: null,
              notes: [],
              cc_events: [],
              asset_id: 'asset-demo-drums',
              source_offset_frames: 0,
              gain: 1,
              fade_in_frames: null,
              fade_out_frames: null,
              fade_in_curve: null,
              fade_out_curve: null,
              reversed: false,
              playback_rate: 1,
              pitch_semitones: 0,
              preserve_pitch: false,
            },
          ],
          frozen: false,
          freeze_frames: null,
        },
      ],
      assets: [
        {
          id: 'asset-demo-drums',
          name: 'Drum Loop 120.wav',
          relative_path: 'media/demo-drums.wav',
          blake3: 'demo000000000000000000000000000000000000000000000000000000000000',
          sample_rate: 48_000,
          channels: 2,
          frames: 48_000 * 8,
        },
      ],
      groups: DEMO_PRESETS.map((preset) => ({
        id: preset.group_id,
        name: preset.name,
        description: preset.description,
        node_count: preset.node_count,
        is_instrument: preset.category === 'instrument',
        is_builtin: true,
      })),
      automation: [],
      markers: [],
      tempo_events: [],
      time_sig_events: [],
    },
  };
}

export function createDemoParams(nodeId: string): DeviceParamDto[] {
  if (nodeId.includes('delay')) {
    return [
      { id: 0, key: 'delay_ms', name: '延迟时间', min: 10, max: 1200, default_value: 280, current: 280, unit: 'ms' },
      { id: 1, key: 'feedback', name: '反馈量', min: 0, max: 0.92, default_value: 0.38, current: 0.38, unit: '%' },
      { id: 2, key: 'mix', name: '干湿比', min: 0, max: 1, default_value: 0.35, current: 0.35, unit: '%' },
    ];
  }
  return [
    { id: 0, key: 'brightness', name: '明亮度', min: 0, max: 1, default_value: 0.72, current: 0.75, unit: '' },
    { id: 1, key: 'cutoff', name: '截止频率', min: 80, max: 16000, default_value: 4200, current: 4200, unit: 'Hz' },
    { id: 2, key: 'release', name: '释音时间', min: 0.01, max: 3, default_value: 0.45, current: 0.45, unit: 's' },
    { id: 3, key: 'gain', name: '输出增益', min: 0, max: 2, default_value: 1, current: 1, unit: '' },
  ];
}

export function createDemoWaveformTile(
  assetId: string,
  levelIndex: number,
  startBin: number,
  count: number,
): WaveformTileDto {
  const levels = [64, 256, 1024, 4096];
  const samplesPerBin = levels[Math.max(0, Math.min(levelIndex, levels.length - 1))];
  const totalFrames = 48_000 * 8;
  const totalBins = Math.ceil(totalFrames / samplesPerBin);
  const actualCount = Math.max(0, Math.min(count, totalBins - startBin));
  const minLeft: number[] = [];
  const maxLeft: number[] = [];
  const minRight: number[] = [];
  const maxRight: number[] = [];

  for (let i = 0; i < actualCount; i += 1) {
    const idx = startBin + i;
    const beatPhase = ((idx * samplesPerBin) % 24_000) / 24_000;
    const env = Math.exp(-beatPhase * 5.2);
    const ampL = Math.min(0.95, 0.14 + env * 0.78 * (0.7 + 0.3 * Math.sin(idx * 0.7)));
    const ampR = Math.min(0.95, 0.14 + env * 0.75 * (0.7 + 0.3 * Math.cos(idx * 0.63)));
    minLeft.push(-ampL);
    maxLeft.push(ampL);
    minRight.push(-ampR);
    maxRight.push(ampR);
  }

  return {
    asset_id: assetId,
    level_index: levelIndex,
    samples_per_bin: samplesPerBin,
    start_bin: startBin,
    total_bins: totalBins,
    total_frames: totalFrames,
    sample_rate: 48_000,
    min_left: minLeft,
    max_left: maxLeft,
    min_right: minRight,
    max_right: maxRight,
  };
}

export function createDemoDevices(): AudioDeviceDto[] {
  return [{ name: 'Browser Preview (Silent)', is_default: true, channels: 2, sample_rate: 48_000 }];
}

export function createDemoInputDevices(): InputDeviceDto[] {
  return [
    {
      name: 'Browser Preview Mic (Silent)',
      is_default: true,
      default_sample_rate: 48_000,
      default_channels: 2,
    },
  ];
}

export function createDemoMidiInputs(): MidiInputPortDto[] {
  return [];
}

/** 构造默认的空闲录音状态快照（节拍器关闭，默认增益 0.35）。 */
export function createDefaultRecordingStatus(): RecordingStatusDto {
  return {
    phase: 'idle',
    track_id: null,
    count_in_remaining_beats: 0,
    elapsed_frames: 0,
    metronome_enabled: false,
    metronome_gain: 0.35,
    selected_input_device: null,
    selected_midi_port: null,
    armed_track_id: null,
    input_peak_left: 0,
    input_peak_right: 0,
  };
}

let demoRecordingStatus: RecordingStatusDto = createDefaultRecordingStatus();

export function getDemoRecordingStatus(): RecordingStatusDto {
  return { ...demoRecordingStatus };
}

export function patchDemoRecordingStatus(
  patch: Partial<RecordingStatusDto>,
): RecordingStatusDto {
  demoRecordingStatus = { ...demoRecordingStatus, ...patch };
  return { ...demoRecordingStatus };
}

export function createDemoPluginScan(): PluginScanResultDto {
  return { plugins: [], failures: [] };
}

export function createDemoUserPresets(): UserPresetDto[] {
  return [];
}

export function getDemoPresetDirectory(): string | null {
  return null;
}

function demoPort(
  id: string,
  name: string,
  socketType: string,
  opts?: { def?: number; min?: number; max?: number; unit?: string; multi?: boolean },
): PortSpecDto {
  return {
    id,
    name,
    socket_type: socketType,
    default_value: opts?.def ?? null,
    min: opts?.min ?? null,
    max: opts?.max ?? null,
    unit: opts?.unit ?? '',
    multi_input: opts?.multi ?? false,
  };
}

export function createDemoNodeCatalog(): NodeTypeInfoDto[] {
  const monoIn = demoPort('audio', '单声道输入', 'audio_mono');
  const monoOut = demoPort('out', '输出', 'audio_mono');
  const stereoIn = demoPort('audio', '立体声输入', 'audio_stereo');
  const stereoOut = demoPort('out', '输出', 'audio_stereo');
  const ctrlOut = demoPort('out', '输出', 'control');
  return [
    { id: 'note.separate', name: '音符拆解', category: 'input', inputs: [demoPort('note', '音符', 'note')], outputs: [demoPort('freq', '频率', 'control'), demoPort('gate', '门控', 'control'), demoPort('velocity', '力度', 'control')] },
    { id: 'value.float', name: '浮点常量', category: 'input', inputs: [demoPort('value', '数值', 'control', { def: 0 })], outputs: [demoPort('value', '数值', 'control')] },
    { id: 'value.int', name: '整数常量', category: 'input', inputs: [demoPort('value', '整数', 'int', { def: 1 })], outputs: [demoPort('value', '整数', 'int')] },
    { id: 'osc.sine', name: '正弦振荡器', category: 'oscillator', inputs: [demoPort('freq', '频率', 'control', { def: 440, min: 20, max: 20000, unit: 'Hz' })], outputs: [monoOut] },
    { id: 'osc.saw', name: '锯齿波振荡器', category: 'oscillator', inputs: [demoPort('freq', '频率', 'control', { def: 440, min: 20, max: 20000, unit: 'Hz' })], outputs: [monoOut] },
    { id: 'osc.noise', name: '白噪声源', category: 'oscillator', inputs: [demoPort('gain', '增益', 'control', { def: 1, min: 0, max: 2 })], outputs: [monoOut] },
    { id: 'math.add', name: '加法', category: 'math', inputs: [demoPort('a', 'A', 'control', { def: 0 }), demoPort('b', 'B', 'control', { def: 0 })], outputs: [ctrlOut] },
    { id: 'math.mul', name: '乘法', category: 'math', inputs: [demoPort('a', 'A', 'control', { def: 1 }), demoPort('b', 'B', 'control', { def: 1 })], outputs: [ctrlOut] },
    { id: 'env.adsr', name: 'ADSR 包络', category: 'envelope', inputs: [demoPort('gate', '门控', 'control', { def: 0 }), demoPort('attack', '起音', 'control', { def: 0.01, min: 0.001, max: 5, unit: 's' }), demoPort('release', '释音', 'control', { def: 0.35, min: 0.001, max: 10, unit: 's' })], outputs: [ctrlOut] },
    { id: 'filter.biquad.lowpass', name: '二阶低通滤波器', category: 'filter', inputs: [monoIn, demoPort('cutoff', '截止频率', 'control', { def: 2000, min: 20, max: 20000, unit: 'Hz' }), demoPort('q', '共振 Q', 'control', { def: 0.707, min: 0.1, max: 20 })], outputs: [monoOut] },
    { id: 'delay.stereo', name: '立体声反馈延迟', category: 'delay', inputs: [stereoIn, demoPort('time_ms', '延迟时间', 'control', { def: 280, min: 1, max: 2000, unit: 'ms' }), demoPort('feedback', '反馈量', 'control', { def: 0.35, min: 0, max: 0.95 }), demoPort('mix', '干湿比', 'control', { def: 0.25, min: 0, max: 1 })], outputs: [stereoOut] },
    { id: 'buffer.sample', name: '采样回放器', category: 'sampler', inputs: [demoPort('gate', '门控', 'control', { def: 0 }), demoPort('pitch_ratio', '变调比', 'control', { def: 1, min: 0.1, max: 4 })], outputs: [stereoOut] },
    { id: 'stereo.pan', name: '立体声声像', category: 'routing', inputs: [monoIn, demoPort('pan', '声像', 'control', { def: 0, min: -1, max: 1 })], outputs: [stereoOut] },
    { id: 'stereo.gain', name: '立体声增益', category: 'routing', inputs: [stereoIn, demoPort('gain', '增益', 'control', { def: 1, min: 0, max: 4 })], outputs: [stereoOut] },
    { id: 'stereo.mix', name: '立体声混合', category: 'routing', inputs: [demoPort('audio', '立体声输入', 'audio_stereo', { multi: true })], outputs: [stereoOut] },
    { id: 'node.group', name: '子节点组', category: 'group', inputs: [], outputs: [] },
    { id: 'zone.repeat.input', name: '重复区入口', category: 'zone', inputs: [], outputs: [] },
    { id: 'zone.repeat.output', name: '重复区出口', category: 'zone', inputs: [], outputs: [] },
  ];
}

export function createDemoGroupGraph(groupId: string): NodeGroupDetailDto {
  const preset = DEMO_PRESETS.find((item) => item.group_id === groupId);
  if (groupId === 'preset.fx.delay') {
    const inPorts = [
      demoPort('audio', '立体声输入', 'audio_stereo'),
      demoPort('time_ms', '延迟时间', 'control', { def: 280, min: 1, max: 2000, unit: 'ms' }),
      demoPort('feedback', '反馈量', 'control', { def: 0.35, min: 0, max: 0.95, unit: '%' }),
      demoPort('mix', '干湿比', 'control', { def: 0.25, min: 0, max: 1, unit: '%' }),
    ];
    const outPort = demoPort('audio', '立体声输出', 'audio_stereo');
    return {
      id: groupId,
      name: preset?.name ?? '立体声回声延迟',
      is_instrument: false,
      is_builtin: true,
      usage_count: 1,
      inputs: inPorts.map(({ multi_input: _m, ...s }) => s),
      outputs: [{ id: 'audio', name: '立体声输出', socket_type: 'audio_stereo', default_value: null, min: null, max: null, unit: '' }],
      nodes: [
        { id: 'in', type_id: 'group.input', label: '组输入', category: 'group', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [], outputs: inPorts },
        { id: 'delay', type_id: 'delay.stereo', label: '立体声反馈延迟', category: 'delay', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: inPorts, outputs: [demoPort('out', '输出', 'audio_stereo')] },
        { id: 'out', type_id: 'group.output', label: '组输出', category: 'group', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [outPort], outputs: [] },
      ],
      connections: [
        { from_node: 'in', from_port: 'audio', to_node: 'delay', to_port: 'audio', muted: false },
        { from_node: 'in', from_port: 'time_ms', to_node: 'delay', to_port: 'time_ms', muted: false },
        { from_node: 'in', from_port: 'feedback', to_node: 'delay', to_port: 'feedback', muted: false },
        { from_node: 'in', from_port: 'mix', to_node: 'delay', to_port: 'mix', muted: false },
        { from_node: 'delay', from_port: 'out', to_node: 'out', to_port: 'audio', muted: false },
      ],
    };
  }

  const notePort = demoPort('note', '音符输入', 'note');
  const cutoffPort = demoPort('cutoff', '截止频率', 'control', { def: 4200, min: 80, max: 16000, unit: 'Hz' });
  const outAudio = demoPort('audio', '立体声输出', 'audio_stereo');
  return {
    id: groupId,
    name: preset?.name ?? '演示节点组',
    is_instrument: preset ? preset.category === 'instrument' : true,
    is_builtin: Boolean(preset),
    usage_count: 1,
    inputs: [
      { id: 'note', name: '音符输入', socket_type: 'note', default_value: null, min: null, max: null, unit: '' },
      { id: 'cutoff', name: '截止频率', socket_type: 'control', default_value: 4200, min: 80, max: 16000, unit: 'Hz' },
    ],
    outputs: [{ id: 'audio', name: '立体声输出', socket_type: 'audio_stereo', default_value: null, min: null, max: null, unit: '' }],
    nodes: [
      { id: 'in', type_id: 'group.input', label: '组输入', category: 'group', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [], outputs: [notePort, cutoffPort] },
      { id: 'sep', type_id: 'note.separate', label: '音符拆解', category: 'input', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [notePort], outputs: [demoPort('freq', '频率', 'control'), demoPort('gate', '门控', 'control')] },
      { id: 'osc', type_id: 'osc.saw', label: '锯齿波振荡器', category: 'oscillator', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [demoPort('freq', '频率', 'control', { def: 440, min: 20, max: 20000, unit: 'Hz' })], outputs: [demoPort('out', '输出', 'audio_mono')] },
      { id: 'flt', type_id: 'filter.biquad.lowpass', label: '二阶低通滤波器', category: 'filter', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [demoPort('audio', '单声道输入', 'audio_mono'), cutoffPort], outputs: [demoPort('out', '输出', 'audio_mono')] },
      { id: 'env', type_id: 'env.adsr', label: 'ADSR 包络', category: 'envelope', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [{ key: 'release', value: 0.45 }], inputs: [demoPort('gate', '门控', 'control'), demoPort('release', '释音', 'control', { def: 0.35, min: 0.01, max: 5, unit: 's' })], outputs: [demoPort('out', '输出', 'control')] },
      { id: 'amp', type_id: 'math.mul', label: '乘法', category: 'math', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [demoPort('a', 'A', 'audio_mono'), demoPort('b', 'B', 'control')], outputs: [demoPort('out', '输出', 'audio_mono')] },
      { id: 'pan', type_id: 'stereo.pan', label: '立体声声像', category: 'routing', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [demoPort('audio', '单声道输入', 'audio_mono'), demoPort('pan', '声像', 'control', { def: 0, min: -1, max: 1 })], outputs: [demoPort('out', '输出', 'audio_stereo')] },
      { id: 'out', type_id: 'group.output', label: '组输出', category: 'group', bypassed: false, group_ref: null, asset_ref: null, repeat_zone: null, params: [], inputs: [outAudio], outputs: [] },
    ],
    connections: [
      { from_node: 'in', from_port: 'note', to_node: 'sep', to_port: 'note', muted: false },
      { from_node: 'sep', from_port: 'freq', to_node: 'osc', to_port: 'freq', muted: false },
      { from_node: 'osc', from_port: 'out', to_node: 'flt', to_port: 'audio', muted: false },
      { from_node: 'in', from_port: 'cutoff', to_node: 'flt', to_port: 'cutoff', muted: false },
      { from_node: 'sep', from_port: 'gate', to_node: 'env', to_port: 'gate', muted: false },
      { from_node: 'flt', from_port: 'out', to_node: 'amp', to_port: 'a', muted: false },
      { from_node: 'env', from_port: 'out', to_node: 'amp', to_port: 'b', muted: false },
      { from_node: 'amp', from_port: 'out', to_node: 'pan', to_port: 'audio', muted: false },
      { from_node: 'pan', from_port: 'out', to_node: 'out', to_port: 'audio', muted: false },
    ],
  };
}

/** 读取浏览器预览模式下的可变引导快照状态（包含本地演示写入变更）。 */
export function getDemoBootstrapState(): DesktopBootstrapDto {
  return readDemoBootstrapState(createDemoBootstrap);
}

/** 在浏览器预览模式下尝试执行受支持的 M6/M7/M8/M9 演示命令；未覆盖的命令返回 `null`。 */
export function executeDemoCommand<T = Record<string, unknown>>(
  cmd: string,
  args: Record<string, unknown>,
  dryRun = false,
): CommandResponseEnvelope<T> | null {
  const m6OrM7 = runDemoM6Command<T>(createDemoBootstrap, cmd, args, dryRun);
  if (m6OrM7) return m6OrM7;
  const state = ensureDemoState(createDemoBootstrap);
  const m8 = executeDemoM8Command(state, cmd, args, dryRun);
  if (m8) return { ok: true, data: m8.data as T, revision: state.revision, dry_run: dryRun };
  const m9 = executeDemoM9Command(state, cmd, args, dryRun);
  if (!m9) return null;
  return { ok: true, data: m9.data as T, revision: state.revision, dry_run: dryRun };
}

/** 浏览器预览模式下注入或清除模拟崩溃恢复快照（供界面预览与单元测试使用）。 */
export function setDemoRecoverySnapshot(summary: RecoverySummaryDto | null): void {
  ensureDemoState(createDemoBootstrap).recovery_snapshot = summary;
}

/** 浏览器预览模式下恢复崩溃自动保存快照并返回最新引导快照副本。 */
export function recoverDemoAutosave(): DesktopBootstrapDto {
  return cloneSnapshot(recoverDemoAutosaveState(ensureDemoState(createDemoBootstrap)));
}

/** 浏览器预览模式下放弃并清除崩溃自动保存快照。 */
export function discardDemoAutosave(): void {
  discardDemoAutosaveState(ensureDemoState(createDemoBootstrap));
}
