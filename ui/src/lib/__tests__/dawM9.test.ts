import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import type { AssetDto, ClipDto, ProjectSnapshotDto } from '../bindings';
import { createDemoBootstrap, resetDemoBootstrapState } from '../demoFallback';
import { translate } from '../i18n';
import { daw } from '../stores/daw.svelte';
import { MASTER_BUS_ID } from '../stores/dawHelpers';
import { addMidiExpression } from '../stores/dawM8';
import {
  TRACK_COLOR_PALETTE,
  computeFitToBarsPlan,
  consolidateClips,
  duplicateClip,
  duplicateTrack,
  fitAudioClipToBars,
  reorderTrack,
  resolveTrackColorHex,
  resolveTrackColorSwatch,
  setBusColor,
  setProjectAutoCrossfade,
  setTrackColor,
  toggleClipMute,
  updateClipPlayback,
} from '../stores/dawM9';
import { shortcutHelp } from '../stores/shortcutHelp.svelte';

const BACKEND_COLOR_REGEX = /^[A-Za-z0-9_-]{1,32}$/;

const EXPECTED_PRESET_ORDER = [
  'preset.piano.transparent',
  'preset.synth.basic',
  'preset.synth.fm',
  'preset.synth.lead',
  'preset.synth.pad',
  'preset.drum.kick',
  'preset.drum.kit',
  'preset.synth.pluck',
  'preset.sampler.basic',
  'preset.fx.eq3',
  'preset.fx.compressor',
  'preset.fx.sidechain_compressor',
  'preset.fx.limiter',
  'preset.fx.gate',
  'preset.fx.saturator',
  'preset.fx.bitcrusher',
  'preset.fx.lowpass',
  'preset.fx.delay',
  'preset.fx.reverb',
  'preset.fx.chorus',
  'preset.fx.phaser',
  'preset.fx.gain',
] as const;

