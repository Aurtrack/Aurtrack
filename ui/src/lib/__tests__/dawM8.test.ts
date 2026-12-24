import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import type { MidiExpressionDto } from '../bindings';
import {
  EXPR_LANE_PAD_Y,
  MIDI_EXPRESSION_LANES,
  drawMidiExpressionLane,
  filterExpressionEvents,
  hitTestExpressionEvent,
  laneToKindInput,
  laneYToValue,
  valueToLaneY,
} from '../canvas/drawMidiExpression';
import {
  createDemoBootstrap,
  resetDemoBootstrapState,
  setDemoRecoverySnapshot,
} from '../demoFallback';
import { daw } from '../stores/daw.svelte';
import {
  addMidiExpression,
  createProjectFromTemplate,
  deleteMidiExpression,
  discardAutosaveSnapshot,
  listProjectTemplates,
  recoverAutosaveProject,
  sliceAudioTransients,
  updateMidiExpression,
} from '../stores/dawM8';
import { templatePicker } from '../stores/templatePicker.svelte';

function makeMockCanvasCtx() {
  const calls: string[] = [];
  const ctx = {
    fillStyle: '' as unknown,
    strokeStyle: '' as unknown,
    lineWidth: 1,
    lineJoin: 'miter',
    font: '',
    textAlign: 'left',
    textBaseline: 'alphabetic',
    clearRect: vi.fn(() => calls.push('clearRect')),
    fillRect: vi.fn(() => calls.push('fillRect')),
    beginPath: vi.fn(() => calls.push('beginPath')),
    moveTo: vi.fn(() => calls.push('moveTo')),
    lineTo: vi.fn(() => calls.push('lineTo')),
    arc: vi.fn(() => calls.push('arc')),
    closePath: vi.fn(() => calls.push('closePath')),
    stroke: vi.fn(() => calls.push('stroke')),
    fill: vi.fn(() => calls.push('fill')),
    save: vi.fn(() => calls.push('save')),
    restore: vi.fn(() => calls.push('restore')),
    setLineDash: vi.fn(() => calls.push('setLineDash')),
    fillText: vi.fn(() => calls.push('fillText')),
    createLinearGradient: vi.fn(() => ({ addColorStop: vi.fn() })),
  };
  return { ctx: ctx as unknown as CanvasRenderingContext2D, spies: ctx, calls };
}

