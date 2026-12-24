import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import type { BusDto, TelemetryEvent } from '../bindings';
import { createDemoBootstrap, resetDemoBootstrapState } from '../demoFallback';
import { daw } from '../stores/daw.svelte';
import { MASTER_BUS_ID } from '../stores/dawHelpers';
import { fuzzyMatch, reachableBusTargets, renderStems } from '../stores/dawM6';
import { extensionsStore } from '../stores/extensions.svelte';
import { SILENCE_LUFS, SPECTRUM_BANDS, telemetry } from '../stores/telemetry.svelte';

function makeBus(
  id: string,
  outputBusId = MASTER_BUS_ID,
  sendTargets: string[] = [],
): BusDto {
  return {
    id,
    name: id,
    color: null,
    mixer: { gain: 1, pan: 0, muted: false, solo: false },
    output_bus_id: outputBusId,
    sends: sendTargets.map((target_bus_id) => ({ target_bus_id, gain: 0.5, pre_fader: false })),
    devices: [],
  };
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
  daw.selectedTrackId = 'trk-demo-piano';
  daw.selectedBusId = 'bus-reverb-aux';
  daw.deviceTarget = 'track';
  daw.stemsReport = null;
  daw.toast = null;
  daw.commandLog = [];
  daw.locale = 'en';
  telemetry.busPeaks = [];
  telemetry.busHolds = [];
  telemetry.masterHold = { left: 0, right: 0, holdLeft: 0, holdRight: 0, clipped: false };
  telemetry.trackHolds = [];
  telemetry.setPlayhead(0, 0);
  extensionsStore.paletteOpen = false;
  extensionsStore.items = [];
  extensionsStore.loading = false;
  extensionsStore.running = false;
  extensionsStore.lastResult = null;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('reachableBusTargets（总线拓扑防环筛选）', () => {
  it('排除自身以及沿 output_bus_id 与 sends 可达的全部上游总线，保留兄弟与下游总线', () => {
    // 拓扑：sendSrc --(send)--> upstream --(out)--> source --(out)--> downstream --> master；sibling --> master
    const buses: BusDto[] = [
      makeBus('bus-send-src', MASTER_BUS_ID, ['bus-upstream']),
      makeBus('bus-upstream', 'bus-source'),
      makeBus('bus-source', 'bus-downstream'),
      makeBus('bus-downstream', MASTER_BUS_ID),
      makeBus('bus-sibling', MASTER_BUS_ID),
    ];

    const targets = reachableBusTargets('bus-source', buses).map((b) => b.id);
    expect(targets).toEqual(['bus-downstream', 'bus-sibling']);
    expect(targets).not.toContain('bus-source');
    expect(targets).not.toContain('bus-upstream');
    expect(targets).not.toContain('bus-send-src');
  });

  it('当上游仅通过 send 直接馈入源总线时同样禁止形成环路', () => {
    const buses: BusDto[] = [
      makeBus('bus-fx', MASTER_BUS_ID, ['bus-drums']),
      makeBus('bus-drums', MASTER_BUS_ID),
      makeBus('bus-music', MASTER_BUS_ID),
    ];
    expect(reachableBusTargets('bus-drums', buses).map((b) => b.id)).toEqual(['bus-music']);
  });
});

describe('telemetry 总线实时峰值与削波锁定', () => {
  it('applyTelemetry 同步更新 busPeaks 与 busHolds，clearClipIndicators 清除总线削波灯', () => {
    telemetry.applyTelemetry(
      makeTelemetry({
        master_peak: [1.05, 0.4],
        track_peaks: [[0.5, 1.02]],
        bus_peaks: [
          [0.45, 0.72],
          [1.04, Number.NaN],
        ],
      }),
    );

    expect(telemetry.busPeaks).toEqual([
      [0.45, 0.72],
      [1.04, 0],
    ]);
    expect(telemetry.busHolds).toHaveLength(2);
    expect(telemetry.busHolds[0].clipped).toBe(false);
    expect(telemetry.busHolds[0].holdRight).toBeCloseTo(0.72);
    expect(telemetry.busHolds[1].clipped).toBe(true);
    expect(telemetry.masterHold.clipped).toBe(true);
    expect(telemetry.trackHolds[0].clipped).toBe(true);

    telemetry.clearClipIndicators();
    expect(telemetry.masterHold.clipped).toBe(false);
    expect(telemetry.trackHolds[0].clipped).toBe(false);
    expect(telemetry.busHolds.every((h) => h.clipped === false)).toBe(true);
  });
});

describe('fuzzyMatch（多词忽略大小写匹配）', () => {
  it('支持空查询、多词乱序与大小写不敏感匹配', () => {
    expect(fuzzyMatch('', 'Master Chain')).toBe(true);
    expect(fuzzyMatch('   ', '任何文本')).toBe(true);
    expect(fuzzyMatch('chain master', 'Apply Mastering Chain (EQ3)')).toBe(true);
    expect(fuzzyMatch('母带 eq3', '在主总线挂载 EQ3 母带链')).toBe(true);
    expect(fuzzyMatch('master missing', 'Apply Mastering Chain')).toBe(false);
  });
});

describe('M6 主总线目标、分轨导出、扩展仓库与浏览器演示回退', () => {
  it('selectMaster 切换设备链归属为主总线，且 updateBus/setBusSend 发送正确命令', async () => {
    daw.selectMaster();
    expect(daw.deviceTarget).toBe('master');
    expect(daw.activeDeviceOwner).toEqual({
      kind: 'master',
      id: MASTER_BUS_ID,
      name: 'Master Bus',
      devices: [],
    });

    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValue({});
    await daw.updateBus('bus-reverb-aux', { output_bus: MASTER_BUS_ID });
    expect(cmdSpy).toHaveBeenCalledWith(
      'bus.update',
      { bus_id: 'bus-reverb-aux', output_bus: MASTER_BUS_ID },
      { gestureId: undefined },
    );

    await daw.setBusSend('bus-reverb-aux', 'bus-drums', { gain: 0.4, pre_fader: true }, 'g-send');
    expect(cmdSpy).toHaveBeenLastCalledWith(
      'bus.send_set',
      { bus_id: 'bus-reverb-aux', target_bus_id: 'bus-drums', gain: 0.4, pre_fader: true },
      { gestureId: 'g-send' },
    );
  });

  it('renderStems 缓存报告并展示导出成功提示，pickExportDirectory 预览模式返回 null', async () => {
    expect(await dawApi.pickExportDirectory()).toBeNull();
    const res = await renderStems({
      output_dir: 'C:/tmp/stems',
      include_master: true,
      track_ids: ['trk-demo-piano'],
      bit_depth: 'i24',
      normalize_mode: 'peak',
      normalize_target_db: -1,
    });
    expect(res).not.toBeNull();
    expect(res?.bit_depth).toBe('i24');
    expect(res?.stems).toHaveLength(2);
    expect(daw.stemsReport).toEqual(res);
    expect(daw.toast?.kind).toBe('success');
    expect(daw.toast?.text).toContain('2');
  });

  it('extensionsStore 静默加载内置扩展、切换面板并在演示模式执行主总线母带链', async () => {
    await extensionsStore.refresh();
    expect(extensionsStore.items).toHaveLength(3);
    expect(extensionsStore.items.map((item) => item.id)).toEqual([
      'builtin.mastering_chain',
      'builtin.mix_template',
      'builtin.chord_progression',
    ]);
    // 刷新扩展不污染命令日志。
    expect(daw.commandLog).toHaveLength(0);

    extensionsStore.togglePalette();
    expect(extensionsStore.paletteOpen).toBe(true);
    extensionsStore.closePalette();
    expect(extensionsStore.paletteOpen).toBe(false);

    telemetry.setPlayhead(1920, 48_000);
    const runRes = await extensionsStore.runAction('builtin.mastering_chain', 'apply_mastering_chain', {
      style: 'warm',
    });
    expect(runRes).not.toBeNull();
    expect(runRes?.executed_commands).toBe(3);
    expect(extensionsStore.lastResult).toEqual(runRes);
    expect(daw.project?.master_devices).toHaveLength(3);
    expect(daw.toast?.kind).toBe('success');

    // 验证演示模式下主总线移除设备也生效。
    const firstId = daw.project?.master_devices[0]?.id;
    expect(firstId).toBeTruthy();
    await daw.removeDevice(firstId!);
    expect(daw.project?.master_devices).toHaveLength(2);
  });
});
