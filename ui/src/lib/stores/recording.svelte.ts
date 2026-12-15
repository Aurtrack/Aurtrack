// 实时录音、节拍器、预备拍、轨道预备与音频/MIDI 输入设备状态仓库（Svelte 5 Runes）。

import { dawApi } from '../api';
import type { InputDeviceDto, MidiInputPortDto, RecordingStatusDto } from '../bindings';
import { createDefaultRecordingStatus } from '../demoFallback';
import { daw } from './daw.svelte';
import { normalizeRecordingPhase, telemetry, type RecordingPhase } from './telemetry.svelte';

export type CountInBars = 0 | 1 | 2;

interface RecordStopResultDto {
  recorded: boolean;
  track_id: string | null;
  clip_id: string | null;
  asset_id: string | null;
  note_count: number;
  frames: number;
  dropped_frames: number;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

class RecordingStore {
  status = $state<RecordingStatusDto>(createDefaultRecordingStatus());
  countInBars = $state<CountInBars>(0);
  inputDevices = $state<InputDeviceDto[]>([]);
  midiInputs = $state<MidiInputPortDto[]>([]);
  deviceError = $state<string | null>(null);
  midiError = $state<string | null>(null);
  devicesLoaded = $state(false);
  busy = $state(false);

  // 单调序号用于丢弃滞后返回的 getRecordingStatus 响应，避免覆盖较新快照。
  private statusSeq = 0;

  /** 综合 60Hz 遥测与最近一次状态快照的有效录音阶段。 */
  get phase(): RecordingPhase {
    if (telemetry.recordingPhase !== 'idle') {
      return telemetry.recordingPhase;
    }
    return normalizeRecordingPhase(this.status.phase);
  }

  /** 是否正处于预备拍倒计时或正式录音中。 */
  get isActive(): boolean {
    return this.phase !== 'idle';
  }

  /** 当前预备拍剩余拍数（优先取高频遥测值）。 */
  get countInBeats(): number {
    if (telemetry.recordingPhase === 'counting_in') {
      return telemetry.countInRemainingBeats;
    }
    return this.status.count_in_remaining_beats;
  }

  setCountInBars(bars: number): void {
    this.countInBars = bars === 1 || bars === 2 ? bars : 0;
  }

  private applyStatus(next: RecordingStatusDto): void {
    this.statusSeq += 1;
    this.status = next;
  }

  /** 拉取后端最新录音状态机、节拍器、输入选择与预备轨快照。 */
  async refreshStatus(): Promise<void> {
    const seq = ++this.statusSeq;
    try {
      const next = await dawApi.getRecordingStatus();
      if (seq === this.statusSeq) {
        this.status = next;
      }
    } catch {
      // 后台状态同步失败不弹窗刷屏，保留最近一次有效快照。
    }
  }

  /** 并行枚举本机音频输入设备与外部 MIDI 端口；MIDI 后端不可用时不影响音频列表。 */
  async refreshDevices(): Promise<void> {
    const [audioRes, midiRes] = await Promise.allSettled([
      dawApi.listAudioInputDevices(),
      dawApi.listMidiInputs(),
    ]);
    if (audioRes.status === 'fulfilled') {
      this.inputDevices = audioRes.value;
      this.deviceError = null;
    } else {
      this.deviceError = errorMessage(audioRes.reason);
    }
    if (midiRes.status === 'fulfilled') {
      this.midiInputs = midiRes.value;
      this.midiError = null;
    } else {
      this.midiInputs = [];
      this.midiError = errorMessage(midiRes.reason);
    }
    this.devicesLoaded = true;
  }

  async selectInputDevice(name: string | null): Promise<void> {
    try {
      const next = await dawApi.selectAudioInputDevice(name);
      this.applyStatus(next);
      this.deviceError = null;
      daw.pushCommandLog('recording.select_input', true, name ?? 'default');
    } catch (error) {
      const msg = errorMessage(error);
      this.deviceError = msg;
      daw.pushCommandLog('recording.select_input', false, msg);
      daw.showToast(msg, 'error');
    }
  }

  async selectMidiPort(name: string | null): Promise<void> {
    try {
      const next = await dawApi.selectMidiInput(name);
      this.applyStatus(next);
      this.midiError = null;
      daw.pushCommandLog('recording.select_midi', true, name ?? 'none');
    } catch (error) {
      const msg = errorMessage(error);
      this.midiError = msg;
      daw.pushCommandLog('recording.select_midi', false, msg);
      daw.showToast(msg, 'error');
    }
  }

  async toggleArmTrack(trackId: string): Promise<void> {
    const target = this.status.armed_track_id === trackId ? null : trackId;
    try {
      const next = await dawApi.setArmedTrack(target);
      this.applyStatus(next);
      daw.pushCommandLog('recording.arm_track', true, target ?? 'none');
    } catch (error) {
      const msg = errorMessage(error);
      daw.pushCommandLog('recording.arm_track', false, msg);
      daw.showToast(msg, 'error');
    }
  }

  async setMetronome(enabled: boolean, gain?: number, skipLog = false): Promise<void> {
    const clampedGain =
      gain !== undefined && Number.isFinite(gain) ? Math.max(0, Math.min(1, gain)) : undefined;
    const res = await daw.runCommand<{ enabled: boolean; gain: number }>(
      'transport.metronome_set',
      { enabled, gain: clampedGain },
      { skipRefresh: true, skipLog },
    );
    if (res) {
      this.applyStatus({
        ...this.status,
        metronome_enabled: res.enabled,
        metronome_gain: res.gain,
      });
    }
    await this.refreshStatus();
  }

  private resolveTargetTrackId(): string | null {
    const armed = this.status.armed_track_id;
    if (armed) {
      const tracks = daw.project?.tracks;
      if (!tracks || tracks.some((track) => track.id === armed)) {
        return armed;
      }
    }
    return daw.selectedTrackId;
  }

  async toggleRecord(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      if (telemetry.recordingPhase !== 'idle' || this.status.phase !== 'idle') {
        const res = await daw.runCommand<RecordStopResultDto>('record.stop', {});
        if (res?.recorded) {
          const text =
            res.note_count > 0
              ? daw.t('recording.toastMidiSaved', { count: res.note_count })
              : daw.t('recording.toastAudioSaved');
          daw.showToast(text, 'success');
        }
        await this.refreshStatus();
        if (normalizeRecordingPhase(this.status.phase) === 'idle') {
          telemetry.recordingPhase = 'idle';
          telemetry.countInRemainingBeats = 0;
        }
        return;
      }

      const trackId = this.resolveTargetTrackId();
      if (!trackId) {
        daw.showToast(daw.t('recording.noTrack'), 'info');
        return;
      }

      const started = await daw.runCommand<RecordingStatusDto>(
        'record.start',
        {
          track_id: trackId,
          count_in_bars: this.countInBars,
          input_device: this.status.selected_input_device ?? undefined,
        },
        { skipRefresh: true },
      );
      if (started) {
        this.applyStatus(started);
      }
      await this.refreshStatus();
    } finally {
      this.busy = false;
    }
  }

  /** 当高频遥测从录音/预备拍切回空闲时立即同步按钮状态并回拉快照。 */
  handleTelemetryIdle(): void {
    if (normalizeRecordingPhase(this.status.phase) !== 'idle') {
      this.applyStatus({
        ...this.status,
        phase: 'idle',
        track_id: null,
        count_in_remaining_beats: 0,
        elapsed_frames: 0,
        input_peak_left: 0,
        input_peak_right: 0,
      });
    }
    void this.refreshStatus();
  }
}

export const recording = new RecordingStore();