beforeEach(() => {
  resetDemoBootstrapState();
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-piano';
  daw.selectedClipId = 'clip-demo-melody';
  daw.selectedBusId = 'bus-reverb-aux';
  daw.deviceTarget = 'track';
  daw.toast = null;
  daw.commandLog = [];
  daw.locale = 'en';
  templatePicker.closeModal();
  templatePicker.templates = [];
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('M8 演示内置预设目录', () => {
  it('包含全部 17 项透明预设且 preset.drum.kit 紧随 preset.drum.kick 之后', () => {
    const presets = createDemoBootstrap().built_in_presets;
    expect(presets).toHaveLength(17);
    const kickIdx = presets.findIndex((p) => p.group_id === 'preset.drum.kick');
    const kitIdx = presets.findIndex((p) => p.group_id === 'preset.drum.kit');
    expect(kickIdx).toBeGreaterThanOrEqual(0);
    expect(kitIdx).toBe(kickIdx + 1);
    expect(presets[kitIdx].category).toBe('instrument');
  });
});

describe('dawM8 MIDI 表情控制器命令往返', () => {
  it('支持添加、更新（含负弯音与手势 ID）及单个/批量删除表情事件并保持排序', async () => {
    const cc1 = await addMidiExpression('trk-demo-piano', 'clip-demo-melody', 1920, { type: 'cc', controller: 1 }, 0.75);
    const pb = await addMidiExpression('trk-demo-piano', 'clip-demo-melody', 480, { type: 'pitch_bend' }, -0.5);
    const sus = await addMidiExpression('trk-demo-piano', 'clip-demo-melody', 960, { type: 'cc', controller: 64 }, 1);
    expect(cc1?.event_id).toBeTruthy();
    expect(pb?.value).toBe(-0.5);
    expect(sus?.tick).toBe(960);

    const clip = daw.project?.tracks[0].clips[0];
    expect(clip?.cc_events.map((e) => [e.tick, e.kind, e.controller, e.value])).toEqual([
      [480, 'pitch_bend', null, -0.5],
      [960, 'cc', 64, 1],
      [1920, 'cc', 1, 0.75],
    ]);

    const updated = await updateMidiExpression(
      'trk-demo-piano',
      'clip-demo-melody',
      pb!.event_id,
      { tick: 2400, value: -0.85 },
      'g-pb-drag',
    );
    expect(updated).toMatchObject({ tick: 2400, value: -0.85 });
    expect(daw.project?.tracks[0].clips[0].cc_events.map((e) => e.tick)).toEqual([960, 1920, 2400]);

    const delSingle = await deleteMidiExpression('trk-demo-piano', 'clip-demo-melody', sus!.event_id);
    expect(delSingle?.deleted_ids).toEqual([sus!.event_id]);
    expect(delSingle?.remaining_count).toBe(2);

    const delBatch = await deleteMidiExpression('trk-demo-piano', 'clip-demo-melody', [cc1!.event_id, pb!.event_id]);
    expect(delBatch?.deleted_ids).toEqual([cc1!.event_id, pb!.event_id]);
    expect(daw.project?.tracks[0].clips[0].cc_events).toHaveLength(0);

    expect(await deleteMidiExpression('trk-demo-piano', 'clip-demo-melody', [])).toBeNull();
  });
});

describe('dawM8 音频瞬态检测切分与律动提取', () => {
  it('split_clips 模式原地切分音频片段并推进 source_offset_frames', async () => {
    const res = await sliceAudioTransients({
      track_id: 'trk-demo-audio',
      clip_id: 'clip-demo-drums',
      sensitivity: 0.55,
      min_gap_ms: 80,
      mode: 'split_clips',
    });
    expect(res?.mode).toBe('split_clips');
    if (!res || res.mode !== 'split_clips') return;
    expect(res.transient_count).toBeGreaterThan(0);
    expect(res.created_clips).toBe(res.created_clip_ids.length);
    const audioTrack = daw.project?.tracks.find((t) => t.id === 'trk-demo-audio');
    expect(audioTrack?.clips.length).toBe(1 + res.created_clips);
    expect(audioTrack?.clips[1].source_offset_frames).toBeGreaterThan(0);
  });

  it('create_midi_groove 模式生成挂载 preset.drum.kit 的新 MIDI 鼓组轨与律动音符', async () => {
    const res = await sliceAudioTransients({
      track_id: 'trk-demo-audio',
      clip_id: 'clip-demo-drums',
      sensitivity: 0.8,
      min_gap_ms: 60,
      mode: 'create_midi_groove',
    });
    expect(res?.mode).toBe('create_midi_groove');
    if (!res || res.mode !== 'create_midi_groove') return;
    expect(res.note_count).toBeGreaterThan(0);
    const grooveTrack = daw.project?.tracks.find((t) => t.id === res.created_track_id);
    expect(grooveTrack?.kind).toBe('midi');
    expect(grooveTrack?.devices[0]?.group_id).toBe('preset.drum.kit');
    expect(grooveTrack?.clips[0]?.id).toBe(res.created_clip_id);
    expect(grooveTrack?.clips[0]?.notes).toHaveLength(res.note_count);
  });
});

describe('dawM8 内置工程模板与崩溃恢复', () => {
  it('listProjectTemplates 返回 4 套模板，createProjectFromTemplate 正确初始化工程并同步状态', async () => {
    const list = await listProjectTemplates();
    expect(list.map((t) => t.id)).toEqual(['empty', 'electronic_sidechain', 'lofi_piano', 'band_submix']);

    const created = await createProjectFromTemplate('electronic_sidechain', 'Club Sketch');
    expect(created).toEqual({
      template_id: 'electronic_sidechain',
      name: 'Club Sketch',
      track_count: 2,
      bus_count: 3,
      tempo_bpm: 128,
    });
    expect(daw.project?.name).toBe('Club Sketch');
    expect(daw.project?.tempo_bpm).toBe(128);
    expect(daw.project?.tracks).toHaveLength(2);
    expect(daw.project?.buses).toHaveLength(3);
    expect(daw.project?.master_devices).toHaveLength(3);
    expect(daw.project?.tracks[1].devices[1]?.sidechain_source).toEqual({
      kind: 'track',
      id: 'trk-kick',
      pre_fader: true,
    });
  });

  it('templatePicker 状态仓库支持打开加载、关闭及失败错误捕获', async () => {
    templatePicker.openModal();
    await vi.waitFor(() => expect(templatePicker.loading).toBe(false));
    expect(templatePicker.open).toBe(true);
    expect(templatePicker.templates).toHaveLength(4);
    expect(templatePicker.error).toBeNull();

    vi.spyOn(dawApi, 'executeCommand').mockRejectedValueOnce(new Error('模板查询失败'));
    await templatePicker.loadTemplates();
    expect(templatePicker.error).toBe('模板查询失败');

    templatePicker.closeModal();
    expect(templatePicker.open).toBe(false);
    expect(templatePicker.error).toBeNull();
  });

  it('recoverAutosaveProject 与 discardAutosaveSnapshot 正确更新主状态仓库并清理过期错误', async () => {
    setDemoRecoverySnapshot({
      saved_at_unix_ms: 1_760_000_000_000,
      project_name: 'Recovered Sketch',
      origin_dir: 'D:/Projects/Sketch',
      revision: 9,
    });
    await daw.refreshBootstrap(true);
    expect(daw.bootstrap?.recovery_snapshot?.project_name).toBe('Recovered Sketch');

    daw.showToast('stale error', 'error');
    const recovered = await recoverAutosaveProject();
    expect(recovered?.project.name).toBe('Recovered Sketch');
    expect(daw.project?.name).toBe('Recovered Sketch');
    expect(daw.bootstrap?.project_dir).toBe('D:/Projects/Sketch');
    expect(daw.bootstrap?.recovery_snapshot).toBeNull();
    expect(daw.toast?.kind).toBe('success');

    setDemoRecoverySnapshot({
      saved_at_unix_ms: 1_760_000_000_500,
      project_name: 'Discard Me',
      origin_dir: null,
      revision: 12,
    });
    await daw.refreshBootstrap(true);
    expect(daw.bootstrap?.recovery_snapshot?.project_name).toBe('Discard Me');

    const discarded = await discardAutosaveSnapshot();
    expect(discarded).toBe(true);
    expect(daw.bootstrap?.recovery_snapshot).toBeNull();
  });
});

describe('drawMidiExpression 坐标转换、过滤、命中与 Canvas 渲染', () => {
  const sampleEvents: MidiExpressionDto[] = [
    { id: 'e3', tick: 1920, kind: 'cc', controller: 1, value: 0.8 },
    { id: 'e1', tick: 0, kind: 'pitch_bend', controller: null, value: -0.5 },
    { id: 'e2', tick: 960, kind: 'cc', controller: 64, value: 1 },
    { id: 'e4', tick: 480, kind: 'cc', controller: 1, value: 0.25 },
    { id: 'e5', tick: 1920, kind: 'cc', controller: 64, value: 0 },
  ];

  it('通道描述符、laneToKindInput 与 filterExpressionEvents 准确过滤排序', () => {
    expect(MIDI_EXPRESSION_LANES.map((l) => l.id)).toEqual([
      'velocity',
      'pitch_bend',
      'cc:1',
      'cc:11',
      'cc:64',
      'cc:74',
    ]);
    expect(laneToKindInput('velocity')).toBeNull();
    expect(laneToKindInput('pitch_bend')).toEqual({ type: 'pitch_bend' });
    expect(laneToKindInput('cc:64')).toEqual({ type: 'cc', controller: 64 });

    expect(filterExpressionEvents(sampleEvents, 'velocity')).toHaveLength(0);
    expect(filterExpressionEvents(sampleEvents, 'pitch_bend').map((e) => e.id)).toEqual(['e1']);
    expect(filterExpressionEvents(sampleEvents, 'cc:1').map((e) => e.id)).toEqual(['e4', 'e3']);
    expect(filterExpressionEvents(sampleEvents, 'cc:64').map((e) => e.id)).toEqual(['e2', 'e5']);
  });

  it('双极弯音、单极 CC 与阶跃 CC64 的 Y 坐标往返精确且越界钳制安全', () => {
    const height = 100;
    // 双极 pitch_bend: +1 -> top pad, 0 -> 50 (中线), -1 -> bottom pad
    expect(valueToLaneY(1, height, true)).toBeCloseTo(EXPR_LANE_PAD_Y, 6);
    expect(valueToLaneY(0, height, true)).toBeCloseTo(50, 6);
    expect(valueToLaneY(-1, height, true)).toBeCloseTo(height - EXPR_LANE_PAD_Y, 6);
    for (const v of [-1, -0.5, 0, 0.35, 1]) {
      const y = valueToLaneY(v, height, true);
      expect(laneYToValue(y, height, true, false)).toBeCloseTo(v, 6);
    }

    // 单极 CC: 1 -> top pad, 0 -> bottom pad
    for (const v of [0, 0.25, 0.5, 0.75, 1]) {
      const y = valueToLaneY(v, height, false);
      expect(laneYToValue(y, height, false, false)).toBeCloseTo(v, 6);
    }

    // 阶跃 CC64（延音踏板）：上半区 >= 0.5 离散为 1，下半区 < 0.5 离散为 0
    expect(laneYToValue(20, height, false, true)).toBe(1);
    expect(laneYToValue(50, height, false, true)).toBe(1);
    expect(laneYToValue(75, height, false, true)).toBe(0);
    // 越界钳制
    expect(laneYToValue(-50, height, false, false)).toBe(1);
    expect(laneYToValue(250, height, true, false)).toBe(-1);
  });

  it('hitTestExpressionEvent 准确命中最近点并遵循 radiusPx 与滚动偏移', () => {
    const cc1 = filterExpressionEvents(sampleEvents, 'cc:1');
    // e4: tick=480, value=0.25 -> pxPerTick=0.1, scrollX=20 => x = 48 - 20 = 28
    const e4Y = valueToLaneY(0.25, 100, false);
    expect(hitTestExpressionEvent(cc1, 30, e4Y + 2, 400, 100, 0.1, 20, false, 8)?.id).toBe('e4');
    expect(hitTestExpressionEvent(cc1, 30, e4Y + 20, 400, 100, 0.1, 20, false, 8)).toBeNull();
  });

  it('drawMidiExpressionLane 覆盖 CC64 阶跃保持、双极弯音填充与连续 CC 渐变绘制', () => {
    for (const lane of ['cc:64', 'pitch_bend', 'cc:1'] as const) {
      const { ctx, spies } = makeMockCanvasCtx();
      drawMidiExpressionLane(ctx, {
        width: 320,
        height: 88,
        lane,
        events: sampleEvents,
        clipDurationTick: 3840,
        pixelsPerTick: 0.1,
        scrollX: 0,
        selectedEventId: 'e4',
        hoveredEventId: 'e1',
        dragOverride: lane === 'cc:1' ? { eventId: 'e4', tick: 720, value: 0.6 } : null,
        playheadLocalTick: 960,
      });
      expect(spies.clearRect).toHaveBeenCalledTimes(1);
      expect(spies.stroke).toHaveBeenCalled();
      expect(spies.fill).toHaveBeenCalled();
      if (lane === 'cc:1') expect(spies.createLinearGradient).toHaveBeenCalledTimes(1);
    }
  });
});
