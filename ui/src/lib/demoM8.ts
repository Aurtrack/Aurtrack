// M8 浏览器预览模式本地命令模拟：MIDI CC/弯音增删改、音频瞬态切分、工程模板与崩溃恢复。

import type { MidiExpressionKindInput, ProjectTemplateDto } from './api';
import type { BusDto, ClipDto, DesktopBootstrapDto, DeviceSlotDto, MidiExpressionDto, NoteDto, TrackDto } from './bindings';

const MASTER_BUS_ID = 'bus-master';
const FOUR_BARS = 4 * 3840;
let demoM8Seq = 0;

/** 重置 M8 演示序列号（配合 `resetDemoBootstrapState` 使用）。 */
export function resetDemoM8Seq(): void { demoM8Seq = 0; }

const mkTpl = (
  id: string, name: string, name_en: string, description: string, description_en: string,
  bpm: number, track_count: number, bus_count: number, category: string,
): ProjectTemplateDto => ({
  id, name, name_en, description, description_en, bpm, time_sig_num: 4, time_sig_den: 4, track_count, bus_count, category,
});

/** 与 Rust 后端 `list_project_templates` 对齐的 4 套内置工程模板。 */
export const DEMO_PROJECT_TEMPLATES: ProjectTemplateDto[] = [
  mkTpl('empty', '空白钢琴工程', 'Blank Piano Project', '120 BPM 4/4 标准起步工程，预置 1 条透明多泛音钢琴轨道，开箱即弹。', '120 BPM 4/4 starter project with 1 transparent piano MIDI track.', 120, 1, 0, 'starter'),
  mkTpl('electronic_sidechain', '电子侧链律动模板', 'Electronic Sidechain Groove', '128 BPM 4/4 电子律动，四拍底鼓实时触发宽声场铺底侧链闪避，含子总线与母带链。', '128 BPM 4/4 four-on-the-floor kick sidechaining a wide synth pad with buses and mastering.', 128, 2, 3, 'electronic'),
  mkTpl('lofi_piano', 'Lo-Fi 钢琴律动模板', 'Lo-Fi Piano Groove', '82 BPM 4/4 复古爵士钢琴配饱和与合唱效果、摇摆鼓组及混响发送总线。', '82 BPM 4/4 warm jazz piano with saturator, chorus, reverb send, and swung GM drum kit.', 82, 2, 1, 'lofi'),
  mkTpl('band_submix', '多轨混音与母带模板', 'Multi-Track Mix & Master', '110 BPM 4/4 四轨乐队编组路由至鼓组/乐器子混音与母带链，适合混音与分轨导出。', '110 BPM 4/4 four-track band routed through Drums Bus and Music Bus into a mastered chain.', 110, 4, 2, 'mixing'),
];

const sortCc = (events: MidiExpressionDto[]) => { events.sort((a, b) => a.tick - b.tick || a.id.localeCompare(b.id)); };

function findMidiClip(state: DesktopBootstrapDto, trackId: string, clipId: string): ClipDto {
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 \`${trackId}\` 不存在`);
  if (track.frozen) throw new Error(`轨道「${track.name}」已冻结，请先解冻后再编辑`);
  const clip = track.clips.find((c) => c.id === clipId);
  if (!clip) throw new Error(`轨道 \`${trackId}\` 中不存在片段 \`${clipId}\``);
  if (clip.kind !== 'midi') throw new Error(`片段 \`${clipId}\` 不是 MIDI 片段，不支持表情事件操作`);
  return clip;
}

function assertTick(raw: unknown): number {
  if (typeof raw !== 'number' || !Number.isFinite(raw) || raw < 0) throw new Error('MIDI 表情事件时间刻 tick 必须为非负整数');
  return Math.round(raw);
}
function assertVal(raw: unknown, isBend: boolean): number {
  if (typeof raw !== 'number' || !Number.isFinite(raw) || raw < (isBend ? -1 : 0) || raw > 1) throw new Error(isBend ? '弯音值必须在 [-1.0, 1.0] 内' : 'CC 值必须在 [0.0, 1.0] 内');
  return raw;
}