beforeEach(() => {
  resetDemoBootstrapState();
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-piano';
  daw.selectedClipId = 'clip-demo-melody';
  daw.selectedBusId = 'bus-reverb-aux';
  daw.deviceTarget = 'track';
  daw.toast = null;
  daw.commandLog = [];
  daw.locale = 'en';
  shortcutHelp.closeModal();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('M9 演示引导快照与 22 项内置透明预设', () => {
  it('包含与 Rust 后端完全同序的 22 项预设（含 5 项 M9 新预设）与默认 M9 DTO 字段', async () => {
    const boot = createDemoBootstrap();
    expect(boot.built_in_presets.map((p) => p.group_id)).toEqual([...EXPECTED_PRESET_ORDER]);
    expect(boot.built_in_presets.slice(0, 9).every((p) => p.category === 'instrument')).toBe(true);
    expect(boot.built_in_presets.slice(9).every((p) => p.category === 'effect')).toBe(true);
    expect(boot.project.groups).toHaveLength(22);
    expect(boot.project.groups.every((g) => g.is_builtin)).toBe(true);

    expect(boot.project.auto_crossfade).toBe(true);
    expect(boot.project.buses[0].color).toBeNull();
    expect(boot.project.tracks.every((t) => t.color === null)).toBe(true);
    for (const track of boot.project.tracks) {
      for (const clip of track.clips) {
        expect(clip.muted).toBe(false);
        expect(clip.loop_enabled).toBe(false);
        expect(clip.loop_length_tick).toBeNull();
      }
    }

    // M9 噪声门同样支持外部侧链输入。
    await daw.addPresetDevice('preset.fx.gate');
    const gateSlot = daw.project?.tracks[0].devices.find((d) => d.group_id === 'preset.fx.gate');
    expect(gateSlot?.has_sidechain_input).toBe(true);
  });
});

describe('TRACK_COLOR_PALETTE 与 resolveTrackColorHex', () => {
  it('全部语义色标均符合后端 validate_optional_color ASCII 校验契约并具备中英双语标签', () => {
    expect(TRACK_COLOR_PALETTE.map((s) => s.id)).toEqual([
      'cobalt', 'teal', 'amber', 'crimson', 'violet', 'emerald', 'rose', 'slate',
    ]);
    for (const swatch of TRACK_COLOR_PALETTE) {
      expect(BACKEND_COLOR_REGEX.test(swatch.id)).toBe(true);
      expect(swatch.id).not.toContain('#');
      expect(swatch.hex).toMatch(/^#[0-9A-F]{6}$/);
      expect(swatch.softBg).toMatch(/^rgba\(/);
      expect(translate('zh-CN', swatch.labelKey).length).toBeGreaterThan(0);
      expect(translate('en', swatch.labelKey).length).toBeGreaterThan(0);
      expect(resolveTrackColorHex(swatch.id)).toBe(swatch.hex);
      expect(resolveTrackColorSwatch(swatch.id)).toEqual(swatch);
    }
  });

  it('兼容大小写与首尾空白，拒绝非法或未注册色标并返回 null', () => {
    expect(resolveTrackColorHex('  Cobalt  ')).toBe('#2563EB');
    expect(resolveTrackColorHex('ROSE')).toBe('#DB2777');
    expect(resolveTrackColorHex(null)).toBeNull();
    expect(resolveTrackColorHex(undefined)).toBeNull();
    expect(resolveTrackColorHex('   ')).toBeNull();
    expect(resolveTrackColorHex('#2563EB')).toBeNull();
    expect(resolveTrackColorHex('unknown-tag')).toBeNull();
  });
});

describe('dawM9 片段静音、循环、复制与并轨命令往返', () => {
  it('updateClipPlayback 与 toggleClipMute 正确写入并绝不同时发送冲突的 loop_length / clear_loop_length', async () => {
    const execSpy = vi.spyOn(dawApi, 'executeCommand');

    await toggleClipMute('trk-demo-piano', 'clip-demo-melody', false);
    expect(daw.project?.tracks[0].clips[0].muted).toBe(true);

    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', {
      muted: false,
      loop_enabled: true,
      loop_length: 1920,
    });
    expect(daw.project?.tracks[0].clips[0]).toMatchObject({
      muted: false,
      loop_enabled: true,
      loop_length_tick: 1920,
    });
    expect(execSpy).toHaveBeenLastCalledWith(
      'clip.update',
      { track_id: 'trk-demo-piano', clip_id: 'clip-demo-melody', muted: false, loop_enabled: true, loop_length: 1920 },
      { gestureId: null },
    );

    // 即使调用方同时传入 clear_loop_length: true 与 loop_length，也只发送 clear_loop_length: true。
    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', {
      loop_length: 960,
      clear_loop_length: true,
    });
    expect(execSpy).toHaveBeenLastCalledWith(
      'clip.update',
      { track_id: 'trk-demo-piano', clip_id: 'clip-demo-melody', clear_loop_length: true },
      { gestureId: null },
    );
    expect(daw.project?.tracks[0].clips[0].loop_length_tick).toBeNull();

    // 传入 loop_length: null 同样安全映射为 clear_loop_length: true。
    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', { loop_length: 3840 });
    expect(daw.project?.tracks[0].clips[0].loop_length_tick).toBe(3840);
    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', { loop_length: null });
    expect(daw.project?.tracks[0].clips[0].loop_length_tick).toBeNull();

    // 演示层直接收到冲突参数时与后端一致地拒绝执行。
    await expect(
      dawApi.executeCommand('clip.update', {
        track_id: 'trk-demo-piano',
        clip_id: 'clip-demo-melody',
        loop_length: 960,
        clear_loop_length: true,
      }),
    ).rejects.toThrow();
  });

  it('duplicateClip 保留循环/静音属性、重生成音符 ID 并自动选中新片段', async () => {
    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', {
      muted: true,
      loop_enabled: true,
      loop_length: 3840,
    });
    const dup = await duplicateClip('trk-demo-piano', 'clip-demo-melody');
    expect(dup).toMatchObject({
      track_id: 'trk-demo-piano',
      source_clip_id: 'clip-demo-melody',
      start: 3840 * 4,
      duration: 3840 * 4,
      name: '主题旋律 A 副本',
    });
    expect(daw.selectedClipId).toBe(dup?.clip_id);

    const tracks = daw.project!.tracks[0];
    const cloned = tracks.clips.find((c) => c.id === dup?.clip_id);
    expect(cloned?.muted).toBe(true);
    expect(cloned?.loop_enabled).toBe(true);
    expect(cloned?.loop_length_tick).toBe(3840);
    expect(cloned?.notes).toHaveLength(tracks.clips[0].notes.length);
    expect(cloned?.notes[0].id).not.toBe(tracks.clips[0].notes[0].id);

    const custom = await duplicateClip('trk-demo-piano', 'clip-demo-melody', {
      targetStart: 3840 * 8,
      name: '旋律 B',
    });
    expect(custom).toMatchObject({ start: 3840 * 8, name: '旋律 B' });
  });

  it('consolidateClips 对循环 MIDI 片段展平音符与 CC、忽略静音片段，并支持音频并轨', async () => {
    // 源片段时长 4 小节（15360），循环周期设为 1 小节（3840），前 1 小节含 4 个音符 + 1 个 CC1。
    await addMidiExpression('trk-demo-piano', 'clip-demo-melody', 480, { type: 'cc', controller: 1 }, 0.6);
    await updateClipPlayback('trk-demo-piano', 'clip-demo-melody', {
      loop_enabled: true,
      loop_length: 3840,
    });
    // 复制一个静音片段放在后面，并轨时应仅计入其时间范围而忽略其内部音符。
    const mutedDup = await duplicateClip('trk-demo-piano', 'clip-demo-melody', { name: '静音尾段' });
    await toggleClipMute('trk-demo-piano', mutedDup!.clip_id, false);

    const midiRes = await consolidateClips(
      'trk-demo-piano',
      ['clip-demo-melody', mutedDup!.clip_id],
      '主旋律并轨',
    );
    expect(midiRes).toMatchObject({
      track_id: 'trk-demo-piano',
      kind: 'midi',
      start: 0,
      duration: 3840 * 8,
      name: '主旋律并轨',
      note_count: 16,
      cc_count: 4,
    });
    expect(midiRes?.replaced_clip_ids).toEqual(['clip-demo-melody', mutedDup!.clip_id]);
    expect(daw.selectedClipId).toBe(midiRes?.clip_id);
    const midiClips = daw.project!.tracks[0].clips;
    expect(midiClips).toHaveLength(1);
    expect(midiClips[0].loop_enabled).toBe(false);
    expect(midiClips[0].muted).toBe(false);

    // 音频并轨：复制音频片段后合并两段，校验生成新模拟素材与精确帧数。
    const audioDup = await duplicateClip('trk-demo-audio', 'clip-demo-drums');
    const audioRes = await consolidateClips(
      'trk-demo-audio',
      ['clip-demo-drums', audioDup!.clip_id],
      '鼓组整段',
    );
    expect(audioRes).toMatchObject({
      track_id: 'trk-demo-audio',
      kind: 'audio',
      start: 0,
      duration: 3840 * 8,
      frames: 48_000 * 16,
      name: '鼓组整段',
    });
    expect(audioRes?.asset_id).toBeTruthy();
    expect(daw.project?.assets.some((a) => a.id === audioRes?.asset_id && a.frames === 48_000 * 16)).toBe(true);
    expect(daw.project?.tracks[1].clips).toHaveLength(1);

    expect(await consolidateClips('trk-demo-audio', [])).toBeNull();
  });
});

