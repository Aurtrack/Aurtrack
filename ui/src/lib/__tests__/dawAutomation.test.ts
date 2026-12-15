import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AutomationLaneDto, GroupSocketDto, ProjectSnapshotDto } from '../bindings';
import {
  buildEnvelopeVertices,
  resolveReferenceLines,
  resolveRenderPoints,
} from '../canvas/automationGeometry';
import { clampLaneValue, resolveNonCollidingTick } from '../canvas/timelineAutomationPointer';
import { createDemoBootstrap } from '../demoFallback';
import { daw } from '../stores/daw.svelte';
import {
  addAutomationPoint,
  automationTargetKey,
  buildTrackLaneMap,
  createAutomationLane,
  deleteAutomationLane,
  deleteAutomationPoint,
  listAutomatableTargetsForMasterAndBuses,
  listAutomatableTargetsForTrack,
  resolveLaneOwner,
  setAutomationLaneEnabled,
  updateAutomationPoint,
} from '../stores/dawAutomation';

function makeLane(id: string, target: AutomationLaneDto['target'], points: AutomationLaneDto['points'] = []): AutomationLaneDto {
  return {
    id,
    target,
    label: id,
    value_kind: 'param',
    min: 0,
    max: 1,
    unit: '',
    enabled: true,
    points,
  };
}

function makeProject(): ProjectSnapshotDto {
  const proj = createDemoBootstrap().project;
  proj.automation = [
    makeLane('l-trk-gain', { kind: 'track_gain', track_id: 'trk-demo-piano', bus_id: null, target_bus_id: null, device_id: null, param_key: null }),
    makeLane('l-dev-piano', { kind: 'device_param', track_id: null, bus_id: null, target_bus_id: null, device_id: 'dev-demo-piano', param_key: 'cutoff' }),
    makeLane('l-dev-bus', { kind: 'device_param', track_id: null, bus_id: null, target_bus_id: null, device_id: 'dev-demo-delay', param_key: 'mix' }),
    makeLane('l-master', { kind: 'master_gain', track_id: null, bus_id: null, target_bus_id: null, device_id: null, param_key: null }),
    makeLane('l-bus-pan', { kind: 'bus_pan', track_id: null, bus_id: 'bus-reverb-aux', target_bus_id: null, device_id: null, param_key: null }),
  ];
  return proj;
}

