import { beforeEach, describe, expect, it } from 'vitest';
import type { TelemetryEvent } from '../bindings';
import {
  SILENCE_LUFS,
  SPECTRUM_BANDS,
  formatLufs,
  telemetry,
} from '../stores/telemetry.svelte';

function makeTelemetryEvent(patch: Partial<TelemetryEvent> = {}): TelemetryEvent {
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
  telemetry.resetLoudnessLocal();
  telemetry.stereoCorrelation = 0;
});

describe('formatLufs', () => {
  it('formats silence and non-finite values as -∞ and valid readings to 1 decimal place', () => {
    expect(formatLufs(-120)).toBe('-∞');
    expect(formatLufs(-99)).toBe('-∞');
    expect(formatLufs(Number.NaN)).toBe('-∞');
    expect(formatLufs(Number.NEGATIVE_INFINITY)).toBe('-∞');
    expect(formatLufs(-14.23)).toBe('-14.2');
    expect(formatLufs(-9.06)).toBe('-9.1');
    expect(formatLufs(0)).toBe('0.0');
  });
});

describe('telemetry LUFS, correlation & 24-band spectrum', () => {
  it('updates LUFS, stereo correlation and 24-band spectrum with sanitization', () => {
    const bands = Array.from({ length: SPECTRUM_BANDS }, (_, i) => i / (SPECTRUM_BANDS - 1));
    telemetry.applyTelemetry(
      makeTelemetryEvent({
        lufs_momentary: -12.4,
        lufs_short_term: -13.8,
        lufs_integrated: -14.1,
        stereo_correlation: 0.72,
        spectrum_bands: bands,
      }),
    );

    expect(telemetry.lufsMomentary).toBeCloseTo(-12.4);
    expect(telemetry.lufsShortTerm).toBeCloseTo(-13.8);
    expect(telemetry.lufsIntegrated).toBeCloseTo(-14.1);
    expect(telemetry.stereoCorrelation).toBeCloseTo(0.72);
    expect(telemetry.spectrumBands).toHaveLength(SPECTRUM_BANDS);
    expect(telemetry.spectrumHolds).toHaveLength(SPECTRUM_BANDS);
    expect(telemetry.spectrumBands[0]).toBe(0);
    expect(telemetry.spectrumBands[SPECTRUM_BANDS - 1]).toBe(1);
    expect(telemetry.spectrumHolds[SPECTRUM_BANDS - 1]).toBe(1);

    // Out-of-range and non-finite inputs are safely clamped or zeroed.
    telemetry.applyTelemetry(
      makeTelemetryEvent({
        lufs_momentary: Number.NaN,
        lufs_short_term: -200,
        lufs_integrated: 25,
        stereo_correlation: -1.8,
        spectrum_bands: [1.5, -0.3, Number.NaN],
      }),
    );
    expect(telemetry.lufsMomentary).toBe(SILENCE_LUFS);
    expect(telemetry.lufsShortTerm).toBe(SILENCE_LUFS);
    expect(telemetry.lufsIntegrated).toBe(12);
    expect(telemetry.stereoCorrelation).toBe(-1);
    expect(telemetry.spectrumBands[0]).toBe(1);
    expect(telemetry.spectrumBands[1]).toBe(0);
    expect(telemetry.spectrumBands[2]).toBe(0);
    expect(telemetry.spectrumBands).toHaveLength(SPECTRUM_BANDS);
  });

  it('tracks spectrum peak-hold decay and snaps tiny residuals to zero', () => {
    const spike = Array.from({ length: SPECTRUM_BANDS }, () => 0);
    spike[0] = 0.8;
    spike[1] = 0.004;
    telemetry.applyTelemetry(makeTelemetryEvent({ spectrum_bands: spike }));
    expect(telemetry.spectrumHolds[0]).toBeCloseTo(0.8);
    expect(telemetry.spectrumHolds[1]).toBeCloseTo(0.004);

    const dropped = Array.from({ length: SPECTRUM_BANDS }, () => 0);
    dropped[0] = 0.2;
    telemetry.applyTelemetry(makeTelemetryEvent({ spectrum_bands: dropped }));
    expect(telemetry.spectrumBands[0]).toBeCloseTo(0.2);
    expect(telemetry.spectrumHolds[0]).toBeCloseTo(0.8 * 0.94, 5);
    // 0.004 * 0.94 = 0.00376 < 0.004 -> snapped cleanly to 0
    expect(telemetry.spectrumHolds[1]).toBe(0);
  });

  it('resets LUFS readings and spectrum bands/holds via resetLoudnessLocal', () => {
    const active = Array.from({ length: SPECTRUM_BANDS }, () => 0.65);
    telemetry.applyTelemetry(
      makeTelemetryEvent({
        lufs_momentary: -11.2,
        lufs_short_term: -12.5,
        lufs_integrated: -13.9,
        spectrum_bands: active,
      }),
    );

    telemetry.resetLoudnessLocal();
    expect(telemetry.lufsMomentary).toBe(SILENCE_LUFS);
    expect(telemetry.lufsShortTerm).toBe(SILENCE_LUFS);
    expect(telemetry.lufsIntegrated).toBe(SILENCE_LUFS);
    expect(telemetry.spectrumBands).toHaveLength(SPECTRUM_BANDS);
    expect(telemetry.spectrumHolds).toHaveLength(SPECTRUM_BANDS);
    expect(telemetry.spectrumBands.every((v) => v === 0)).toBe(true);
    expect(telemetry.spectrumHolds.every((v) => v === 0)).toBe(true);
  });
});
