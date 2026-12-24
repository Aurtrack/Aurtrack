// M7 浏览器预览模式（无 Tauri 运行时）本地命令模拟实现：
// 支持音频片段反转/倍速/移调/保调编辑、设备侧链绑定与防环校验、速度事件与拍号事件增删改。

import type { DesktopBootstrapDto, DeviceSlotDto, ProjectSnapshotDto, SidechainSourceDto } from './bindings';

const MASTER_BUS_ID = 'bus-master';
const VALID_TIME_SIG_DENS = new Set([1, 2, 4, 8, 16, 32]);

let demoM7Seq = 0;

/** 重置 M7 演示序列号（配合 `resetDemoBootstrapState` 使用）。 */
export function resetDemoM7Seq(): void {
  demoM7Seq = 0;
}

function wouldCycleSidechain(
  ownerKind: 'track' | 'bus' | 'master',
  ownerId: string,
  candidateKind: 'track' | 'bus',
  candidateId: string,
  project: ProjectSnapshotDto,
): boolean {
  if (ownerKind === 'master') return false;
  const startKey = `${ownerKind}:${ownerId}`;
  const targetKey = `${candidateKind}:${candidateId}`;
  if (startKey === targetKey) return true;

  const outgoing = new Map<string, string[]>();
  const addEdge = (from: string, to: string) => {
    const list = outgoing.get(from);
    if (list) list.push(to);
    else outgoing.set(from, [to]);
  };
  const addSc = (devices: readonly DeviceSlotDto[], dst: string) => {
    for (const dev of devices) {
      const sc = dev.sidechain_source;
      if (!sc) continue;
      if (sc.kind === 'track') addEdge(`track:${sc.id}`, dst);
      else if (sc.kind === 'bus' && sc.id !== MASTER_BUS_ID) addEdge(`bus:${sc.id}`, dst);
    }
  };

  for (const track of project.tracks) {
    const tKey = `track:${track.id}`;
    if (track.output_bus_id && track.output_bus_id !== MASTER_BUS_ID) {
      addEdge(tKey, `bus:${track.output_bus_id}`);
    }
    for (const s of track.sends) {
      if (s.target_bus_id !== MASTER_BUS_ID) addEdge(tKey, `bus:${s.target_bus_id}`);
    }
    addSc(track.devices, tKey);
  }
  for (const bus of project.buses) {
    const bKey = `bus:${bus.id}`;
    if (bus.output_bus_id && bus.output_bus_id !== MASTER_BUS_ID) {
      addEdge(bKey, `bus:${bus.output_bus_id}`);
    }
    for (const s of bus.sends) {
      if (s.target_bus_id !== MASTER_BUS_ID) addEdge(bKey, `bus:${s.target_bus_id}`);
    }
    addSc(bus.devices, bKey);
  }

  const visited = new Set<string>([startKey]);
  const queue = [startKey];
  while (queue.length > 0) {
    const cur = queue.shift();
    if (!cur) continue;
    for (const next of outgoing.get(cur) ?? []) {
      if (next === targetKey) return true;
      if (!visited.has(next)) {
        visited.add(next);
        queue.push(next);
      }
    }
  }
  return false;
}

function locateDeviceSlot(
  project: ProjectSnapshotDto,
  deviceId: string,
): { slot: DeviceSlotDto; ownerKind: 'track' | 'bus' | 'master'; ownerId: string } | null {
  for (const slot of project.master_devices) {
    if (slot.id === deviceId) return { slot, ownerKind: 'master', ownerId: MASTER_BUS_ID };
  }
  for (const bus of project.buses) {
    for (const slot of bus.devices) {
      if (slot.id === deviceId) return { slot, ownerKind: 'bus', ownerId: bus.id };
    }
  }
  for (const track of project.tracks) {
    for (const slot of track.devices) {
      if (slot.id === deviceId) return { slot, ownerKind: 'track', ownerId: track.id };
    }
  }
  return null;
}

