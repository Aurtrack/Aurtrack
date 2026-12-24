// M6 浏览器预览模式（无 Tauri 运行时）扩展清单与本地命令模拟实现。
// 支持主总线设备槽、总线间路由/发送、批量分轨渲染以及 3 个内置扩展的演示交互。

import type {
  AudioAnalysisDto,
  CommandResponseEnvelope,
  ExtensionRunResultDto,
  ExtensionSummary,
  RenderStemsResultDto,
  StemReportDto,
} from './api';
import type { BusDto, DesktopBootstrapDto, DeviceSlotDto } from './bindings';
import { executeDemoM7Command, resetDemoM7Seq } from './demoM7';
import { applyDemoColorUpdate } from './demoM9';

const MASTER_BUS_ID = 'bus-master';

const PITCH_CLASSES = ['C', 'C#', 'D', 'D#', 'E', 'F', 'F#', 'G', 'G#', 'A', 'A#', 'B'];

/** 返回与 `crates/aurtrack-extension` 对齐的 3 个内置扩展脱敏摘要。 */
export function createDemoExtensions(): ExtensionSummary[] {
  return [
    {
      id: 'builtin.mastering_chain',
      name: '母带处理链',
      version: '1.0.0',
      description: '在主总线快速挂载透明三段均衡、胶水压缩与温暖饱和母带链',
      author: 'Aurtrack',
      permissions: 'edit_document',
      source: 'builtin',
      actions: [
        {
          id: 'apply_mastering_chain',
          label: '应用母带处理链',
          description: '在主总线依次挂载 EQ3、胶水压缩器与温暖饱和器',
          kind: 'builtin',
          params: [
            {
              key: 'style',
              label: '母带风格',
              description: '选择主总线均衡、压缩与饱和度风格预设',
              kind: { type: 'enum', options: ['clean', 'warm', 'punchy'], default: 'clean' },
            },
          ],
        },
      ],
    },
    {
      id: 'builtin.mix_template',
      name: '混音总线模板',
      version: '1.0.0',
      description: '一键搭建常用分层子混音总线与混响效果辅助总线',
      author: 'Aurtrack',
      permissions: 'edit_document',
      source: 'builtin',
      actions: [
        {
          id: 'create_mix_template',
          label: '创建混音总线模板',
          description: '创建 Drums 与 Music 子混音总线，并按需附加 FX Reverb 辅助总线',
          kind: 'builtin',
          params: [
            {
              key: 'include_reverb_fx',
              label: '包含混响辅助总线',
              description: '勾选后额外创建 FX Reverb 总线并挂载透明多抽头混响',
              kind: { type: 'boolean', default: true },
            },
          ],
        },
      ],
    },
    {
      id: 'builtin.chord_progression',
      name: '和弦进行生成器',
      version: '1.0.0',
      description: '按调性、调式与常见进行快速生成透明钢琴 MIDI 和弦片段',
      author: 'Aurtrack',
      permissions: 'edit_document',
      source: 'builtin',
      actions: [
        {
          id: 'generate_chords',
          label: '生成和弦进行',
          description: '在选中 MIDI 轨道或新建 Chords 钢琴轨道写入四组低音+三和弦音符',
          kind: 'builtin',
          params: [
            {
              key: 'root',
              label: '主音调性',
              description: '和弦进行的主音音名（12 半音）',
              kind: { type: 'enum', options: PITCH_CLASSES, default: 'C' },
            },
            {
              key: 'mode',
              label: '调式',
              description: '大调或小调调式',
              kind: { type: 'enum', options: ['major', 'minor'], default: 'major' },
            },
            {
              key: 'progression',
              label: '和弦进行',
              description: '常用四段式和弦进行模板',
              kind: {
                type: 'enum',
                options: ['I-V-vi-IV', 'ii-V-I', 'i-VI-III-VII', 'I-vi-IV-V'],
                default: 'I-V-vi-IV',
              },
            },
            {
              key: 'beats_per_chord',
              label: '每和弦拍数',
              description: '每个和弦持续的四分音符拍数',
              kind: { type: 'integer', min: 1, max: 8, default: 4 },
            },
            {
              key: 'velocity',
              label: '演奏力度',
              description: '生成音符的 MIDI 力度（0.1..=1.0）',
              kind: { type: 'number', min: 0.1, max: 1.0, step: 0.05, default: 0.78 },
            },
            {
              key: 'start_bar',
              label: '起始小节',
              description: '新 MIDI 片段在时间线上的起始小节（从 1 计数）',
              kind: { type: 'integer', min: 1, max: 64, default: 1 },
            },
          ],
        },
      ],
    },
  ];
}

let demoState: DesktopBootstrapDto | null = null;
let demoSeq = 0;

export function cloneSnapshot<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

