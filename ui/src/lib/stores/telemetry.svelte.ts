// 60Hz 高频实时遥测状态仓库（播放头位置、乐观拖拽擦洗、主总线与各轨立体声峰值电平、峰值保持衰减）。

import type { TelemetryEvent, TransportChangedEvent } from '../bindings';

export type RecordingPhase = 'idle' | 'counting_in' | 'recording';

/** 将后端推送的录音阶段字符串归一化为受支持的联合类型。 */
export function normalizeRecordingPhase(phase: string): RecordingPhase {
  if (phase === 'counting_in' || phase === 'recording') return phase;
  return 'idle';
}

export interface StereoPeakHold {
  left: number;
  right: number;
  holdLeft: number;
  holdRight: number;
  clipped: boolean;
}

const PEAK_FALL_RATE = 0.88;
const HOLD_DECAY_RATE = 0.965;
const CLIP_THRESHOLD = 0.999;
const SEEK_GUARD_MS = 120;

function sanitizeLevel(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  return Math.min(4, value);
}

function advanceHold(prev: StereoPeakHold | undefined, rawL: number, rawR: number): StereoPeakHold {
  const l = sanitizeLevel(rawL);
  const r = sanitizeLevel(rawR);
  const prevL = prev?.left ?? 0;
  const prevR = prev?.right ?? 0;
  const smoothL = Math.max(l, prevL * PEAK_FALL_RATE);
  const smoothR = Math.max(r, prevR * PEAK_FALL_RATE);
  const holdL = Math.max(l, (prev?.holdLeft ?? 0) * HOLD_DECAY_RATE);
  const holdR = Math.max(r, (prev?.holdRight ?? 0) * HOLD_DECAY_RATE);
  const clipped = (prev?.clipped ?? false) || l >= CLIP_THRESHOLD || r >= CLIP_THRESHOLD;
  return { left: smoothL, right: smoothR, holdLeft: holdL, holdRight: holdR, clipped };
}

class TelemetryStore {
  transportFrame = $state(0);
  transportTick = $state(0);
  isPlaying = $state(false);
  isScrubbing = $state(false);
  masterPeak = $state<[number, number]>([0, 0]);
  masterHold = $state<StereoPeakHold>({
    left: 0,
    right: 0,
    holdLeft: 0,
    holdRight: 0,
    clipped: false,
  });
  trackPeaks = $state<[number, number][]>([]);
  trackHolds = $state<StereoPeakHold[]>([]);
  recordingPhase = $state<RecordingPhase>('idle');
  countInRemainingBeats = $state(0);
  inputPeakLeft = $state(0);
  inputPeakRight = $state(0);

  // 防止旧的 60Hz 遥测帧在拖拽定位刚下发时把播放头拉回旧位置。
  private scrubGuardUntil = 0;

  /** 开始拖拽播放头/进度条，阻止在途遥测帧覆盖本地乐观播放头位置。 */
  beginScrub(): void {
    this.isScrubbing = true;
    this.scrubGuardUntil = Date.now() + SEEK_GUARD_MS;
  }

  /** 结束拖拽定位，并保留短暂保护窗口等待最终 transport.seek 回执生效。 */
  endScrub(): void {
    this.isScrubbing = false;
    this.scrubGuardUntil = Date.now() + SEEK_GUARD_MS;
  }

  /** 本地 60fps 乐观更新播放头位置，实现时间线、钢琴窗与进度条零延迟响应。 */
  setPlayhead(tick: number, frame: number): void {
    this.transportTick = Math.max(0, Math.round(Number.isFinite(tick) ? tick : 0));
    this.transportFrame = Math.max(0, Math.round(Number.isFinite(frame) ? frame : 0));
    this.scrubGuardUntil = Date.now() + SEEK_GUARD_MS;
  }

  /** 消费来自后端 60Hz 遥测推送帧。 */
  applyTelemetry(event: TelemetryEvent): void {
    if (!this.isScrubbing && Date.now() >= this.scrubGuardUntil) {
      this.transportFrame = event.transport_frame;
      this.transportTick = event.transport_tick;
      this.isPlaying = event.is_playing;
    }

    const [mL, mR] = event.master_peak;
    this.masterPeak = [sanitizeLevel(mL), sanitizeLevel(mR)];
    this.masterHold = advanceHold(this.masterHold, mL, mR);

    const nextPeaks: [number, number][] = [];
    const nextHolds: StereoPeakHold[] = [];
    for (let i = 0; i < event.track_peaks.length; i += 1) {
      const [tL, tR] = event.track_peaks[i];
      nextPeaks.push([sanitizeLevel(tL), sanitizeLevel(tR)]);
      nextHolds.push(advanceHold(this.trackHolds[i], tL, tR));
    }
    this.trackPeaks = nextPeaks;
    this.trackHolds = nextHolds;

    this.recordingPhase = normalizeRecordingPhase(event.recording_phase);
    this.countInRemainingBeats = Number.isFinite(event.count_in_remaining_beats)
      ? Math.max(0, Math.round(event.count_in_remaining_beats))
      : 0;
    this.inputPeakLeft = sanitizeLevel(event.input_peak_left);
    this.inputPeakRight = sanitizeLevel(event.input_peak_right);
  }

  /** 消费来自后端的走带状态变化事件（播放、停止、定位）。 */
  applyTransport(event: TransportChangedEvent): void {
    this.isPlaying = event.is_playing;
    if (!this.isScrubbing) {
      this.transportFrame = event.frame;
      this.transportTick = event.tick;
    }
  }

  /** 手动清除全部通道的削波锁定指示灯。 */
  clearClipIndicators(): void {
    this.masterHold = { ...this.masterHold, clipped: false };
    this.trackHolds = this.trackHolds.map((item) => ({ ...item, clipped: false }));
  }

  /** 将线性峰值转换为 0..100 的对数表头显示百分比（-60 dB .. +0 dB）。 */
  static meterPercent(linear: number): number {
    return meterPercent(linear);
  }
}

/** 将线性峰值转换为 0..100 的对数表头显示百分比（-60 dB .. +0 dB）。 */
export function meterPercent(linear: number): number {
  if (!Number.isFinite(linear) || linear <= 0.001) return 0;
  const db = 20 * Math.log10(linear);
  const normalized = (db + 60) / 60;
  return Math.max(0, Math.min(1, normalized)) * 100;
}

export const telemetry = new TelemetryStore();