function handleDemoDeviceSetSidechain(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const deviceId = String(args.device_id ?? '');
  const located = locateDeviceSlot(state.project, deviceId);
  if (!located) throw new Error(`设备槽 ${deviceId} 不存在`);

  const rawSource = args.source;
  if (rawSource === null || rawSource === undefined) {
    if (!dryRun) {
      located.slot.sidechain_source = null;
      state.revision += 1;
    }
    return { device_id: deviceId, sidechain_source: null };
  }

  const src = rawSource as Record<string, unknown>;
  let nextDto: SidechainSourceDto;
  if (src.type === 'track') {
    const trackId = String(src.track_id ?? '');
    if (!state.project.tracks.some((t) => t.id === trackId)) {
      throw new Error(`侧链源轨道 ${trackId} 不存在`);
    }
    if (wouldCycleSidechain(located.ownerKind, located.ownerId, 'track', trackId, state.project)) {
      throw new Error('检测到混音路由或侧链环路：侧链依赖不能形成反馈环');
    }
    nextDto = { kind: 'track', id: trackId, pre_fader: Boolean(src.pre_fader) };
  } else if (src.type === 'bus') {
    const busId = String(src.bus_id ?? '');
    if (busId === MASTER_BUS_ID) throw new Error('侧链输入源不能引用主总线 bus-master');
    if (!state.project.buses.some((b) => b.id === busId)) {
      throw new Error(`侧链源总线 ${busId} 不存在`);
    }
    if (wouldCycleSidechain(located.ownerKind, located.ownerId, 'bus', busId, state.project)) {
      throw new Error('检测到混音路由或侧链环路：侧链依赖不能形成反馈环');
    }
    nextDto = { kind: 'bus', id: busId, pre_fader: false };
  } else {
    throw new Error('侧链输入源格式无效，必须提供 track 或 bus');
  }

  if (!dryRun) {
    located.slot.sidechain_source = nextDto;
    state.revision += 1;
  }
  return { device_id: deviceId, sidechain_source: rawSource };
}