export function ensureDemoState(factory: () => DesktopBootstrapDto): DesktopBootstrapDto {
  if (!demoState) demoState = factory();
  return demoState;
}

/** 获取浏览器预览模式下的实时演示引导快照（深拷贝隔离外部修改）。 */
export function getDemoBootstrapState(factory: () => DesktopBootstrapDto): DesktopBootstrapDto {
  return cloneSnapshot(ensureDemoState(factory));
}

/** 重置演示模式缓存状态（供单元测试或重新初始化调用）。 */
export function resetDemoBootstrapState(): void {
  demoState = null;
  demoSeq = 0;
  resetDemoM7Seq();
}

function wouldCycleBus(sourceBusId: string, targetBusId: string, buses: readonly BusDto[]): boolean {
  if (sourceBusId === targetBusId) return true;
  if (targetBusId === MASTER_BUS_ID) return false;
  const visited = new Set<string>([targetBusId]);
  const queue = [targetBusId];
  while (queue.length > 0) {
    const curr = queue.shift();
    if (!curr) continue;
    const bus = buses.find((item) => item.id === curr);
    if (!bus) continue;
    const nextIds = [bus.output_bus_id, ...bus.sends.map((s) => s.target_bus_id)];
    for (const nextId of nextIds) {
      if (nextId === sourceBusId) return true;
      if (nextId !== MASTER_BUS_ID && !visited.has(nextId)) {
        visited.add(nextId);
        queue.push(nextId);
      }
    }
  }
  return false;
}

function makeDemoDeviceSlot(state: DesktopBootstrapDto, groupId: string, customName?: string): DeviceSlotDto {
  const presetName =
    customName ??
    state.built_in_presets.find((item) => item.group_id === groupId)?.name ??
    state.project.groups.find((item) => item.id === groupId)?.name ??
    groupId;
  demoSeq += 1;
  return {
    id: `dev-demo-${demoSeq}`,
    kind: 'node_group',
    name: presetName,
    bypassed: false,
    group_id: groupId,
    polyphony: null,
    plugin_path: null,
    plugin_id: null,
    has_gui: false,
    gui_open: false,
    params: [],
    sidechain_source: null,
    has_sidechain_input:
      groupId === 'preset.fx.sidechain_compressor' || groupId === 'preset.fx.gate',
  };
}

function makeDemoAnalysis(sampleRate: number, frames: number): AudioAnalysisDto {
  return {
    frames,
    sample_rate: sampleRate,
    peak_left: 0.52,
    peak_right: 0.5,
    peak_db: -5.68,
    rms_left: 0.18,
    rms_right: 0.17,
    integrated_lufs: -16.4,
    clipping_samples: 0,
    bands: { low: 0.34, mid: 0.44, high: 0.22 },
  };
}

function handleDemoBusUpdate(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const busId = String(args.bus_id ?? '');
  if (args.clear_color === true && args.color !== undefined) {
    throw new Error('请勿同时传入 color 与 clear_color: true');
  }
  if (busId === MASTER_BUS_ID) {
    if (args.color !== undefined || args.clear_color === true) {
      throw new Error('主总线不支持设置或清除标签色');
    }
    if (!dryRun) {
      if (typeof args.gain === 'number') state.project.master.gain = args.gain;
      if (typeof args.pan === 'number') state.project.master.pan = args.pan;
      if (typeof args.muted === 'boolean') state.project.master.muted = args.muted;
      if (typeof args.solo === 'boolean') state.project.master.solo = args.solo;
      state.revision += 1;
    }
    return { bus_id: busId };
  }
  const bus = state.project.buses.find((item) => item.id === busId);
  if (!bus) throw new Error(`未找到总线 ${busId}`);
  const nextOut = typeof args.output_bus === 'string' ? args.output_bus : undefined;
  if (nextOut && nextOut !== MASTER_BUS_ID) {
    if (!state.project.buses.some((item) => item.id === nextOut)) {
      throw new Error(`未找到目标总线 ${nextOut}`);
    }
    if (wouldCycleBus(busId, nextOut, state.project.buses)) {
      throw new Error('总线路由不能形成反馈环路');
    }
  }
  const color = applyDemoColorUpdate(bus, args, dryRun, `总线 \`${busId}\``);
  if (!dryRun) {
    if (typeof args.name === 'string' && args.name.trim()) bus.name = args.name.trim();
    if (nextOut) bus.output_bus_id = nextOut;
    if (typeof args.gain === 'number') bus.mixer.gain = args.gain;
    if (typeof args.pan === 'number') bus.mixer.pan = args.pan;
    if (typeof args.muted === 'boolean') bus.mixer.muted = args.muted;
    if (typeof args.solo === 'boolean') bus.mixer.solo = args.solo;
    state.revision += 1;
  }
  return { bus_id: busId, color };
}

