// 速度与拍号映射表前端纯函数镜像（与 Rust `aurtrack_core::TempoMap` 解析公式 100% 对齐）。
// 供时间线标尺变拍号小节线绘制、速度曲线采样及精确 tick <-> frame 换算使用。

import type { TempoEventDto, TimeSignatureEventDto } from '../bindings';
import { PPQ } from './timelineMath';

const BPM_EPSILON = 1e-6;

/** 前端速度与拍号映射表计算输入。 */
export interface TempoMapInput {
  baseBpm: number;
  baseNum: number;
  baseDen: number;
  sampleRate: number;
  tempoEvents: readonly TempoEventDto[];
  timeSigEvents: readonly TimeSignatureEventDto[];
}

/** 时间线标尺小节线描述（支持跨拍号变更精确排布）。 */
export interface RulerBarLine {
  tick: number;
  bar: number;
  numerator: number;
  denominator: number;
  ticksPerBar: number;
  isSigChange: boolean;
}

interface TempoSegment {
  startTick: number;
  endTick: number | null;
  startFrame: number;
  endFrame: number | null;
  startBpm: number;
  endBpm: number;
  linear: boolean;
}

interface TimeSigSegment {
  startTick: number;
  startBar: number;
  numerator: number;
  denominator: number;
  barTicks: number;
}

const clampBpm = (bpm: number): number =>
  Number.isFinite(bpm) ? Math.max(20, Math.min(999, bpm)) : 120;
const sanitizeRate = (sr: number): number => (Number.isFinite(sr) && sr > 0 ? sr : 48_000);
const sanitizeInt = (v: number, fallback: number): number =>
  Number.isFinite(v) && v >= 1 ? Math.max(1, Math.min(32, Math.round(v))) : fallback;
const roundRust = (v: number): number => {
  const r = v < 0 ? -Math.round(-v) : Math.round(v);
  return r === 0 ? 0 : r;
};
const ticksPerBarForSig = (num: number, den: number): number =>
  Math.max(1, Math.trunc((PPQ * 4) / (den === 0 ? 4 : den))) * (num === 0 ? 1 : num);

/** 按时间刻升序排序、将负刻钳位至 0，并在同刻保留最后一项（与 Rust `normalize_points` 一致）。 */
function normalizeByTick<T extends { tick: number }>(points: readonly T[], fallback: T): T[] {
  const sorted = points
    .map((pt) => (pt.tick < 0 ? { ...pt, tick: 0 } : pt))
    .sort((a, b) => a.tick - b.tick);
  const dedup: T[] = [];
  for (const pt of sorted) {
    if (dedup.length > 0 && dedup[dedup.length - 1].tick === pt.tick) dedup[dedup.length - 1] = pt;
    else dedup.push(pt);
  }
  if (dedup.length === 0 || dedup[0].tick > 0) dedup.unshift(fallback);
  return dedup;
}

function segmentFrameAtTick(seg: TempoSegment, tick: number, sr: number): number {
  const dt = tick - seg.startTick;
  if (seg.linear && seg.endTick !== null) {
    const dtSeg = seg.endTick - seg.startTick;
    const db = seg.endBpm - seg.startBpm;
    const bpm = seg.startBpm + db * (dt / dtSeg);
    const scale = (60 * sr * dtSeg) / (PPQ * db);
    return seg.startFrame + scale * Math.log(bpm / seg.startBpm);
  }
  return seg.startFrame + dt * ((60 * sr) / (seg.startBpm * PPQ));
}

function segmentTickAtFrame(seg: TempoSegment, frame: number, sr: number): number {
  if (seg.linear && seg.endTick !== null && seg.endFrame !== null) {
    const dtSeg = seg.endTick - seg.startTick;
    const db = seg.endBpm - seg.startBpm;
    const df = Math.max(0, Math.min(Math.max(0, seg.endFrame - seg.startFrame), frame - seg.startFrame));
    const k = (PPQ * db) / (60 * sr * dtSeg);
    const lo = Math.min(seg.startBpm, seg.endBpm);
    const hi = Math.max(seg.startBpm, seg.endBpm);
    const bpm = Math.max(lo, Math.min(hi, seg.startBpm * Math.exp(k * df)));
    return seg.startTick + dtSeg * ((bpm - seg.startBpm) / db);
  }
  return seg.startTick + (frame - seg.startFrame) * ((seg.startBpm * PPQ) / (60 * sr));
}

function compileTempoSegments(input: TempoMapInput): TempoSegment[] {
  const sr = sanitizeRate(input.sampleRate);
  const raw = input.tempoEvents.map((ev) => ({
    tick: Number.isFinite(ev.tick) ? Math.round(ev.tick) : 0,
    bpm: clampBpm(ev.bpm),
    linear: ev.curve === 'linear',
  }));
  const dedup = normalizeByTick(raw, { tick: 0, bpm: clampBpm(input.baseBpm), linear: false });
  const segments: TempoSegment[] = [];
  let accFrame = 0;

  for (let i = 0; i < dedup.length; i += 1) {
    const cur = dedup[i];
    const next = i + 1 < dedup.length ? dedup[i + 1] : null;
    const b0 = cur.bpm;
    const b1 = next && cur.linear ? next.bpm : b0;
    const linear = next !== null && cur.linear && Math.abs(b1 - b0) > BPM_EPSILON;
    const seg: TempoSegment = {
      startTick: cur.tick, endTick: next ? next.tick : null,
      startFrame: accFrame, endFrame: null,
      startBpm: b0, endBpm: linear ? b1 : b0, linear,
    };
    if (seg.endTick !== null) {
      seg.endFrame = segmentFrameAtTick(seg, seg.endTick, sr);
      accFrame = seg.endFrame;
    }
    segments.push(seg);
  }
  return segments;
}