function handleMidiCcAdd(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const clipId = String(args.clip_id ?? '');
  const clip = findMidiClip(state, trackId, clipId);
  const tick = assertTick(args.tick);
  const rawKind = args.kind as MidiExpressionKindInput | undefined;
  const isBend = rawKind?.type === 'pitch_bend';
  if (!isBend && !(rawKind?.type === 'cc' && Number.isInteger(rawKind.controller) && rawKind.controller >= 0 && rawKind.controller <= 127)) {
    throw new Error('无效的 MIDI 表情事件类型或控制器编号（须为 0..=127）');
  }
  const controller = isBend ? null : (rawKind as { type: 'cc'; controller: number }).controller;
  const kind: MidiExpressionKindInput = isBend ? { type: 'pitch_bend' } : { type: 'cc', controller: controller! };
  const value = assertVal(args.value, isBend);
  const eventId = typeof args.id === 'string' && args.id.trim() ? args.id.trim() : `cc-demo-${++demoM8Seq}`;
  if (!dryRun) { clip.cc_events.push({ id: eventId, tick, kind: kind.type, controller, value }); sortCc(clip.cc_events); state.revision += 1; }
  return { event_id: eventId, track_id: trackId, clip_id: clipId, tick, kind, value };
}

function handleMidiCcUpdate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const clipId = String(args.clip_id ?? '');
  const eventId = String(args.event_id ?? '');
  const clip = findMidiClip(state, trackId, clipId);
  const ev = clip.cc_events.find((item) => item.id === eventId);
  if (!ev) throw new Error(`片段 \`${clipId}\` 中不存在 MIDI 表情事件 \`${eventId}\``);
  const tick = args.tick !== undefined ? assertTick(args.tick) : ev.tick;
  const value = args.value !== undefined ? assertVal(args.value, ev.kind === 'pitch_bend') : ev.value;
  const kind: MidiExpressionKindInput = ev.kind === 'pitch_bend' ? { type: 'pitch_bend' } : { type: 'cc', controller: ev.controller ?? 0 };
  if (!dryRun) { ev.tick = tick; ev.value = value; sortCc(clip.cc_events); state.revision += 1; }
  return { event_id: eventId, track_id: trackId, clip_id: clipId, tick, kind, value };
}

function handleMidiCcDelete(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const clipId = String(args.clip_id ?? '');
  const clip = findMidiClip(state, trackId, clipId);
  const req = [
    ...(typeof args.event_id === 'string' && args.event_id ? [args.event_id] : []),
    ...(Array.isArray(args.event_ids) ? args.event_ids.map(String) : []),
  ];
  if (req.length === 0) throw new Error('请通过 event_id 或 event_ids 指定至少一个待删除的表情事件');
  const existing = new Set(clip.cc_events.map((ev) => ev.id));
  const targets = new Set<string>();
  const deletedIds: string[] = [];
  for (const id of req) {
    if (!existing.has(id)) throw new Error(`片段 \`${clipId}\` 中不存在 MIDI 表情事件 \`${id}\``);
    if (!targets.has(id)) { targets.add(id); deletedIds.push(id); }
  }
  const remaining = clip.cc_events.length - deletedIds.length;
  if (!dryRun) { clip.cc_events = clip.cc_events.filter((ev) => !targets.has(ev.id)); state.revision += 1; }
  return { track_id: trackId, clip_id: clipId, deleted_ids: deletedIds, remaining_count: remaining };
}

const mkDev = (groupId: string, name: string, polyphony: number | null = null, scTrack?: string): DeviceSlotDto => ({
  id: `dev-tpl-${++demoM8Seq}`, kind: 'node_group', name, bypassed: false, group_id: groupId, polyphony,
  plugin_path: null, plugin_id: null, has_gui: false, gui_open: false, params: [],
  sidechain_source: scTrack ? { kind: 'track', id: scTrack, pre_fader: true } : null, has_sidechain_input: groupId === 'preset.fx.sidechain_compressor' || groupId === 'preset.fx.gate',
});
const mkMidiClip = (id: string, name: string, start: number, duration: number, notes: NoteDto[]): ClipDto => ({
  id, name, kind: 'midi', start_tick: start, duration_tick: duration, muted: false, loop_enabled: false, loop_length_tick: null,
  notes, cc_events: [], asset_id: null, source_offset_frames: null,
  gain: null, fade_in_frames: null, fade_out_frames: null, fade_in_curve: null, fade_out_curve: null, reversed: false, playback_rate: 1, pitch_semitones: 0, preserve_pitch: false,
});
const mkBus = (id: string, name: string, devices: DeviceSlotDto[] = []): BusDto => ({ id, name, color: null, mixer: { gain: 1, pan: 0, muted: false, solo: false }, output_bus_id: MASTER_BUS_ID, sends: [], devices });
const mkTrack = (id: string, name: string, devices: DeviceSlotDto[], clips: ClipDto[], out = MASTER_BUS_ID, sends: TrackDto['sends'] = []): TrackDto => ({
  id, name, kind: 'midi', color: null, mixer: { gain: 0.85, pan: 0, muted: false, solo: false }, output_bus_id: out, sends, devices, clips, frozen: false, freeze_frames: null,
});