describe('dawM9 轨道/总线色标、复制、重排与自动交叉淡变', () => {
  it('setTrackColor / setBusColor 支持写入与清除，拒绝非法 hex 字符与主总线着色', async () => {
    await setTrackColor('trk-demo-piano', 'cobalt');
    expect(daw.project?.tracks[0].color).toBe('cobalt');
    await setTrackColor('trk-demo-piano', null);
    expect(daw.project?.tracks[0].color).toBeNull();

    await setBusColor('bus-reverb-aux', 'violet');
    expect(daw.project?.buses[0].color).toBe('violet');
    await setBusColor('bus-reverb-aux', null);
    expect(daw.project?.buses[0].color).toBeNull();

    // 非法色标（含 #）被拒绝，不会破坏原状态。
    const badTrack = await setTrackColor('trk-demo-piano', '#2563EB');
    expect(badTrack).toBeNull();
    expect(daw.project?.tracks[0].color).toBeNull();

    const badMaster = await setBusColor(MASTER_BUS_ID, 'amber');
    expect(badMaster).toBeNull();
  });

  it('duplicateTrack 与 reorderTrack 正确复制轨道、调整顺序并维护选中态', async () => {
    await setTrackColor('trk-demo-piano', 'emerald');
    const dupWithClips = await duplicateTrack('trk-demo-piano', true, '钢琴 2');
    expect(dupWithClips).toMatchObject({
      source_track_id: 'trk-demo-piano',
      index: 1,
      name: '钢琴 2',
      clip_count: 1,
      device_count: 1,
    });
    expect(daw.selectedTrackId).toBe(dupWithClips?.track_id);
    const copiedTrack = daw.project!.tracks[1];
    expect(copiedTrack.color).toBe('emerald');
    expect(copiedTrack.devices[0].id).not.toBe(daw.project!.tracks[0].devices[0].id);
    expect(copiedTrack.clips[0].id).not.toBe(daw.project!.tracks[0].clips[0].id);

    const dupEmpty = await duplicateTrack('trk-demo-piano', false);
    expect(dupEmpty?.clip_count).toBe(0);
    expect(daw.project?.tracks).toHaveLength(4);

    const reordered = await reorderTrack('trk-demo-audio', 0);
    expect(reordered).toEqual({ track_id: 'trk-demo-audio', from_index: 3, to_index: 0 });
    expect(daw.project?.tracks[0].id).toBe('trk-demo-audio');
  });

  it('setProjectAutoCrossfade 实时切换工程自动交叉淡变开关', async () => {
    expect(daw.project?.auto_crossfade).toBe(true);
    await setProjectAutoCrossfade(false);
    expect(daw.project?.auto_crossfade).toBe(false);
    await setProjectAutoCrossfade(true);
    expect(daw.project?.auto_crossfade).toBe(true);
  });
});

