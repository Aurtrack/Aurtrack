// 独立浏览器预览模式（无 Tauri 运行时）下的演示数据与本地只读模拟层，
// 避免在纯 `vite dev` 预览界面时因缺少 `__TAURI_INTERNALS__` 而崩溃。

import type {
  AudioDeviceDto,
  DesktopBootstrapDto,
  DeviceParamDto,
  PluginScanResultDto,
  PresetSummaryDto,
  WaveformTileDto,
} from './bindings';

const DEMO_PRESETS: PresetSummaryDto[] = [
  {
    group_id: 'preset.piano.transparent',
    name: '透明立式钢琴',
    description: '由多层谐波振荡器与双指数包络拼装的透明钢琴节点组',
    category: 'instrument',
    node_count: 14,
  },
  {
    group_id: 'preset.synth.basic',
    name: '基础减法合成器',
    description: '锯齿波振荡器 + 梯形低通滤波器 + ADSR 包络',
    category: 'instrument',
    node_count: 8,
  },
  {
    group_id: 'preset.sampler.basic',
    name: '基础立体声采样器',
    description: '支持变调重采样与循环包络的透明采样节点组',
    category: 'instrument',
    node_count: 6,
  },
  {
    group_id: 'preset.fx.lowpass',
    name: '立体声低通滤波',
    description: '带共振与干湿比控制的双声道低通效果器',
    category: 'effect',
    node_count: 5,
  },
  {
    group_id: 'preset.fx.delay',
    name: '立体声回声延迟',
    description: '左右独立反馈与高频阻尼的立体声延迟线',
    category: 'effect',
    node_count: 7,
  },
  {
    group_id: 'preset.fx.gain',
    name: '立体声增益与声像',
    description: '无染线性增益、相位翻转与宽度工具',
    category: 'effect',
    node_count: 3,
  },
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
      master: { gain: 1, pan: 0, muted: false, solo: false },
      buses: [
        {
          id: 'bus-reverb-aux',
          name: '空间延迟总线',
          mixer: { gain: 0.72, pan: 0, muted: false, solo: false },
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
              params: [],
            },
          ],
        },
      ],
      tracks: [
        {
          id: 'trk-demo-piano',
          name: '主奏钢琴',
          kind: 'midi',
          mixer: { gain: 0.88, pan: -0.08, muted: false, solo: false },
          output_bus_id: 'bus-master',
          sends: [{ target_bus_id: 'bus-reverb-aux', gain: 0.28, pre_fader: false }],
          devices: [
            {
              id: 'dev-demo-piano',
              kind: 'node_group',
              name: '透明立式钢琴',
              bypassed: false,
              group_id: 'preset.piano.transparent',
              polyphony: 16,
              plugin_path: null,
              plugin_id: null,
              params: [{ id: 0, value: 0.75 }],
            },
          ],
          clips: [
            {
              id: 'clip-demo-melody',
              name: '主题旋律 A',
              kind: 'midi',
              start_tick: 0,
              duration_tick: 3840 * 4,
              asset_id: null,
              source_offset_frames: null,
              gain: null,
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
        },
        {
          id: 'trk-demo-audio',
          name: '鼓组循环',
          kind: 'audio',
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
              params: [],
            },
          ],
          clips: [
            {
              id: 'clip-demo-drums',
              name: 'Drum Loop 120.wav',
              kind: 'audio',
              start_tick: 0,
              duration_tick: 3840 * 4,
              notes: [],
              asset_id: 'asset-demo-drums',
              source_offset_frames: 0,
              gain: 1,
            },
          ],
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
        is_builtin: true,
      })),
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

export function createDemoPluginScan(): PluginScanResultDto {
  return { plugins: [], failures: [] };
}