function handleSliceTransients(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? ''), clipId = String(args.clip_id ?? '');
  const mode = typeof args.mode === 'string' ? args.mode : 'split_clips';
  if (mode !== 'split_clips' && mode !== 'create_midi_groove') throw new Error(`不支持的瞬态切分模式 \`${mode}\``);
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 \`${trackId}\` 不存在`);
  if (track.frozen) throw new Error(`轨道「${track.name}」已冻结，请先解冻后再执行瞬态切分`);
  const clipIdx = track.clips.findIndex((c) => c.id === clipId);
  if (clipIdx < 0) throw new Error(`轨道 \`${trackId}\` 中不存在片段 \`${clipId}\``);
  const clip = track.clips[clipIdx];
  if (clip.kind !== 'audio') throw new Error(`片段 \`${clipId}\` 不是音频片段，不支持瞬态检测切分`);
  const sens = typeof args.sensitivity === 'number' && Number.isFinite(args.sensitivity) ? Math.max(0, Math.min(1, args.sensitivity)) : 0.55;
  const minGapMs = typeof args.min_gap_ms === 'number' && Number.isFinite(args.min_gap_ms) ? Math.max(20, Math.min(500, args.min_gap_ms)) : 80;
  const bpm = Math.max(20, state.project.tempo_bpm);
  const step = Math.max(Math.max(120, Math.round((minGapMs / 1000) * (bpm / 60) * 960)), sens >= 0.75 ? 480 : sens >= 0.4 ? 960 : 1920);
  const clipEnd = clip.start_tick + clip.duration_tick;
  const sliceTicks: number[] = [];
  for (let t = mode === 'split_clips' ? clip.start_tick + step : clip.start_tick; t < clipEnd; t += step) sliceTicks.push(t);
  if (dryRun) return { dry_run: true, mode, transient_count: sliceTicks.length, slice_ticks: sliceTicks };
  if (mode === 'split_clips') {
    if (sliceTicks.length === 0) return { mode, transient_count: 0, created_clips: 0, created_clip_ids: [], slice_ticks: [] };
    const origStart = clip.start_tick, baseOffset = clip.source_offset_frames ?? 0;
    const framesPerTick = (60 / bpm / 960) * state.project.sample_rate * Math.max(0.25, clip.playback_rate);
    const createdIds: string[] = [], added: ClipDto[] = [];
    clip.duration_tick = sliceTicks[0] - origStart;
    for (let i = 0; i < sliceTicks.length; i += 1) {
      const segStart = sliceTicks[i], segEnd = i + 1 < sliceTicks.length ? sliceTicks[i + 1] : clipEnd;
      const newId = `clip-slice-${++demoM8Seq}`;
      createdIds.push(newId);
      added.push({ ...clip, id: newId, name: `${clip.name} (${i + 2})`, start_tick: segStart, duration_tick: Math.max(1, segEnd - segStart), source_offset_frames: baseOffset + Math.round((segStart - origStart) * framesPerTick), notes: [], cc_events: [] });
    }
    track.clips.splice(clipIdx + 1, 0, ...added);
    state.revision += 1;
    return { mode, transient_count: sliceTicks.length, created_clips: createdIds.length, created_clip_ids: createdIds, slice_ticks: sliceTicks };
  }
  const newTrackId = `trk-groove-${++demoM8Seq}`, newClipId = `clip-groove-${++demoM8Seq}`, pitches = [36, 42, 38, 42];
  const notes: NoteDto[] = sliceTicks.map((tick, idx) => ({
    id: `n-groove-${++demoM8Seq}`, pitch: pitches[idx % 4], start_tick: Math.max(0, tick - clip.start_tick),
    duration_tick: Math.min(240, Math.max(1, clipEnd - tick)), velocity: idx % 2 === 0 ? 0.88 : 0.62,
  }));
  state.project.tracks.push(mkTrack(newTrackId, `${clip.name} 鼓组`, [mkDev('preset.drum.kit', '透明合成鼓组', 16)], [mkMidiClip(newClipId, `${clip.name} 律动`, clip.start_tick, clip.duration_tick, notes)]));
  state.revision += 1;
  return { mode, transient_count: sliceTicks.length, created_track_id: newTrackId, created_clip_id: newClipId, note_count: notes.length, slice_ticks: sliceTicks };
}