function handleDemoBusSendSet(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const busId = String(args.bus_id ?? '');
  const targetBusId = String(args.target_bus_id ?? '');
  const bus = state.project.buses.find((item) => item.id === busId);
  if (!bus) throw new Error(`未找到源总线 ${busId}`);
  if (!state.project.buses.some((item) => item.id === targetBusId)) {
    throw new Error(`未找到目标发送总线 ${targetBusId}`);
  }
  if (args.remove === true) {
    if (!dryRun) {
      bus.sends = bus.sends.filter((s) => s.target_bus_id !== targetBusId);
      state.revision += 1;
    }
    return { bus_id: busId, target_bus_id: targetBusId, removed: true };
  }
  if (wouldCycleBus(busId, targetBusId, state.project.buses)) {
    throw new Error('总线发送不能形成反馈环路');
  }
  if (!dryRun) {
    const existing = bus.sends.find((s) => s.target_bus_id === targetBusId);
    if (existing) {
      if (typeof args.gain === 'number') existing.gain = args.gain;
      if (typeof args.pre_fader === 'boolean') existing.pre_fader = args.pre_fader;
    } else {
      bus.sends.push({
        target_bus_id: targetBusId,
        gain: typeof args.gain === 'number' ? args.gain : 1.0,
        pre_fader: typeof args.pre_fader === 'boolean' ? args.pre_fader : false,
      });
    }
    state.revision += 1;
  }
  return { bus_id: busId, target_bus_id: targetBusId };
}

function handleDemoAddGroup(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const groupId = String(args.group_id ?? '');
  const slot = makeDemoDeviceSlot(state, groupId);
  const busId = typeof args.bus_id === 'string' ? args.bus_id : null;
  const trackId = typeof args.track_id === 'string' ? args.track_id : null;
  if (!dryRun) {
    if (busId === MASTER_BUS_ID) {
      state.project.master_devices.push(slot);
    } else if (busId) {
      const bus = state.project.buses.find((item) => item.id === busId);
      if (!bus) throw new Error(`未找到总线 ${busId}`);
      bus.devices.push(slot);
    } else if (trackId) {
      const track = state.project.tracks.find((item) => item.id === trackId);
      if (!track) throw new Error(`未找到轨道 ${trackId}`);
      track.devices.push(slot);
    } else {
      throw new Error('必须提供 track_id 或 bus_id');
    }
    state.revision += 1;
  }
  return { device_id: slot.id };
}

function handleDemoRemoveDevice(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const deviceId = String(args.device_id ?? '');
  if (!dryRun) {
    state.project.master_devices = state.project.master_devices.filter((d) => d.id !== deviceId);
    for (const bus of state.project.buses) {
      bus.devices = bus.devices.filter((d) => d.id !== deviceId);
    }
    for (const track of state.project.tracks) {
      track.devices = track.devices.filter((d) => d.id !== deviceId);
    }
    state.revision += 1;
  }
  return { device_id: deviceId };
}

