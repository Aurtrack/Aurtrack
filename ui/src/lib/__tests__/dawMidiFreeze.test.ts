import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import { hitTestFadeHandle } from '../canvas/drawTimelineClips';
import { createDemoBootstrap } from '../demoFallback';
import { daw } from '../stores/daw.svelte';
import {
  evaluateFadeCurve,
  exportMidiFile,
  importMidiFile,
  msToProjectFrames,
  normalizeFadeCurve,
  projectFramesToMs,
  toggleTrackFreeze,
  updateClipFades,
} from '../stores/dawMidiFreeze';
import { recording } from '../stores/recording.svelte';

beforeEach(() => {
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-piano';
  daw.selectedClipId = 'clip-demo-melody';
  daw.toast = null;
  daw.locale = 'en';
  recording.status.armed_track_id = null;
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('fade curve & unit conversion', () => {
  it('matches Rust FadeCurve::evaluate and clamps boundaries', () => {
    expect(normalizeFadeCurve('equal_power')).toBe('equal_power');
    expect(normalizeFadeCurve('unknown')).toBe('linear');
    expect(evaluateFadeCurve('linear', -0.2)).toBe(0);
    expect(evaluateFadeCurve('linear', Number.NaN)).toBe(0);
    expect(evaluateFadeCurve('linear', 1.5)).toBe(1);
    expect(evaluateFadeCurve('linear', 0.25)).toBeCloseTo(0.25, 6);
    expect(evaluateFadeCurve('equal_power', 0.5)).toBeCloseTo(Math.SQRT1_2, 6);
    expect(evaluateFadeCurve('exponential', 0.5)).toBeCloseTo(0.25, 6);
    expect(evaluateFadeCurve('logarithmic', 0.5)).toBeCloseTo(0.75, 6);
  });

  it('converts milliseconds and project-rate frames cleanly', () => {
    expect(msToProjectFrames(250, 48_000)).toBe(12_000);
    expect(msToProjectFrames(-10, 48_000)).toBe(0);
    expect(projectFramesToMs(12_000, 48_000)).toBe(250);
    expect(projectFramesToMs(-5, 48_000)).toBe(0);
  });

  it('hit-tests 8x8 audio clip fade handles and ignores MIDI clips', () => {
    const project = createDemoBootstrap().project;
    const midiClips = project.tracks[0].clips;
    const audioClips = project.tracks[1].clips;
    // duration = 15360 ticks -> at 0.05 px/tick width = 768px, clip rect y = 10 + 3 = 13.
    expect(hitTestFadeHandle(midiClips, project, 2, 15, 10, 60, 0.05, 0)).toBeNull();
    expect(hitTestFadeHandle(audioClips, project, 2, 15, 10, 60, 0.05, 0)?.edge).toBe('fade-in');
    expect(hitTestFadeHandle(audioClips, project, 766, 15, 10, 60, 0.05, 0)?.edge).toBe('fade-out');
    expect(hitTestFadeHandle(audioClips, project, 766, 30, 10, 60, 0.05, 0)).toBeNull();
  });
});

describe('MIDI & track freeze helpers', () => {
  it('returns null for pickMidiFile in browser preview mode', async () => {
    expect(await dawApi.pickMidiFile(false)).toBeNull();
    expect(await dawApi.pickMidiFile(true, 'song.mid')).toBeNull();
  });

  it('imports and exports MIDI files with summary toasts', async () => {
    vi.spyOn(dawApi, 'pickMidiFile').mockResolvedValueOnce('C:/tmp/in.mid');
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValueOnce({
      imported_tracks: ['trk-1', 'trk-2'],
      total_notes: 42,
    });
    expect(await importMidiFile()).toBe(true);
    expect(cmdSpy).toHaveBeenCalledWith('midi.import', { path: 'C:/tmp/in.mid', apply_tempo: true });
    expect(daw.toast?.kind).toBe('success');
    expect(daw.toast?.text).toContain('2');
    expect(daw.toast?.text).toContain('42');

    vi.spyOn(dawApi, 'pickMidiFile').mockResolvedValueOnce('C:/tmp/out.mid');
    cmdSpy.mockResolvedValueOnce({ output_path: 'C:/tmp/out.mid', track_count: 1, total_notes: 7 });
    expect(await exportMidiFile()).toBe(true);
    expect(cmdSpy).toHaveBeenLastCalledWith('midi.export', { output_path: 'C:/tmp/out.mid' });
    expect(daw.toast?.kind).toBe('success');
  });

  it('freezes and unfreezes tracks and refreshes recording status if armed', async () => {
    recording.status.armed_track_id = 'trk-demo-piano';
    const refreshSpy = vi.spyOn(recording, 'refreshStatus').mockResolvedValue();
    const toastSpy = vi.spyOn(daw, 'showToast');
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValueOnce({ track_id: 'trk-demo-piano' });

    expect(await toggleTrackFreeze('trk-demo-piano', false)).toBe(true);
    expect(toastSpy).toHaveBeenNthCalledWith(1, 'Freezing track…', 'info');
    expect(cmdSpy).toHaveBeenCalledWith('track.freeze', {
      track_id: 'trk-demo-piano',
      tail_seconds: 2.0,
    });
    expect(refreshSpy).toHaveBeenCalled();
    expect(daw.toast?.kind).toBe('success');

    cmdSpy.mockResolvedValueOnce({ track_id: 'trk-demo-piano', unfrozen: true });
    expect(await toggleTrackFreeze('trk-demo-piano', true)).toBe(true);
    expect(cmdSpy).toHaveBeenLastCalledWith('track.unfreeze', { track_id: 'trk-demo-piano' });
  });

  it('resolves owning track_id and sends integer fade frames on updateClipFades', async () => {
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValue({ ok: true });
    await updateClipFades('clip-demo-drums', {
      fade_in_frames: 1200.6,
      fade_out_frames: -5,
      fade_in_curve: 'equal_power',
    });
    expect(cmdSpy).toHaveBeenCalledWith(
      'clip.update',
      {
        track_id: 'trk-demo-audio',
        clip_id: 'clip-demo-drums',
        fade_in_frames: 1201,
        fade_out_frames: 0,
        fade_in_curve: 'equal_power',
      },
      undefined,
    );
  });
});
