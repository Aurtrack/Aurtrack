// M9 浏览器预览模式本地命令模拟：片段复制/并轨、轨道复制/重排/更新、语义色标与工程自动交叉淡变。

import type { ClipDto, DesktopBootstrapDto, DeviceSlotDto, MidiExpressionDto, NoteDto, TrackDto } from './bindings';
import { tickToFrameWithTempoMap, type TempoMapInput } from './math/tempoMapMath';
import { PPQ } from './math/timelineMath';

const MASTER_BUS_ID = 'bus-master';
const VALID_COLOR_RE = /^[A-Za-z0-9_-]+$/;
let demoM9Seq = 0;

/** 重置 M9 演示序列号（配合 `resetDemoBootstrapState` 使用）。 */
export function resetDemoM9Seq(): void { demoM9Seq = 0; }

/** 校验语义色标（与 Rust `validate_optional_color` 100% 对齐：非空、≤32 字节、仅 ASCII 字母/数字/`-`/`_`）。 */
export function validateDemoColorTag(raw: string, context: string): string {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 32 || !VALID_COLOR_RE.test(trimmed)) {
    throw new Error(`${context} 的标签色名 \`${raw}\` 非法`);
  }
  return trimmed;
}

/** 统一处理 `track.update` 与 `bus.update` 的 `color` / `clear_color` 互斥校验与写入。 */
export function applyDemoColorUpdate(
  target: { color: string | null }, args: Record<string, unknown>, dryRun: boolean, context: string,
): string | null {
  if (args.clear_color === true && args.color !== undefined) throw new Error('请勿同时传入 color 与 clear_color: true');
  const nextColor = args.clear_color === true ? null : typeof args.color === 'string' ? validateDemoColorTag(args.color, context) : target.color;
  if (!dryRun) target.color = nextColor;
  return nextColor;
}

const cloneClipFresh = (src: ClipDto, id: string, name: string, start: number): ClipDto => ({
  ...src, id, name, start_tick: start,
  notes: src.notes.map((n) => ({ ...n, id: `n-dup-${++demoM9Seq}` })),
  cc_events: src.cc_events.map((ev) => ({ ...ev, id: `cc-dup-${++demoM9Seq}` })),
});

const cloneDeviceFresh = (slot: DeviceSlotDto): DeviceSlotDto => ({
  ...slot, id: `dev-dup-${++demoM9Seq}`,
  params: slot.params.map((p) => ({ ...p })),
  sidechain_source: slot.sidechain_source ? { ...slot.sidechain_source } : null,
});

const makeBaseClip = (id: string, name: string, kind: 'midi' | 'audio', start: number, duration: number): ClipDto => ({
  id, name, kind, start_tick: start, duration_tick: duration,
  muted: false, loop_enabled: false, loop_length_tick: null, notes: [], cc_events: [],
  asset_id: null, source_offset_frames: null, gain: null, fade_in_frames: null, fade_out_frames: null,
  fade_in_curve: null, fade_out_curve: null, reversed: false, playback_rate: 1, pitch_semitones: 0, preserve_pitch: false,
});

function appendMidiWindow(
  winStart: number, winEnd: number, maxRel: number | null, origin: number,
  clip: ClipDto, outNotes: NoteDto[], outCc: MidiExpressionDto[],
): void {
  for (const n of clip.notes) {
    if (n.start_tick < 0 || (maxRel !== null && n.start_tick >= maxRel)) continue;
    const absStart = winStart + n.start_tick;
    if (absStart >= winEnd) continue;
    const dur = Math.min(absStart + n.duration_tick, winEnd) - absStart;
    if (dur > 0) outNotes.push({ id: `n-cons-${++demoM9Seq}`, pitch: n.pitch, start_tick: absStart - origin, duration_tick: dur, velocity: n.velocity });
  }
  for (const ev of clip.cc_events) {
    if (ev.tick < 0 || (maxRel !== null && ev.tick >= maxRel)) continue;
    const absTick = winStart + ev.tick;
    if (absTick < winEnd) outCc.push({ ...ev, id: `cc-cons-${++demoM9Seq}`, tick: absTick - origin });
  }
}