function handleDemoRenderStems(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): RenderStemsResultDto {
  const outputDir = String(args.output_dir ?? '').trim();
  if (!outputDir) throw new Error('分轨输出目录 output_dir 不能为空');
  const sampleRate = typeof args.sample_rate === 'number' ? args.sample_rate : state.project.sample_rate;
  const bitDepth = typeof args.bit_depth === 'string' ? args.bit_depth : 'i16';
  const preFader = Boolean(args.pre_fader);
  const analyze = args.analyze !== false && !dryRun;
  const startTick = typeof args.start_tick === 'number' ? Math.max(0, args.start_tick) : 0;
  const endTick = typeof args.end_tick === 'number' ? args.end_tick : state.project.length_ticks;
  const ticks = Math.max(960, endTick - startTick);
  const durationSeconds = (ticks / 960) * (60 / Math.max(20, state.project.tempo_bpm));
  const frames = Math.round(durationSeconds * sampleRate);

  const trackIds = Array.isArray(args.track_ids) ? args.track_ids.map(String) : [];
  const busIds = Array.isArray(args.bus_ids) ? args.bus_ids.map(String) : [];
  const includeMaster = Boolean(args.include_master);
  const defaultAll = trackIds.length === 0 && busIds.length === 0 && !includeMaster;

  const stems: StemReportDto[] = [];
  const pushStem = (kind: StemReportDto['kind'], id: string, name: string) => {
    const safeName = name.replace(/[\\/:*?"<>|]/g, '_');
    stems.push({
      kind,
      id,
      name,
      output_path: `${outputDir}/${kind}_${safeName}.wav`,
      frames,
      duration_seconds: durationSeconds,
      applied_gain: 1,
      analysis: analyze ? makeDemoAnalysis(sampleRate, frames) : null,
    });
  };

  for (const track of state.project.tracks) {
    if (defaultAll || trackIds.includes(track.id)) pushStem('track', track.id, track.name);
  }
  for (const bus of state.project.buses) {
    if (busIds.includes(bus.id)) pushStem('bus', bus.id, bus.name);
  }
  if (defaultAll || includeMaster) {
    pushStem('master', MASTER_BUS_ID, 'Master');
  }

  return { output_dir: outputDir, sample_rate: sampleRate, bit_depth: bitDepth, pre_fader: preFader, stems };
}

function handleDemoExtensionRun(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): ExtensionRunResultDto {
  const extensionId = String(args.extension_id ?? '');
  const actionId = String(args.action_id ?? '');
  const params = (args.params ?? {}) as Record<string, unknown>;
  const ext = createDemoExtensions().find((item) => item.id === extensionId);
  if (!ext) throw new Error(`未找到扩展 ${extensionId}`);
  const action = ext.actions.find((item) => item.id === actionId);
  if (!action) throw new Error(`未找到扩展动作 ${extensionId}/${actionId}`);

  if (extensionId === 'builtin.mastering_chain' && actionId === 'apply_mastering_chain') {
    const style = typeof params.style === 'string' ? params.style : 'clean';
    if (!dryRun) {
      state.project.master_devices.push(
        makeDemoDeviceSlot(state, 'preset.fx.eq3', '三段均衡器 EQ3'),
        makeDemoDeviceSlot(state, 'preset.fx.compressor', '透明胶水压缩器'),
        makeDemoDeviceSlot(state, 'preset.fx.saturator', '温暖饱和器'),
      );
      state.revision += 1;
    }
    return {
      extension_id: extensionId,
      action_id: actionId,
      message: `已在主总线应用 ${style} 风格母带处理链（预览模式）`,
      executed_commands: 3,
      results: [],
    };
  }

  if (extensionId === 'builtin.mix_template' && actionId === 'create_mix_template') {
    const includeReverb = params.include_reverb_fx !== false;
    if (!dryRun) {
      const mkBus = (name: string, devices: DeviceSlotDto[] = []): BusDto => ({
        id: `bus-demo-${++demoSeq}`,
        name,
        color: null,
        mixer: { gain: 1, pan: 0, muted: false, solo: false },
        output_bus_id: MASTER_BUS_ID,
        sends: [],
        devices,
      });
      state.project.buses.push(mkBus('Drums'), mkBus('Music'));
      if (includeReverb) {
        state.project.buses.push(mkBus('FX Reverb', [makeDemoDeviceSlot(state, 'preset.fx.reverb', '透明混响')]));
      }
      state.revision += 1;
    }
    return {
      extension_id: extensionId,
      action_id: actionId,
      message: includeReverb ? '已创建 Drums、Music 与 FX Reverb 混音总线模板（预览模式）' : '已创建 Drums 与 Music 总线模板（预览模式）',
      executed_commands: includeReverb ? 4 : 2,
      results: [],
    };
  }

  const root = typeof params.root === 'string' ? params.root : 'C';
  const mode = typeof params.mode === 'string' ? params.mode : 'major';
  const progression = typeof params.progression === 'string' ? params.progression : 'I-V-vi-IV';
  return {
    extension_id: extensionId,
    action_id: actionId,
    message: `已模拟生成 ${root} ${mode} 的 ${progression} 和弦进行（预览模式）`,
    executed_commands: 2,
    results: [],
  };
}

/** 在纯浏览器预览模式下本地执行受支持的 M6 命令；未覆盖的命令返回 `null`。 */
export function executeDemoCommand<T = Record<string, unknown>>(
  factory: () => DesktopBootstrapDto,
  cmd: string,
  args: Record<string, unknown>,
  dryRun = false,
): CommandResponseEnvelope<T> | null {
  const state = ensureDemoState(factory);
  let data: unknown;
  switch (cmd) {
    case 'bus.update':
      data = handleDemoBusUpdate(state, args, dryRun);
      break;
    case 'bus.send_set':
      data = handleDemoBusSendSet(state, args, dryRun);
      break;
    case 'device.add_group':
      data = handleDemoAddGroup(state, args, dryRun);
      break;
    case 'device.remove':
      data = handleDemoRemoveDevice(state, args, dryRun);
      break;
    case 'render.stems':
      data = handleDemoRenderStems(state, args, dryRun);
      break;
    case 'extension.list':
      data = { extensions: createDemoExtensions() };
      break;
    case 'extension.run':
      data = handleDemoExtensionRun(state, args, dryRun);
      break;
    default: {
      const m7 = executeDemoM7Command(state, cmd, args, dryRun);
      if (!m7) return null;
      data = m7.data;
      break;
    }
  }
  return {
    ok: true,
    data: data as T,
    revision: state.revision,
    dry_run: dryRun,
  };
}