function handleDemoClipUpdate(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  if (args.clear_loop_length === true && args.loop_length !== undefined && args.loop_length !== null) {
    throw new Error('请勿同时传入 loop_length 与 clear_loop_length: true');
  }
  const trackId = String(args.track_id ?? '');
  const clipId = String(args.clip_id ?? '');
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 ${trackId} 不存在`);
  if (track.frozen) throw new Error(`轨道「${track.name}」已冻结，请先解冻后再编辑`);
  const clip = track.clips.find((c) => c.id === clipId);
  if (!clip) throw new Error(`片段 ${clipId} 不存在`);

  const hasAudioFields =
    args.source_offset_frames !== undefined ||
    args.gain !== undefined ||
    args.fade_in_frames !== undefined ||
    args.fade_out_frames !== undefined ||
    args.fade_in_curve !== undefined ||
    args.fade_out_curve !== undefined ||
    args.reversed !== undefined ||
    args.playback_rate !== undefined ||
    args.pitch_semitones !== undefined ||
    args.preserve_pitch !== undefined;
  if (clip.kind !== 'audio' && hasAudioFields) {
    throw new Error(`MIDI 片段 ${clipId} 不支持音频专用编辑参数`);
  }

  if (typeof args.playback_rate === 'number') {
    if (!Number.isFinite(args.playback_rate) || args.playback_rate < 0.25 || args.playback_rate > 4) {
      throw new Error('playback_rate 超出合法范围 [0.25, 4.0]');
    }
  }
  if (typeof args.pitch_semitones === 'number') {
    if (!Number.isFinite(args.pitch_semitones) || args.pitch_semitones < -24 || args.pitch_semitones > 24) {
      throw new Error('pitch_semitones 超出合法范围 [-24.0, 24.0]');
    }
  }
  if (args.loop_length !== undefined && args.loop_length !== null) {
    if (typeof args.loop_length !== 'number' || !Number.isFinite(args.loop_length) || args.loop_length < 1) {
      throw new Error('loop_length 必须为大于等于 1 的有限正整数');
    }
  }

  const nextName = typeof args.name === 'string' && args.name.trim() ? args.name.trim() : clip.name;
  const nextStart = typeof args.start === 'number' && Number.isFinite(args.start) ? Math.max(0, Math.round(args.start)) : clip.start_tick;
  const nextDuration = typeof args.duration === 'number' && Number.isFinite(args.duration) ? Math.max(1, Math.round(args.duration)) : clip.duration_tick;
  const nextMuted = typeof args.muted === 'boolean' ? args.muted : clip.muted;
  const nextLoopEnabled = typeof args.loop_enabled === 'boolean' ? args.loop_enabled : clip.loop_enabled;
  const nextLoopLength =
    args.clear_loop_length === true
      ? null
      : typeof args.loop_length === 'number'
        ? Math.max(1, Math.round(args.loop_length))
        : clip.loop_length_tick;

  if (!dryRun) {
    clip.name = nextName;
    clip.start_tick = nextStart;
    clip.duration_tick = nextDuration;
    clip.muted = nextMuted;
    clip.loop_enabled = nextLoopEnabled;
    clip.loop_length_tick = nextLoopLength;
    if (typeof args.source_offset_frames === 'number') clip.source_offset_frames = Math.max(0, Math.round(args.source_offset_frames));
    if (typeof args.gain === 'number') clip.gain = Math.max(0, Math.min(4, args.gain));
    if (typeof args.fade_in_frames === 'number') clip.fade_in_frames = Math.max(0, Math.round(args.fade_in_frames));
    if (typeof args.fade_out_frames === 'number') clip.fade_out_frames = Math.max(0, Math.round(args.fade_out_frames));
    if (typeof args.fade_in_curve === 'string') clip.fade_in_curve = args.fade_in_curve;
    if (typeof args.fade_out_curve === 'string') clip.fade_out_curve = args.fade_out_curve;
    if (typeof args.reversed === 'boolean') clip.reversed = args.reversed;
    if (typeof args.playback_rate === 'number') clip.playback_rate = args.playback_rate;
    if (typeof args.pitch_semitones === 'number') clip.pitch_semitones = args.pitch_semitones;
    if (typeof args.preserve_pitch === 'boolean') clip.preserve_pitch = args.preserve_pitch;
    state.revision += 1;
  }

  return {
    track_id: trackId,
    clip_id: clipId,
    name: nextName,
    start: nextStart,
    duration: nextDuration,
    muted: nextMuted,
    loop_enabled: nextLoopEnabled,
    loop_length: nextLoopLength,
  };
}

function assertValidBpm(bpm: unknown): number {
  if (typeof bpm !== 'number' || !Number.isFinite(bpm) || bpm < 20 || bpm > 999) {
    throw new Error('速度 BPM 必须在合法范围 [20.0, 999.0] 内');
  }
  return bpm;
}

function assertNonNegativeTick(tick: unknown): number {
  if (typeof tick !== 'number' || !Number.isFinite(tick) || tick < 0) {
    throw new Error('事件时间刻 tick 必须为非负整数');
  }
  return Math.round(tick);
}

function handleDemoTempoCreate(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const tick = assertNonNegativeTick(args.tick);
  const bpm = assertValidBpm(args.bpm);
  const curve = args.curve === 'linear' ? 'linear' : 'step';
  if (state.project.tempo_events.some((ev) => ev.tick === tick)) {
    throw new Error(`时间刻 ${tick} 处已存在速度事件`);
  }
  const eventId =
    typeof args.id === 'string' && args.id.trim() ? args.id.trim() : `tev-demo-${++demoM7Seq}`;
  if (!dryRun) {
    state.project.tempo_events.push({ id: eventId, tick, bpm, curve });
    state.project.tempo_events.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
    state.revision += 1;
  }
  return { event_id: eventId, tick, bpm, curve };
}

function handleDemoTempoUpdate(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const eventId = String(args.event_id ?? '');
  const event = state.project.tempo_events.find((ev) => ev.id === eventId);
  if (!event) throw new Error(`速度事件 ${eventId} 不存在`);

  const nextTick = args.tick !== undefined ? assertNonNegativeTick(args.tick) : event.tick;
  const nextBpm = args.bpm !== undefined ? assertValidBpm(args.bpm) : event.bpm;
  const nextCurve =
    args.curve !== undefined ? (args.curve === 'linear' ? 'linear' : 'step') : event.curve;
  if (state.project.tempo_events.some((ev) => ev.id !== eventId && ev.tick === nextTick)) {
    throw new Error(`时间刻 ${nextTick} 处已存在其他速度事件`);
  }
  if (!dryRun) {
    event.tick = nextTick;
    event.bpm = nextBpm;
    event.curve = nextCurve;
    state.project.tempo_events.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
    state.revision += 1;
  }
  return { event_id: eventId, tick: nextTick, bpm: nextBpm, curve: nextCurve };
}

function handleDemoTempoDelete(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const eventId = String(args.event_id ?? '');
  const idx = state.project.tempo_events.findIndex((ev) => ev.id === eventId);
  if (idx < 0) throw new Error(`速度事件 ${eventId} 不存在`);
  if (!dryRun) {
    state.project.tempo_events.splice(idx, 1);
    state.revision += 1;
  }
  return { deleted_event_id: eventId };
}

function handleDemoTimeSigSet(
  state: DesktopBootstrapDto,
  args: Record<string, unknown>,
  dryRun: boolean,
): Record<string, unknown> {
  const tick = assertNonNegativeTick(args.tick);
  const explicitId = typeof args.id === 'string' && args.id.trim() ? args.id.trim() : null;

  if (args.remove === true) {
    const idx = explicitId
      ? state.project.time_sig_events.findIndex((ev) => ev.id === explicitId)
      : state.project.time_sig_events.findIndex((ev) => ev.tick === tick);
    if (idx < 0) throw new Error(`未找到待移除的拍号事件（tick=${tick}）`);
    const removedTick = state.project.time_sig_events[idx].tick;
    if (!dryRun) {
      state.project.time_sig_events.splice(idx, 1);
      state.revision += 1;
    }
    return { removed: true, tick: removedTick };
  }

  const num = args.numerator;
  const den = args.denominator;
  if (typeof num !== 'number' || !Number.isInteger(num) || num < 1 || num > 32) {
    throw new Error('拍号分子 numerator 必须为 1..=32 的整数');
  }
  if (typeof den !== 'number' || !VALID_TIME_SIG_DENS.has(den)) {
    throw new Error('拍号分母 denominator 必须为 1/2/4/8/16/32');
  }

  const existingIdx = explicitId
    ? state.project.time_sig_events.findIndex((ev) => ev.id === explicitId)
    : state.project.time_sig_events.findIndex((ev) => ev.tick === tick);

  const eventId =
    existingIdx >= 0
      ? state.project.time_sig_events[existingIdx].id
      : explicitId ?? `ts-demo-${++demoM7Seq}`;

  if (!dryRun) {
    if (existingIdx >= 0) {
      state.project.time_sig_events[existingIdx] = { id: eventId, tick, numerator: num, denominator: den };
    } else {
      state.project.time_sig_events.push({ id: eventId, tick, numerator: num, denominator: den });
    }
    state.project.time_sig_events.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id));
    state.revision += 1;
  }
  return { event_id: eventId, tick, numerator: num, denominator: den };
}

/** 尝试在浏览器预览模式下执行 M7 演示命令；未覆盖的命令返回 `null`。 */
export function executeDemoM7Command(
  state: DesktopBootstrapDto,
  cmd: string,
  args: Record<string, unknown>,
  dryRun: boolean,
): { data: unknown } | null {
  switch (cmd) {
    case 'clip.update':
      return { data: handleDemoClipUpdate(state, args, dryRun) };
    case 'device.set_sidechain':
      return { data: handleDemoDeviceSetSidechain(state, args, dryRun) };
    case 'tempo.create':
      return { data: handleDemoTempoCreate(state, args, dryRun) };
    case 'tempo.update':
      return { data: handleDemoTempoUpdate(state, args, dryRun) };
    case 'tempo.delete':
      return { data: handleDemoTempoDelete(state, args, dryRun) };
    case 'timesig.set':
      return { data: handleDemoTimeSigSet(state, args, dryRun) };
    default:
      return null;
  }
}