function flattenMidiClips(clips: readonly ClipDto[], minStart: number): { notes: NoteDto[]; cc: MidiExpressionDto[] } {
  const active = clips.filter((c) => !c.muted).sort((a, b) => a.start_tick - b.start_tick || a.id.localeCompare(b.id));
  const outNotes: NoteDto[] = [], outCc: MidiExpressionDto[] = [];
  for (const clip of active) {
    const rawPeriod = clip.loop_enabled ? (clip.loop_length_tick ?? clip.duration_tick) : 0;
    const period = rawPeriod > 0 && rawPeriod < clip.duration_tick ? rawPeriod : null;
    if (period !== null) {
      for (let it = 0; it < clip.duration_tick; it += period) {
        const end = Math.min(it + period, clip.duration_tick);
        appendMidiWindow(clip.start_tick + it, clip.start_tick + end, period, minStart, clip, outNotes, outCc);
      }
    } else {
      appendMidiWindow(clip.start_tick, clip.start_tick + clip.duration_tick, null, minStart, clip, outNotes, outCc);
    }
  }
  outNotes.sort((a, b) => a.start_tick - b.start_tick || a.pitch - b.pitch || a.duration_tick - b.duration_tick);
  outCc.sort((a, b) => a.tick - b.tick || a.kind.localeCompare(b.kind) || a.id.localeCompare(b.id));
  return { notes: outNotes, cc: outCc };
}

function replaceClips(track: TrackDto, replacedIds: ReadonlySet<string>, consolidated: ClipDto): void {
  const firstIdx = track.clips.findIndex((c) => replacedIds.has(c.id));
  track.clips = track.clips.filter((c) => !replacedIds.has(c.id));
  track.clips.splice(firstIdx >= 0 ? Math.min(firstIdx, track.clips.length) : track.clips.length, 0, consolidated);
}

function handleClipDuplicate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? ''), clipId = String(args.clip_id ?? '');
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 \`${trackId}\` 不存在`);
  if (track.frozen) throw new Error(`轨道「${track.name}」已冻结，请先解冻后再编辑`);
  const source = track.clips.find((c) => c.id === clipId);
  if (!source) throw new Error(`轨道 \`${trackId}\` 中不存在片段 \`${clipId}\``);
  if (typeof args.name === 'string' && !args.name.trim()) throw new Error('片段名称不能为空白字符串');
  const name = typeof args.name === 'string' ? args.name.trim() : `${source.name} 副本`;
  const start = typeof args.target_start === 'number' && Number.isFinite(args.target_start)
    ? Math.max(0, Math.round(args.target_start))
    : source.start_tick + source.duration_tick;
  const clip_id = typeof args.new_clip_id === 'string' && args.new_clip_id.trim()
    ? args.new_clip_id.trim()
    : `clip-dup-${++demoM9Seq}`;
  if (!dryRun) { track.clips.push(cloneClipFresh(source, clip_id, name, start)); state.revision += 1; }
  return { track_id: trackId, source_clip_id: clipId, clip_id, start, duration: source.duration_tick, name };
}