function compileTimeSigSegments(input: TempoMapInput): TimeSigSegment[] {
  const baseNum = sanitizeInt(input.baseNum, 4);
  const baseDen = sanitizeInt(input.baseDen, 4);
  const raw = input.timeSigEvents.map((ev) => ({
    tick: Number.isFinite(ev.tick) ? Math.round(ev.tick) : 0,
    numerator: sanitizeInt(ev.numerator, baseNum),
    denominator: sanitizeInt(ev.denominator, baseDen),
  }));
  const dedup = normalizeByTick(raw, { tick: 0, numerator: baseNum, denominator: baseDen });
  const segments: TimeSigSegment[] = [];
  let curBar = 1;
  for (let i = 0; i < dedup.length; i += 1) {
    const pt = dedup[i];
    if (i > 0) {
      const prev = dedup[i - 1];
      const delta = Math.max(0, pt.tick - prev.tick);
      curBar += Math.ceil(delta / Math.max(1, ticksPerBarForSig(prev.numerator, prev.denominator)));
    }
    segments.push({
      startTick: pt.tick, startBar: curBar,
      numerator: pt.numerator, denominator: pt.denominator,
      barTicks: ticksPerBarForSig(pt.numerator, pt.denominator),
    });
  }
  return segments;
}

function findSegmentIdx<T>(items: readonly T[], keyOf: (item: T) => number, target: number): number {
  let lo = 0;
  let hi = items.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (keyOf(items[mid]) <= target) lo = mid + 1;
    else hi = mid;
  }
  return Math.max(0, lo - 1);
}

/** 查询指定音乐刻处的瞬时速度（支持阶跃与线性斜坡过渡）。 */
export function bpmAtTick(input: TempoMapInput, tick: number): number {
  const segments = compileTempoSegments(input);
  const safeTick = Number.isFinite(tick) ? tick : 0;
  if (safeTick <= 0) return clampBpm(segments[0].startBpm);
  const seg = segments[findSegmentIdx(segments, (s) => s.startTick, safeTick)];
  if (seg.linear && seg.endTick !== null) {
    const ratio = (safeTick - seg.startTick) / (seg.endTick - seg.startTick);
    return clampBpm(seg.startBpm + (seg.endBpm - seg.startBpm) * ratio);
  }
  return clampBpm(seg.startBpm);
}

/** 查询指定音乐刻处生效的拍号。 */
export function timeSigAtTick(
  input: TempoMapInput,
  tick: number,
): { numerator: number; denominator: number } {
  const segments = compileTimeSigSegments(input);
  const safeTick = Number.isFinite(tick) ? Math.max(0, tick) : 0;
  const seg = segments[findSegmentIdx(segments, (s) => s.startTick, safeTick)];
  return { numerator: seg.numerator, denominator: seg.denominator };
}

/** 将音乐刻换算为精确音频帧（阶跃与对数线性解析积分，与 Rust `TempoMap::tick_to_frame` 同公式）。 */
export function tickToFrameWithTempoMap(input: TempoMapInput, tick: number): number {
  const segments = compileTempoSegments(input);
  const sr = sanitizeRate(input.sampleRate);
  const safeTick = Number.isFinite(tick) ? tick : 0;
  if (safeTick <= 0) return roundRust(safeTick * ((60 * sr) / (segments[0].startBpm * PPQ)));
  const seg = segments[findSegmentIdx(segments, (s) => s.startTick, safeTick)];
  return roundRust(segmentFrameAtTick(seg, safeTick, sr));
}

/** 将音频帧通过解析逆公式反算为最近的音乐刻（与 Rust `TempoMap::frame_to_tick` 同公式）。 */
export function frameToTickWithTempoMap(input: TempoMapInput, frame: number): number {
  const segments = compileTempoSegments(input);
  const sr = sanitizeRate(input.sampleRate);
  const safeFrame = Number.isFinite(frame) ? frame : 0;
  if (safeFrame <= 0) return roundRust(safeFrame * ((segments[0].startBpm * PPQ) / (60 * sr)));
  const seg = segments[findSegmentIdx(segments, (s) => s.startFrame, safeFrame)];
  return roundRust(segmentTickAtFrame(seg, safeFrame, sr));
}

/** 计算 `[0, maxTick]` 区间内的全部小节边界线（严格遵循跨拍号变更段的小节计数与重置规则）。 */
export function computeBarLines(input: TempoMapInput, maxTick: number): RulerBarLine[] {
  if (!Number.isFinite(maxTick) || maxTick < 0) return [];
  const safeMax = Math.round(maxTick);
  const segments = compileTimeSigSegments(input);
  const lines: RulerBarLine[] = [];

  for (let i = 0; i < segments.length; i += 1) {
    const seg = segments[i];
    if (seg.startTick > safeMax) break;
    const nextStart = i + 1 < segments.length ? segments[i + 1].startTick : null;
    const limit = nextStart !== null ? Math.min(safeMax, nextStart - 1) : safeMax;
    for (let barOffset = 0; ; barOffset += 1) {
      const tick = seg.startTick + barOffset * seg.barTicks;
      if (tick > limit) break;
      lines.push({
        tick, bar: seg.startBar + barOffset,
        numerator: seg.numerator, denominator: seg.denominator,
        ticksPerBar: seg.barTicks, isSigChange: i > 0 && barOffset === 0,
      });
    }
  }
  return lines;
}