function buildTemplateSpec(templateId: string): { buses: BusDto[]; tracks: TrackDto[]; masterDevices: DeviceSlotDto[]; lengthTicks: number } {
  if (templateId === 'empty') {
    return { buses: [], masterDevices: [], lengthTicks: 8 * 3840, tracks: [mkTrack('trk-tpl-piano', '钢琴', [mkDev('preset.piano.transparent', '透明多泛音钢琴', 16)], [])] };
  }
  if (templateId === 'electronic_sidechain') {
    const kickNotes = Array.from({ length: 16 }, (_, i) => ({ id: `nk-${i}`, pitch: 36, start_tick: i * 960, duration_tick: 360, velocity: 0.92 }));
    const padNotes = [57, 60, 64, 67].map((p, i) => ({ id: `np-${i}`, pitch: p, start_tick: 0, duration_tick: 3720, velocity: 0.78 }));
    return {
      lengthTicks: FOUR_BARS,
      buses: [mkBus('bus-drums', 'Drums'), mkBus('bus-music', 'Music'), mkBus('bus-fx-reverb', 'FX Reverb', [mkDev('preset.fx.reverb', '透明多抽头立体声混响')])],
      tracks: [
        mkTrack('trk-kick', 'Kick', [mkDev('preset.drum.kick', '透明合成底鼓', 8)], [mkMidiClip('clip-kick', '4-on-Floor', 0, FOUR_BARS, kickNotes)], 'bus-drums'),
        mkTrack('trk-pad', 'Sidechain Pad', [mkDev('preset.synth.pad', '透明宽声场铺底', 16), mkDev('preset.fx.sidechain_compressor', '透明侧链压缩器', null, 'trk-kick')], [mkMidiClip('clip-pad', 'Sidechain Chords', 0, FOUR_BARS, padNotes)], 'bus-music', [{ target_bus_id: 'bus-fx-reverb', gain: 0.25, pre_fader: false }]),
      ],
      masterDevices: [mkDev('preset.fx.eq3', '透明三段参数均衡器'), mkDev('preset.fx.compressor', '透明立体声压缩器'), mkDev('preset.fx.saturator', '透明温暖饱和器')],
    };
  }
  if (templateId === 'lofi_piano') {
    return {
      lengthTicks: FOUR_BARS,
      buses: [mkBus('bus-fx-reverb', 'FX Reverb', [mkDev('preset.fx.reverb', '透明多抽头立体声混响')])],
      tracks: [
        mkTrack('trk-lofi-piano', 'Lo-Fi Piano', [mkDev('preset.piano.transparent', '透明多泛音钢琴', 16), mkDev('preset.fx.saturator', '透明温暖饱和器'), mkDev('preset.fx.chorus', '透明立体声合唱')], [mkMidiClip('clip-lofi-chords', 'Jazz Chords', 0, FOUR_BARS, [{ id: 'nl-1', pitch: 50, start_tick: 0, duration_tick: 3600, velocity: 0.68 }])], MASTER_BUS_ID, [{ target_bus_id: 'bus-fx-reverb', gain: 0.32, pre_fader: false }]),
        mkTrack('trk-lofi-drums', 'Lo-Fi Drums', [mkDev('preset.drum.kit', '透明合成鼓组', 16)], [mkMidiClip('clip-lofi-beat', 'Swing Beat', 0, FOUR_BARS, [{ id: 'nd-1', pitch: 36, start_tick: 0, duration_tick: 240, velocity: 0.88 }])], MASTER_BUS_ID, [{ target_bus_id: 'bus-fx-reverb', gain: 0.12, pre_fader: false }]),
      ],
      masterDevices: [],
    };
  }
  return {
    lengthTicks: FOUR_BARS,
    buses: [mkBus('bus-drums', 'Drums Bus', [mkDev('preset.fx.compressor', '透明立体声压缩器')]), mkBus('bus-music', 'Music Bus', [mkDev('preset.fx.eq3', '透明三段参数均衡器')])],
    tracks: [
      mkTrack('trk-band-drums', 'Drums', [mkDev('preset.drum.kit', '透明合成鼓组', 16)], [mkMidiClip('clip-band-drums', 'Drum Groove', 0, FOUR_BARS, [{ id: 'nb-1', pitch: 36, start_tick: 0, duration_tick: 240, velocity: 0.9 }])], 'bus-drums'),
      mkTrack('trk-band-bass', 'Bass', [mkDev('preset.synth.basic', '基础减法合成器', 8)], [mkMidiClip('clip-band-bass', 'Bassline', 0, FOUR_BARS, [{ id: 'nb-2', pitch: 36, start_tick: 0, duration_tick: 1680, velocity: 0.82 }])], 'bus-music'),
      mkTrack('trk-band-keys', 'Keys', [mkDev('preset.piano.transparent', '透明多泛音钢琴', 16)], [mkMidiClip('clip-band-keys', 'Keys Chords', 0, FOUR_BARS, [{ id: 'nb-3', pitch: 48, start_tick: 0, duration_tick: 3600, velocity: 0.7 }])], 'bus-music'),
      mkTrack('trk-band-lead', 'Lead', [mkDev('preset.synth.lead', '透明减法方波主音', 8)], [mkMidiClip('clip-band-lead', 'Lead Melody', 0, FOUR_BARS, [{ id: 'nb-4', pitch: 64, start_tick: 0, duration_tick: 960, velocity: 0.72 }])], 'bus-music'),
    ],
    masterDevices: [mkDev('preset.fx.eq3', '透明三段参数均衡器'), mkDev('preset.fx.compressor', '透明立体声压缩器')],
  };
}