function handleClipConsolidate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const rawIds = Array.isArray(args.clip_ids) ? args.clip_ids.map(String) : [];
  const sourceIds: string[] = [];
  const seen = new Set<string>();
  for (const id of rawIds) { if (id && !seen.has(id)) { seen.add(id); sourceIds.push(id); } }
  if (sourceIds.length === 0) throw new Error('待并轨片段列表 clip_ids 不能为空');
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 \`${trackId}\` 不存在`);
  if (track.frozen) throw new Error(`轨道「${track.name}」已冻结，请先解冻后再执行片段并轨`);

  const selected: ClipDto[] = [];
  let minStart = Number.POSITIVE_INFINITY, maxEnd = Number.NEGATIVE_INFINITY;
  for (const cid of sourceIds) {
    const clip = track.clips.find((c) => c.id === cid);
    if (!clip) throw new Error(`轨道 \`${trackId}\` 中不存在片段 \`${cid}\``);
    if (clip.kind !== track.kind) throw new Error(`片段 \`${cid}\` 的内容类型与轨道 \`${trackId}\` 不匹配`);
    minStart = Math.min(minStart, clip.start_tick);
    maxEnd = Math.max(maxEnd, clip.start_tick + clip.duration_tick);
    selected.push(clip);
  }
  const duration = maxEnd - minStart;
  if (minStart < 0 || duration <= 0) throw new Error('所选片段的时间并集总时长必须大于 0');
  const name = typeof args.name === 'string' && args.name.trim() ? args.name.trim() : `${selected[0].name} 并轨`;
  if (dryRun) return { dry_run: true, track_id: trackId, kind: track.kind, source_clip_ids: sourceIds, start: minStart, duration, name };

  const clip_id = `clip-cons-${++demoM9Seq}`;
  if (track.kind === 'midi') {
    const { notes, cc } = flattenMidiClips(selected, minStart);
    replaceClips(track, seen, { ...makeBaseClip(clip_id, name, 'midi', minStart, duration), notes, cc_events: cc });
    state.revision += 1;
    return { track_id: trackId, kind: 'midi', clip_id, replaced_clip_ids: sourceIds, start: minStart, duration, note_count: notes.length, cc_count: cc.length, name };
  }

  const tempoInput: TempoMapInput = {
    baseBpm: state.project.tempo_bpm, baseNum: state.project.time_sig_num, baseDen: state.project.time_sig_den,
    sampleRate: state.project.sample_rate, tempoEvents: state.project.tempo_events, timeSigEvents: state.project.time_sig_events,
  };
  const frames = Math.max(1, tickToFrameWithTempoMap(tempoInput, maxEnd) - tickToFrameWithTempoMap(tempoInput, minStart));
  const asset_id = `asset-cons-${++demoM9Seq}`;
  state.project.assets.push({
    id: asset_id, name: `${name}.wav`, relative_path: `media/${asset_id}.wav`,
    blake3: `demo${String(demoM9Seq).padStart(60, '0')}`, sample_rate: state.project.sample_rate, channels: 2, frames,
  });
  replaceClips(track, seen, { ...makeBaseClip(clip_id, name, 'audio', minStart, duration), asset_id, source_offset_frames: 0, gain: 1 });
  state.revision += 1;
  return { track_id: trackId, kind: 'audio', clip_id, asset_id, frames, replaced_clip_ids: sourceIds, start: minStart, duration, name };
}

function handleTrackDuplicate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const idx = state.project.tracks.findIndex((t) => t.id === trackId);
  if (idx < 0) throw new Error(`轨道 \`${trackId}\` 不存在`);
  const src = state.project.tracks[idx];
  if (typeof args.name === 'string' && !args.name.trim()) throw new Error('轨道名称不能为空白字符串');
  const name = typeof args.name === 'string' ? args.name.trim() : `${src.name} 副本`;
  const track_id = typeof args.new_track_id === 'string' && args.new_track_id.trim() ? args.new_track_id.trim() : `trk-dup-${++demoM9Seq}`;
  const devices = src.devices.map(cloneDeviceFresh);
  const clips = args.include_clips !== false ? src.clips.map((c) => cloneClipFresh(c, `clip-dup-${++demoM9Seq}`, c.name, c.start_tick)) : [];
  const index = idx + 1;
  if (!dryRun) {
    state.project.tracks.splice(index, 0, {
      id: track_id, name, kind: src.kind, color: src.color, mixer: { ...src.mixer }, output_bus_id: src.output_bus_id,
      sends: src.sends.map((s) => ({ ...s })), devices, clips, frozen: false, freeze_frames: null,
    });
    state.revision += 1;
  }
  return { source_track_id: trackId, track_id, index, name, clip_count: clips.length, device_count: devices.length };
}

function handleTrackReorder(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const from_index = state.project.tracks.findIndex((t) => t.id === trackId);
  if (from_index < 0) throw new Error(`轨道 \`${trackId}\` 不存在`);
  const to_index = args.to_index;
  if (typeof to_index !== 'number' || !Number.isInteger(to_index) || to_index < 0 || to_index >= state.project.tracks.length) {
    throw new Error(`目标轨道下标 to_index=${String(to_index)} 超出轨道列表范围`);
  }
  if (!dryRun) {
    if (from_index !== to_index) {
      const [moved] = state.project.tracks.splice(from_index, 1);
      state.project.tracks.splice(to_index, 0, moved);
    }
    state.revision += 1;
  }
  return { track_id: trackId, from_index, to_index };
}

