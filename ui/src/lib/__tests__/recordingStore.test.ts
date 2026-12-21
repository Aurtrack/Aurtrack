import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import type { RecordingStatusDto, TelemetryEvent } from '../bindings';
import { createDefaultRecordingStatus, createDemoBootstrap } from '../demoFallback';
import { daw } from '../stores/daw.svelte';
import { recording } from '../stores/recording.svelte';
import { telemetry } from '../stores/telemetry.svelte';

function makeStatus(patch: Partial<RecordingStatusDto> = {}): RecordingStatusDto {
  return { ...createDefaultRecordingStatus(), ...patch };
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
    lufs_momentary: -120,
    lufs_short_term: -120,
    lufs_integrated: -120,
    stereo_correlation: 0,
    spectrum_bands: Array.from({ length: 24 }, () => 0),
    ...patch,
  };
}

beforeEach(() => {
  recording.status = createDefaultRecordingStatus();
  recording.countInBars = 0;
  recording.inputDevices = [];
  recording.midiInputs = [];
  recording.deviceError = null;
  recording.midiError = null;
  recording.devicesLoaded = false;
  recording.busy = false;
  telemetry.recordingPhase = 'idle';
  telemetry.countInRemainingBeats = 0;
  telemetry.inputPeakLeft = 0;
  telemetry.inputPeakRight = 0;
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-piano';
  daw.toast = null;
  daw.locale = 'en';
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('recording IPC preview fallbacks', () => {
  it('supports all 6 recording API wrappers without Tauri runtime', async () => {
    const inputs = await dawApi.listAudioInputDevices();
    expect(inputs.length).toBeGreaterThan(0);
    expect(await dawApi.listMidiInputs()).toEqual([]);

    const s1 = await dawApi.selectAudioInputDevice('USB Mic');
    expect(s1.selected_input_device).toBe('USB Mic');
    const s2 = await dawApi.selectMidiInput('Keystation 49');
    expect(s2.selected_midi_port).toBe('Keystation 49');
    const s3 = await dawApi.setArmedTrack('trk-demo-piano');
    expect(s3.armed_track_id).toBe('trk-demo-piano');
    expect(await dawApi.getRecordingStatus()).toEqual(s3);

    await dawApi.selectAudioInputDevice(null);
    await dawApi.selectMidiInput(null);
    await dawApi.setArmedTrack(null);
  });
});

describe('telemetry recording fields', () => {
  it('updates recording phase, count-in beats and sanitized input peaks directly', () => {
    telemetry.applyTelemetry(
      makeTelemetry({
        recording_phase: 'counting_in',
        count_in_remaining_beats: 3,
        input_peak_left: 0.62,
        input_peak_right: 1.5,
      }),
    );
    expect(telemetry.recordingPhase).toBe('counting_in');
    expect(telemetry.countInRemainingBeats).toBe(3);
    expect(telemetry.inputPeakLeft).toBeCloseTo(0.62);
    expect(telemetry.inputPeakRight).toBeCloseTo(1.5);

    telemetry.applyTelemetry(
      makeTelemetry({
        recording_phase: 'unknown_phase',
        count_in_remaining_beats: -2,
        input_peak_left: Number.NaN,
        input_peak_right: -0.5,
      }),
    );
    expect(telemetry.recordingPhase).toBe('idle');
    expect(telemetry.countInRemainingBeats).toBe(0);
    expect(telemetry.inputPeakLeft).toBe(0);
    expect(telemetry.inputPeakRight).toBe(0);
  });
});

describe('RecordingStore', () => {
  it('isolates MIDI backend failure while keeping audio input devices', async () => {
    vi.spyOn(dawApi, 'listAudioInputDevices').mockResolvedValue([
      { name: 'Mic A', is_default: true, default_sample_rate: 48_000, default_channels: 1 },
    ]);
    vi.spyOn(dawApi, 'listMidiInputs').mockRejectedValue(new Error('MIDI unavailable'));

    await recording.refreshDevices();
    expect(recording.inputDevices).toHaveLength(1);
    expect(recording.deviceError).toBeNull();
    expect(recording.midiInputs).toEqual([]);
    expect(recording.midiError).toBe('MIDI unavailable');
    expect(recording.devicesLoaded).toBe(true);
  });

  it('toggles armed track on and off', async () => {
    const spy = vi.spyOn(dawApi, 'setArmedTrack').mockImplementation(async (id) =>
      makeStatus({ armed_track_id: id }),
    );
    await recording.toggleArmTrack('trk-demo-audio');
    expect(spy).toHaveBeenLastCalledWith('trk-demo-audio');
    expect(recording.status.armed_track_id).toBe('trk-demo-audio');

    await recording.toggleArmTrack('trk-demo-audio');
    expect(spy).toHaveBeenLastCalledWith(null);
    expect(recording.status.armed_track_id).toBeNull();
  });

  it('prompts when toggling record with no armed or selected track', async () => {
    daw.selectedTrackId = null;
    const cmdSpy = vi.spyOn(daw, 'runCommand');
    await recording.toggleRecord();
    expect(cmdSpy).not.toHaveBeenCalled();
    expect(daw.toast?.text).toContain('track');
  });

  it('starts and stops recording, updating status and showing saved toast', async () => {
    recording.status = makeStatus({
      armed_track_id: 'trk-demo-audio',
      selected_input_device: 'Mic A',
    });
    recording.setCountInBars(2);

    const started = makeStatus({
      phase: 'counting_in',
      track_id: 'trk-demo-audio',
      armed_track_id: 'trk-demo-audio',
      count_in_remaining_beats: 8,
    });
    const cmdSpy = vi
      .spyOn(daw, 'runCommand')
      .mockResolvedValueOnce(started as unknown as Record<string, unknown>)
      .mockResolvedValueOnce({
        recorded: true,
        track_id: 'trk-demo-audio',
        clip_id: 'clip-1',
        asset_id: 'asset-1',
        note_count: 0,
        frames: 48_000,
        dropped_frames: 0,
      });
    const statusSpy = vi
      .spyOn(dawApi, 'getRecordingStatus')
      .mockResolvedValueOnce(started)
      .mockResolvedValueOnce(makeStatus({ armed_track_id: 'trk-demo-audio' }));

    await recording.toggleRecord();
    expect(cmdSpy).toHaveBeenNthCalledWith(
      1,
      'record.start',
      { track_id: 'trk-demo-audio', count_in_bars: 2, input_device: 'Mic A' },
      { skipRefresh: true },
    );
    expect(recording.phase).toBe('counting_in');

    await recording.toggleRecord();
    expect(cmdSpy).toHaveBeenNthCalledWith(2, 'record.stop', {});
    expect(recording.phase).toBe('idle');
    expect(daw.toast?.kind).toBe('success');
    expect(statusSpy).toHaveBeenCalledTimes(2);
  });

  it('sets metronome with clamped gain and resets immediately on telemetry idle', async () => {
    const cmdSpy = vi
      .spyOn(daw, 'runCommand')
      .mockResolvedValue({ enabled: true, gain: 1 });
    const statusSpy = vi
      .spyOn(dawApi, 'getRecordingStatus')
      .mockResolvedValue(makeStatus({ metronome_enabled: true, metronome_gain: 1 }));

    await recording.setMetronome(true, 1.8);
    expect(cmdSpy).toHaveBeenCalledWith(
      'transport.metronome_set',
      { enabled: true, gain: 1 },
      { skipRefresh: true, skipLog: false },
    );
    expect(recording.status.metronome_enabled).toBe(true);

    recording.status = makeStatus({ phase: 'recording', track_id: 'trk-demo-piano' });
    recording.handleTelemetryIdle();
    expect(recording.status.phase).toBe('idle');
    expect(statusSpy).toHaveBeenCalled();
  });
});
