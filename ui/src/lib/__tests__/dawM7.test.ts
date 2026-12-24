import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  BusDto,
  DeviceSlotDto,
  ProjectSnapshotDto,
  SidechainSourceDto,
  TelemetryEvent,
  TrackDto,
} from '../bindings';
import { createDemoBootstrap, resetDemoBootstrapState } from '../demoFallback';
import {
  bpmAtTick,
  computeBarLines,
  frameToTickWithTempoMap,
  tickToFrameWithTempoMap,
  timeSigAtTick,
  type TempoMapInput,
} from '../math/tempoMapMath';
import { tickToFrame } from '../math/timelineMath';
import { daw } from '../stores/daw.svelte';
import { MASTER_BUS_ID } from '../stores/dawHelpers';
import {
  createTempoEvent,
  deleteTempoEvent,
  reachableSidechainSources,
  setDeviceSidechain,
  setTimeSigEvent,
  updateAudioClipEdit,
  updateTempoEvent,
} from '../stores/dawM7';
import { SILENCE_LUFS, SPECTRUM_BANDS, telemetry } from '../stores/telemetry.svelte';

function makeDevice(id: string, sidechainSource: SidechainSourceDto | null = null): DeviceSlotDto {
  return {
    id,
    kind: 'node_group',
    name: id,
    bypassed: false,
    group_id: 'preset.fx.sidechain_compressor',
    polyphony: null,
    plugin_path: null,
    plugin_id: null,
    has_gui: false,
    gui_open: false,
    params: [],
    sidechain_source: sidechainSource,
    has_sidechain_input: true,
  };
}

function makeTrack(
  id: string,
  opts?: { outputBus?: string | null; sends?: string[]; devices?: DeviceSlotDto[] },
): TrackDto {
  return {
    id,
    name: id,
    kind: 'audio',
    color: null,
    mixer: { gain: 1, pan: 0, muted: false, solo: false },
    output_bus_id: opts?.outputBus ?? MASTER_BUS_ID,
    sends: (opts?.sends ?? []).map((target_bus_id) => ({ target_bus_id, gain: 0.5, pre_fader: false })),
    devices: opts?.devices ?? [],
    clips: [],
    frozen: false,
    freeze_frames: null,
  };
}

function makeBus(
  id: string,
  opts?: { outputBus?: string; sends?: string[]; devices?: DeviceSlotDto[] },
): BusDto {
  return {
    id,
    name: id,
    color: null,
    mixer: { gain: 1, pan: 0, muted: false, solo: false },
    output_bus_id: opts?.outputBus ?? MASTER_BUS_ID,
    sends: (opts?.sends ?? []).map((target_bus_id) => ({ target_bus_id, gain: 0.5, pre_fader: false })),
    devices: opts?.devices ?? [],
  };
}

function makeProjectWithRouting(tracks: TrackDto[], buses: BusDto[]): ProjectSnapshotDto {
  const base = createDemoBootstrap().project;
  return { ...base, tracks, buses, master_devices: [] };
}

function makeTelemetry(patch: Partial<TelemetryEvent> = {}): TelemetryEvent {
  return {
    transport_frame: 0,
    transport_tick: 0,
    is_playing: false,
    current_bpm: 120,
    current_time_sig_num: 4,
    current_time_sig_den: 4,
    master_peak: [0, 0],
    track_peaks: [],
    bus_peaks: [],
    recording_phase: 'idle',
    count_in_remaining_beats: 0,
    input_peak_left: 0,
    input_peak_right: 0,
    lufs_momentary: SILENCE_LUFS,
    lufs_short_term: SILENCE_LUFS,
    lufs_integrated: SILENCE_LUFS,
    stereo_correlation: 0,
    spectrum_bands: Array.from({ length: SPECTRUM_BANDS }, () => 0),
    ...patch,
  };
}