describe('dawAutomation 与几何辅助', () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('resolveLaneOwner 与 buildTrackLaneMap 正确归类轨道、总线设备与主输出', () => {
    const project = makeProject();
    expect(resolveLaneOwner(project, project.automation[0])).toEqual({ trackId: 'trk-demo-piano', busId: null, isMaster: false });
    expect(resolveLaneOwner(project, project.automation[1])).toEqual({ trackId: 'trk-demo-piano', busId: null, isMaster: false });
    expect(resolveLaneOwner(project, project.automation[2])).toEqual({ trackId: null, busId: 'bus-reverb-aux', isMaster: false });
    expect(resolveLaneOwner(project, project.automation[3])).toEqual({ trackId: null, busId: null, isMaster: true });

    const map = buildTrackLaneMap(project);
    expect(map.trackLaneIds.get('trk-demo-piano')).toEqual(['l-trk-gain', 'l-dev-piano']);
    expect(map.extraLaneRows).toEqual([
      { laneId: 'l-dev-bus', busId: 'bus-reverb-aux' },
      { laneId: 'l-master', busId: null },
      { laneId: 'l-bus-pan', busId: 'bus-reverb-aux' },
    ]);
    expect(map.laneById.size).toBe(5);
  });

  it('listAutomatableTargets 仅枚举受支持的混音、发送与节点组 control/int 端口', () => {
    const project = makeProject();
    const piano = project.tracks[0];
    const sockets = new Map<string, readonly GroupSocketDto[]>([
      ['preset.piano.transparent', [
        { id: 'note', name: '音符', socket_type: 'note', default_value: null, min: null, max: null, unit: '' },
        { id: 'cutoff', name: '截止频率', socket_type: 'control', default_value: 2400, min: 80, max: 16000, unit: 'Hz' },
        { id: 'voices', name: '倍频', socket_type: 'int', default_value: 2.6, min: 1, max: 8, unit: '' },
      ]],
    ]);

    const trackTargets = listAutomatableTargetsForTrack(project, piano, sockets);
    expect(trackTargets.map((item) => item.key)).toEqual([
      'track:trk-demo-piano:gain',
      'track:trk-demo-piano:pan',
      'track:trk-demo-piano:mute',
      'track:trk-demo-piano:send:bus-reverb-aux',
      'device:dev-demo-piano:cutoff',
      'device:dev-demo-piano:voices',
    ]);
    expect(trackTargets[0].target).toEqual({ type: 'track_gain', track_id: 'trk-demo-piano' });
    expect(trackTargets[0].defaultValue).toBe(1.0);
    expect(trackTargets[1].defaultValue).toBe(0.0);
    expect(trackTargets[2].defaultValue).toBe(0.0);
    expect(trackTargets[3].target).toEqual({ type: 'track_send_gain', track_id: 'trk-demo-piano', target_bus_id: 'bus-reverb-aux' });
    expect(trackTargets[5].defaultValue).toBe(3);

    const extraTargets = listAutomatableTargetsForMasterAndBuses(project);
    expect(extraTargets.map((item) => item.key)).toEqual([
      'master:gain',
      'master:pan',
      'bus:bus-reverb-aux:gain',
      'bus:bus-reverb-aux:pan',
      'bus:bus-reverb-aux:mute',
    ]);
    expect(automationTargetKey(project.automation[1].target)).toBe('device:dev-demo-piano:cutoff');
  });

  it('命令封装向 daw.runCommand 发送与 Rust serde 契约一致的字段', async () => {
    const spy = vi.spyOn(daw, 'runCommand').mockResolvedValue({ lane_id: 'l1' });
    await createAutomationLane({ type: 'master_gain' }, [{ tick: -5, value: 0.9, curve: 'smooth' }]);
    expect(spy).toHaveBeenLastCalledWith('automation.lane_create', {
      target: { type: 'master_gain' },
      points: [{ tick: 0, value: 0.9, curve: 'smooth' }],
    });

    await setAutomationLaneEnabled('l1', false);
    expect(spy).toHaveBeenLastCalledWith('automation.lane_set_enabled', { lane_id: 'l1', enabled: false });

    await addAutomationPoint('l1', 480.4, 0.5, 'step', true);
    expect(spy).toHaveBeenLastCalledWith('automation.point_add', {
      lane_id: 'l1', tick: 480, value: 0.5, curve: 'step', replace_at_tick: true,
    });

    await updateAutomationPoint('l1', 'p1', { tick: 960, value: 0.8 }, 'auto-g1', { silent: true });
    expect(spy).toHaveBeenLastCalledWith(
      'automation.point_update',
      { lane_id: 'l1', point_id: 'p1', tick: 960, value: 0.8, curve: undefined },
      { gestureId: 'auto-g1', silent: true },
    );

    await deleteAutomationPoint('l1', 'p1');
    expect(spy).toHaveBeenLastCalledWith('automation.point_delete', { lane_id: 'l1', point_id: 'p1' });

    await deleteAutomationLane('l1');
    expect(spy).toHaveBeenLastCalledWith('automation.lane_delete', { lane_id: 'l1' });
  });

  it('resolveNonCollidingTick 与 clampLaneValue 保护边界与严格递增刻约束', () => {
    const pts = [
      { id: 'p1', tick: 0, value: 0.2, curve: 'linear' },
      { id: 'p2', tick: 480, value: 0.8, curve: 'linear' },
    ];
    expect(resolveNonCollidingTick(pts, 'p2', 0, 480)).toBe(1);
    expect(resolveNonCollidingTick(pts, 'p1', 480, 0)).toBe(481);
    expect(resolveNonCollidingTick(pts, 'p1', -100, 0)).toBe(0);
    expect(clampLaneValue(1.5, 0, 1)).toBe(1);
    expect(clampLaneValue(-2, -1, 1)).toBe(-1);
  });

  it('resolveRenderPoints、resolveReferenceLines 与 buildEnvelopeVertices 正确生成包络', () => {
    const lane = makeLane('l1', { kind: 'master_gain', track_id: null, bus_id: null, target_bus_id: null, device_id: null, param_key: null }, [
      { id: 'p1', tick: 100, value: 0.2, curve: 'step' },
      { id: 'p2', tick: 200, value: 0.8, curve: 'linear' },
    ]);
    const reordered = resolveRenderPoints(lane, { laneId: 'l1', pointId: 'p1', tick: 300, value: 0.4 });
    expect(reordered.map((p) => p.id)).toEqual(['p2', 'p1']);
    expect(resolveReferenceLines({ min: 0, max: 4 }, 'gain')).toEqual([{ value: 1, tag: '0 dB' }]);
    expect(resolveReferenceLines({ min: -1, max: 1 }, 'pan')).toEqual([{ value: 0, tag: 'C' }]);

    const verts = buildEnvelopeVertices(resolveRenderPoints(lane, null), { min: 0, max: 1 }, 400, 0, 50, 1, 0);
    expect(verts[0].x).toBe(0);
    expect(verts[verts.length - 1].x).toBe(400);
    expect(verts[0].y).toBeCloseTo(verts[1].y);
    expect(verts[verts.length - 1].y).toBeCloseTo(verts[verts.length - 2].y);
  });
});