function handleTrackUpdate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const trackId = String(args.track_id ?? '');
  const track = state.project.tracks.find((t) => t.id === trackId);
  if (!track) throw new Error(`轨道 \`${trackId}\` 不存在`);
  if (typeof args.name === 'string' && !args.name.trim()) throw new Error('轨道名称不能为空白字符串');
  const nextOut = typeof args.output_bus === 'string' ? args.output_bus : undefined;
  if (nextOut && nextOut !== MASTER_BUS_ID && !state.project.buses.some((b) => b.id === nextOut)) {
    throw new Error(`未找到目标总线 ${nextOut}`);
  }
  const color = applyDemoColorUpdate(track, args, dryRun, `轨道 \`${trackId}\``);
  if (!dryRun) {
    if (typeof args.name === 'string') track.name = args.name.trim();
    if (nextOut) track.output_bus_id = nextOut;
    if (typeof args.gain === 'number') track.mixer.gain = args.gain;
    if (typeof args.pan === 'number') track.mixer.pan = args.pan;
    if (typeof args.muted === 'boolean') track.mixer.muted = args.muted;
    if (typeof args.solo === 'boolean') track.mixer.solo = args.solo;
    state.revision += 1;
  }
  return { track_id: track.id, name: track.name, color, output_bus: track.output_bus_id, mixer: track.mixer };
}

function handleProjectUpdate(state: DesktopBootstrapDto, args: Record<string, unknown>, dryRun: boolean): Record<string, unknown> {
  const proj = state.project;
  if (typeof args.name === 'string' && !args.name.trim()) throw new Error('工程名称不能为空白字符串');
  if (typeof args.tempo === 'number' && (!Number.isFinite(args.tempo) || args.tempo < 20 || args.tempo > 999)) {
    throw new Error('速度 BPM 必须在合法范围 [20.0, 999.0] 内');
  }
  if (!dryRun) {
    if (typeof args.name === 'string') proj.name = args.name.trim();
    if (typeof args.sample_rate === 'number' && args.sample_rate > 0) proj.sample_rate = Math.round(args.sample_rate);
    if (typeof args.tempo === 'number') proj.tempo_bpm = args.tempo;
    const ts = args.time_signature as { numerator?: number; denominator?: number } | undefined;
    if (ts && typeof ts.numerator === 'number' && typeof ts.denominator === 'number') {
      proj.time_sig_num = Math.round(ts.numerator);
      proj.time_sig_den = Math.round(ts.denominator);
    }
    if (typeof args.length_bars === 'number' && args.length_bars >= 1) {
      proj.length_ticks = Math.round(args.length_bars) * Math.round((PPQ * 4 * proj.time_sig_num) / proj.time_sig_den);
    }
    if (typeof args.loop_enabled === 'boolean') proj.loop_enabled = args.loop_enabled;
    if (typeof args.loop_start === 'number') proj.loop_start_tick = Math.max(0, Math.round(args.loop_start));
    if (typeof args.loop_end === 'number') proj.loop_end_tick = Math.max(1, Math.round(args.loop_end));
    if (typeof args.auto_crossfade === 'boolean') proj.auto_crossfade = args.auto_crossfade;
    state.revision += 1;
  }
  return {
    name: proj.name, sample_rate: proj.sample_rate, tempo: proj.tempo_bpm,
    loop_enabled: proj.loop_enabled, loop_start: proj.loop_start_tick, loop_end: proj.loop_end_tick,
    auto_crossfade: proj.auto_crossfade, master: proj.master,
  };
}

/** 尝试在浏览器预览模式下执行 M9 演示命令；未覆盖的命令返回 `null`。 */
export function executeDemoM9Command(
  state: DesktopBootstrapDto, cmd: string, args: Record<string, unknown>, dryRun: boolean,
): { data: unknown } | null {
  switch (cmd) {
    case 'clip.duplicate': return { data: handleClipDuplicate(state, args, dryRun) };
    case 'clip.consolidate': return { data: handleClipConsolidate(state, args, dryRun) };
    case 'track.duplicate': return { data: handleTrackDuplicate(state, args, dryRun) };
    case 'track.reorder': return { data: handleTrackReorder(state, args, dryRun) };
    case 'track.update': return { data: handleTrackUpdate(state, args, dryRun) };
    case 'project.update': return { data: handleProjectUpdate(state, args, dryRun) };
    default: return null;
  }
}