describe('computeFitToBarsPlan 与 fitAudioClipToBars', () => {
  it('按 TempoMap 精确计算 4/4 与 3/4 倍速、跨采样率换算及 [0.25, 4.0] 钳制', async () => {
    const project = createDemoBootstrap().project;
    const audioClip = project.tracks[1].clips[0];
    const asset = project.assets[0]; // 48kHz * 8s = 384,000 frames (4 bars @ 120 BPM)

    expect(computeFitToBarsPlan(project, audioClip, asset, 4)).toEqual({
      duration: 3840 * 4, playback_rate: 1, preserve_pitch: true, clamped: false,
    });
    expect(computeFitToBarsPlan(project, audioClip, asset, 2)).toEqual({
      duration: 3840 * 2, playback_rate: 2, preserve_pitch: true, clamped: false,
    });
    expect(computeFitToBarsPlan(project, audioClip, asset, 8)).toEqual({
      duration: 3840 * 8, playback_rate: 0.5, preserve_pitch: true, clamped: false,
    });

    // 超出上下限时安全钳制至 [0.25, 4.0] 并标记 clamped = true。
    expect(computeFitToBarsPlan(project, audioClip, asset, 0.5)).toEqual({
      duration: 1920, playback_rate: 4, preserve_pitch: true, clamped: true,
    });
    expect(computeFitToBarsPlan(project, audioClip, asset, 32)).toEqual({
      duration: 3840 * 32, playback_rate: 0.25, preserve_pitch: true, clamped: true,
    });

    // 跨采样率（44.1 kHz 素材 8 秒）与非零 source_offset_frames（偏移一半 = 4 秒剩余 -> 2 小节 1.0×）。
    const asset441: AssetDto = { ...asset, sample_rate: 44_100, frames: 44_100 * 8 };
    const offsetClip: ClipDto = { ...audioClip, source_offset_frames: 44_100 * 4 };
    expect(computeFitToBarsPlan(project, offsetClip, asset441, 2)).toEqual({
      duration: 3840 * 2, playback_rate: 1, preserve_pitch: true, clamped: false,
    });

    // 拍号事件切换为 3/4（1 小节 = 2880 ticks = 1.5s = 72,000 frames -> 4 小节 = 6s = 288,000 frames；8s / 6s = 1.3333×）。
    const proj34: ProjectSnapshotDto = {
      ...project,
      time_sig_events: [{ id: 'ts-34', tick: 0, numerator: 3, denominator: 4 }],
    };
    expect(computeFitToBarsPlan(proj34, audioClip, asset, 4)).toEqual({
      duration: 2880 * 4, playback_rate: 1.3333, preserve_pitch: true, clamped: false,
    });

    // MIDI 片段或非法小节数返回 null。
    expect(computeFitToBarsPlan(project, project.tracks[0].clips[0], asset, 4)).toBeNull();
    expect(computeFitToBarsPlan(project, audioClip, asset, 0)).toBeNull();

    // fitAudioClipToBars 端到端写入 clip.update。
    const applied = await fitAudioClipToBars('trk-demo-audio', daw.project!.tracks[1].clips[0], 2);
    expect(applied).toEqual({ duration: 7680, playback_rate: 2, preserve_pitch: true, clamped: false });
    expect(daw.project?.tracks[1].clips[0]).toMatchObject({
      duration_tick: 7680,
      playback_rate: 2,
      preserve_pitch: true,
    });
  });
});

describe('shortcutHelp 状态仓库', () => {
  it('支持 openModal、closeModal 与 toggle 显隐切换', () => {
    expect(shortcutHelp.open).toBe(false);
    shortcutHelp.openModal();
    expect(shortcutHelp.open).toBe(true);
    shortcutHelp.toggle();
    expect(shortcutHelp.open).toBe(false);
    shortcutHelp.toggle();
    expect(shortcutHelp.open).toBe(true);
    shortcutHelp.closeModal();
    expect(shortcutHelp.open).toBe(false);
  });
});