function handleCreateFromTemplate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const templateId = String(args.template_id ?? '');
  const tpl = DEMO_PROJECT_TEMPLATES.find((item) => item.id === templateId);
  if (!tpl) throw new Error(`未找到工程模板 \`${templateId}\``);
  if (typeof args.name === 'string' && !args.name.trim()) throw new Error('工程名称不能为空白字符串');
  const projectName = typeof args.name === 'string' ? args.name.trim() : tpl.name;
  const { buses, tracks, masterDevices, lengthTicks } = buildTemplateSpec(templateId);
  if (!dryRun) {
    state.project = {
      ...state.project, id: `proj-tpl-${++demoM8Seq}`, name: projectName, tempo_bpm: tpl.bpm,
      time_sig_num: tpl.time_sig_num, time_sig_den: tpl.time_sig_den, length_ticks: lengthTicks,
      loop_enabled: templateId !== 'empty', loop_start_tick: 0, loop_end_tick: FOUR_BARS, auto_crossfade: true,
      master: { gain: 1, pan: 0, muted: false, solo: false }, master_devices: masterDevices, buses, tracks,
      assets: [], automation: [], markers: [], tempo_events: [], time_sig_events: [],
    };
    state.project_dir = null;
    state.history = { undo_depth: 0, redo_depth: 0, can_undo: false, can_redo: false, last_undo_label: null, last_redo_label: null };
    state.revision += 1;
  }
  return { template_id: templateId, name: projectName, track_count: tracks.length, bus_count: buses.length, tempo_bpm: tpl.bpm };
}

/** 浏览器预览模式恢复崩溃自动保存快照。 */
export function recoverDemoAutosaveState(state: DesktopBootstrapDto): DesktopBootstrapDto {
  const snap = state.recovery_snapshot;
  if (!snap) throw new Error('未找到可恢复的自动保存快照');
  state.project.name = snap.project_name;
  state.project_dir = snap.origin_dir;
  state.recovery_snapshot = null;
  state.revision = Math.max(state.revision + 1, snap.revision + 1);
  return state;
}

/** 浏览器预览模式放弃崩溃自动保存快照。 */
export function discardDemoAutosaveState(state: DesktopBootstrapDto): void { state.recovery_snapshot = null; }

/** 尝试在浏览器预览模式下执行 M8 演示命令；未覆盖的命令返回 `null`。 */
export function executeDemoM8Command(
  state: DesktopBootstrapDto, cmd: string, args: Record<string, unknown>, dryRun: boolean,
): { data: unknown } | null {
  switch (cmd) {
    case 'midi_cc.add': return { data: handleMidiCcAdd(state, args, dryRun) };
    case 'midi_cc.update': return { data: handleMidiCcUpdate(state, args, dryRun) };
    case 'midi_cc.delete': return { data: handleMidiCcDelete(state, args, dryRun) };
    case 'clip.slice_transients': return { data: handleSliceTransients(state, args, dryRun) };
    case 'project.templates': return { data: { templates: DEMO_PROJECT_TEMPLATES } };
    case 'project.create_from_template': return { data: handleCreateFromTemplate(state, args, dryRun) };
    default: return null;
  }
}