beforeEach(() => {
  resetDemoBootstrapState();
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-audio';
  daw.selectedBusId = 'bus-reverb-aux';
  daw.deviceTarget = 'track';
  daw.toast = null;
  daw.commandLog = [];
  daw.locale = 'en';
  telemetry.currentBpm = 120;
  telemetry.currentTimeSigNum = 4;
  telemetry.currentTimeSigDen = 4;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('tempoMapMath（速度与拍号映射表前端解析镜像）', () => {
  it('恒定速度下 tick <-> frame 与 timelineMath 逐比特一致（含零刻与负刻）', () => {
    const input: TempoMapInput = {
      baseBpm: 128.5,
      baseNum: 4,
      baseDen: 4,
      sampleRate: 48_000,
      tempoEvents: [],
      timeSigEvents: [],
    };
    expect(bpmAtTick(input, 0)).toBeCloseTo(128.5, 9);
    expect(bpmAtTick(input, 15_360)).toBeCloseTo(128.5, 9);
    for (const tick of [-1_920, -1, 0, 1, 480, 960, 3_840, 15_360, 123_456]) {
      const frame = tickToFrameWithTempoMap(input, tick);
      const expected = tick < 0 ? -Math.round(-tick * ((60 * 48_000) / (128.5 * 960))) : tickToFrame(tick, 128.5, 48_000);
      expect(frame).toBe(expected);
      expect(frameToTickWithTempoMap(input, frame)).toBe(tick);
    }
  });

  it('阶跃变速支持乱序输入、负刻归零、同刻取后者并精确累加帧数', () => {
    const input: TempoMapInput = {
      baseBpm: 90,
      baseNum: 4,
      baseDen: 4,
      sampleRate: 48_000,
      tempoEvents: [
        { id: 't2', tick: 7_680, bpm: 150, curve: 'step' },
        { id: 't0', tick: -100, bpm: 120, curve: 'step' },
        { id: 't3', tick: 7_680, bpm: 180, curve: 'step' },
      ],
      timeSigEvents: [],
    };
    expect(bpmAtTick(input, 0)).toBeCloseTo(120, 9);
    expect(bpmAtTick(input, 7_679)).toBeCloseTo(120, 9);
    expect(bpmAtTick(input, 7_680)).toBeCloseTo(180, 9);
    expect(tickToFrameWithTempoMap(input, 7_680)).toBe(192_000);
    expect(tickToFrameWithTempoMap(input, 8_640)).toBe(208_000);
    expect(tickToFrameWithTempoMap(input, 15_360)).toBe(320_000);
    for (const tick of [0, 960, 3_840, 7_680, 8_640, 15_360]) {
      expect(frameToTickWithTempoMap(input, tickToFrameWithTempoMap(input, tick))).toBe(tick);
    }
  });

  it('线性加速与线性减速斜坡与 Rust 对数积分公式精确一致并可高精度往返', () => {
    const cases: Array<[number, number, number]> = [
      [100, 200, 115_200 * Math.LN2],
      [180, 90, 128_000 * Math.LN2],
    ];
    for (const [b0, b1, expectedEnd] of cases) {
      const input: TempoMapInput = {
        baseBpm: b0,
        baseNum: 4,
        baseDen: 4,
        sampleRate: 48_000,
        tempoEvents: [
          { id: 'a', tick: 0, bpm: b0, curve: 'linear' },
          { id: 'b', tick: 3_840, bpm: b1, curve: 'step' },
        ],
        timeSigEvents: [],
      };
      expect(tickToFrameWithTempoMap(input, 3_840)).toBe(Math.round(expectedEnd));
      expect(bpmAtTick(input, 1_920)).toBeCloseTo((b0 + b1) / 2, 9);
      for (let i = 0; i <= 10; i += 1) {
        const tick = i * 384;
        const frame = tickToFrameWithTempoMap(input, tick);
        expect(Math.abs(frameToTickWithTempoMap(input, frame) - tick)).toBeLessThanOrEqual(1);
      }
    }
  });

  it('跨 4/4 -> 3/4 -> 6/8 拍号变更及小节内拍号变更精确计算小节线与 isSigChange', () => {
    const input: TempoMapInput = {
      baseBpm: 120,
      baseNum: 4,
      baseDen: 4,
      sampleRate: 48_000,
      tempoEvents: [],
      timeSigEvents: [
        { id: 'ts1', tick: 3_840, numerator: 3, denominator: 4 },
        { id: 'ts2', tick: 6_720, numerator: 6, denominator: 8 },
      ],
    };
    expect(timeSigAtTick(input, 0)).toEqual({ numerator: 4, denominator: 4 });
    expect(timeSigAtTick(input, 3_840)).toEqual({ numerator: 3, denominator: 4 });
    expect(timeSigAtTick(input, 6_720)).toEqual({ numerator: 6, denominator: 8 });

    expect(computeBarLines(input, 9_600)).toEqual([
      { tick: 0, bar: 1, numerator: 4, denominator: 4, ticksPerBar: 3_840, isSigChange: false },
      { tick: 3_840, bar: 2, numerator: 3, denominator: 4, ticksPerBar: 2_880, isSigChange: true },
      { tick: 6_720, bar: 3, numerator: 6, denominator: 8, ticksPerBar: 2_880, isSigChange: true },
      { tick: 9_600, bar: 4, numerator: 6, denominator: 8, ticksPerBar: 2_880, isSigChange: false },
    ]);

    // 小节中段（第 1 小节第 3 拍 tick=1920）切换为 3/4 时，立即作为第 2 小节起点。
    const midBar: TempoMapInput = {
      ...input,
      timeSigEvents: [{ id: 'ts-mid', tick: 1_920, numerator: 3, denominator: 4 }],
    };
    expect(computeBarLines(midBar, 4_800)).toEqual([
      { tick: 0, bar: 1, numerator: 4, denominator: 4, ticksPerBar: 3_840, isSigChange: false },
      { tick: 1_920, bar: 2, numerator: 3, denominator: 4, ticksPerBar: 2_880, isSigChange: true },
      { tick: 4_800, bar: 3, numerator: 3, denominator: 4, ticksPerBar: 2_880, isSigChange: false },
    ]);
  });
});

describe('reachableSidechainSources（侧链 DAG 防环筛选）', () => {
  it('排除自身、下游输出/发送总线及互锁侧链环，保留上游与兄弟通道，主总线放行全部', () => {
    // 拓扑：
    // trk-kick -> master（兄弟源）
    // trk-bass --(out)--> bus-sub --(out)--> bus-mix -> master
    // trk-bass --(send)--> bus-fx -> master
    // trk-pad 已有侧链来自 trk-bass（edge: trk-bass -> trk-pad），且 trk-pad --(out)--> bus-pad
    // bus-up --(out)--> bus-sub（bus-sub 的上游总线）
    const project = makeProjectWithRouting(
      [
        makeTrack('trk-kick'),
        makeTrack('trk-bass', { outputBus: 'bus-sub', sends: ['bus-fx'] }),
        makeTrack('trk-pad', {
          outputBus: 'bus-pad',
          devices: [makeDevice('dev-pad-sc', { kind: 'track', id: 'trk-bass', pre_fader: true })],
        }),
      ],
      [
        makeBus('bus-up', { outputBus: 'bus-sub' }),
        makeBus('bus-sub', { outputBus: 'bus-mix' }),
        makeBus('bus-mix'),
        makeBus('bus-fx'),
        makeBus('bus-pad'),
        makeBus('bus-sibling'),
      ],
    );

    // 1. trk-bass 下游可达集合：{trk-bass, bus-sub, bus-mix, bus-fx, trk-pad, bus-pad}
    const forBass = reachableSidechainSources('track', 'trk-bass', project);
    expect(forBass.tracks.map((t) => t.id)).toEqual(['trk-kick']);
    expect(forBass.buses.map((b) => b.id)).toEqual(['bus-up', 'bus-sibling']);

    // 2. trk-pad 自身及下游 bus-pad 不可选，但现有侧链源 trk-bass 与所有其他上游/兄弟仍可选
    const forPad = reachableSidechainSources('track', 'trk-pad', project);
    expect(forPad.tracks.map((t) => t.id)).toEqual(['trk-kick', 'trk-bass']);
    expect(forPad.buses.map((b) => b.id)).not.toContain('bus-pad');
    expect(forPad.buses.map((b) => b.id)).toContain('bus-sub');

    // 3. bus-sub 排除自身与下游 bus-mix，但允许上游 trk-bass / bus-up 与兄弟
    const forSub = reachableSidechainSources('bus', 'bus-sub', project);
    expect(forSub.tracks.map((t) => t.id)).toEqual(['trk-kick', 'trk-bass', 'trk-pad']);
    expect(forSub.buses.map((b) => b.id)).toEqual(['bus-up', 'bus-fx', 'bus-pad', 'bus-sibling']);

    // 4. Master 处于拓扑末端，全部轨道与全部自定义总线均合法无环
    const forMaster = reachableSidechainSources('master', MASTER_BUS_ID, project);
    expect(forMaster.tracks.map((t) => t.id)).toEqual(['trk-kick', 'trk-bass', 'trk-pad']);
    expect(forMaster.buses.map((b) => b.id)).toEqual([
      'bus-up',
      'bus-sub',
      'bus-mix',
      'bus-fx',
      'bus-pad',
      'bus-sibling',
    ]);
  });
});

describe('telemetry 实时速度与拍号遥测更新', () => {
  it('applyTelemetry 更新 currentBpm / currentTimeSigNum / currentTimeSigDen 并拦截非法数值', () => {
    telemetry.applyTelemetry(
      makeTelemetry({
        current_bpm: 142.5,
        current_time_sig_num: 7,
        current_time_sig_den: 8,
      }),
    );
    expect(telemetry.currentBpm).toBeCloseTo(142.5, 6);
    expect(telemetry.currentTimeSigNum).toBe(7);
    expect(telemetry.currentTimeSigDen).toBe(8);

    // 非有限或非正数值不会破坏上一次合法读数，超界正值被安全钳制。
    telemetry.applyTelemetry(
      makeTelemetry({
        current_bpm: Number.NaN,
        current_time_sig_num: 0,
        current_time_sig_den: -4,
      }),
    );
    expect(telemetry.currentBpm).toBeCloseTo(142.5, 6);
    expect(telemetry.currentTimeSigNum).toBe(7);
    expect(telemetry.currentTimeSigDen).toBe(8);

    telemetry.applyTelemetry(
      makeTelemetry({
        current_bpm: 1500,
        current_time_sig_num: 64,
        current_time_sig_den: 4,
      }),
    );
    expect(telemetry.currentBpm).toBe(999);
    expect(telemetry.currentTimeSigNum).toBe(32);
    expect(telemetry.currentTimeSigDen).toBe(4);
  });
});

describe('M7 命令封装与浏览器预览模式演示回退', () => {
  it('updateAudioClipEdit、setDeviceSidechain 与速度/拍号命令在预览模式完整生效', async () => {
    // M7.1 音频片段反转/倍速/移调/保调编辑
    await updateAudioClipEdit(
      'trk-demo-audio',
      'clip-demo-drums',
      { reversed: true, playback_rate: 1.5, pitch_semitones: -3, preserve_pitch: true },
      'g-clip',
    );
    const drumsClip = daw.project?.tracks[1].clips[0];
    expect(drumsClip?.reversed).toBe(true);
    expect(drumsClip?.playback_rate).toBe(1.5);
    expect(drumsClip?.pitch_semitones).toBe(-3);
    expect(drumsClip?.preserve_pitch).toBe(true);

    // M7.2 挂载侧链压缩器并绑定/清除轨道侧链源
    await daw.addPresetDevice('preset.fx.sidechain_compressor');
    const scSlot = daw.project?.tracks[1].devices.find(
      (d) => d.group_id === 'preset.fx.sidechain_compressor',
    );
    expect(scSlot?.has_sidechain_input).toBe(true);
    await setDeviceSidechain(scSlot!.id, {
      type: 'track',
      track_id: 'trk-demo-piano',
      pre_fader: true,
    });
    const updatedSlot = daw.project?.tracks[1].devices.find((d) => d.id === scSlot!.id);
    expect(updatedSlot?.sidechain_source).toEqual({
      kind: 'track',
      id: 'trk-demo-piano',
      pre_fader: true,
    });
    await setDeviceSidechain(scSlot!.id, null);
    expect(daw.project?.tracks[1].devices.find((d) => d.id === scSlot!.id)?.sidechain_source).toBeNull();

    // M7.3 速度事件增删改与拍号事件增改删
    const created = (await createTempoEvent(3_840, 140, 'linear')) as { event_id: string };
    expect(daw.project?.tempo_events).toHaveLength(1);
    expect(daw.project?.tempo_events[0]).toMatchObject({ tick: 3_840, bpm: 140, curve: 'linear' });

    await updateTempoEvent(created.event_id, { tick: 7_680, bpm: 155, curve: 'step' }, 'g-tempo');
    expect(daw.project?.tempo_events[0]).toMatchObject({ tick: 7_680, bpm: 155, curve: 'step' });

    await deleteTempoEvent(created.event_id);
    expect(daw.project?.tempo_events).toHaveLength(0);

    await setTimeSigEvent(3_840, { numerator: 3, denominator: 4 });
    expect(daw.project?.time_sig_events).toHaveLength(1);
    expect(daw.project?.time_sig_events[0]).toMatchObject({ tick: 3_840, numerator: 3, denominator: 4 });

    await setTimeSigEvent(3_840, { remove: true });
    expect(daw.project?.time_sig_events).toHaveLength(0);
  });
});
