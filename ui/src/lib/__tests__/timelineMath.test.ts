import { describe, expect, it } from 'vitest';
import type { ClipDto } from '../bindings';
import {
  PPQ,
  dbToGain,
  formatBarBeatTick,
  formatCompactBbt,
  formatDb,
  formatPan,
  formatTimecode,
  frameToTick,
  gainToDb,
  hitTestClip,
  hitTestLoopEdge,
  isPlayheadScrubHit,
  pickMipmapLevel,
  progressRatioToTick,
  snapTick,
  tickToFrame,
  tickToProgressRatio,
  tickToX,
  ticksPerBar,
  visibleTickRange,
  visibleTrackRange,
  xToTick,
} from '../math/timelineMath';

function makeClip(id: string, start: number, duration: number): ClipDto {
  return {
    id,
    name: id,
    kind: 'midi',
    start_tick: start,
    duration_tick: duration,
    muted: false,
    loop_enabled: false,
    loop_length_tick: null,
    notes: [],
    cc_events: [],
    asset_id: null,
    source_offset_frames: null,
    gain: null,
    fade_in_frames: null,
    fade_out_frames: null,
    fade_in_curve: null,
    fade_out_curve: null,
    reversed: false,
    playback_rate: 1,
    pitch_semitones: 0,
    preserve_pitch: false,
  };
}

describe('timelineMath', () => {
  it('tick 与像素坐标往返精确一致且防御负数', () => {
    const pxPerTick = 0.1;
    const scrollX = 120;
    const x = tickToX(3840, pxPerTick, scrollX);
    expect(x).toBeCloseTo(264, 6);
    expect(xToTick(x, pxPerTick, scrollX)).toBe(3840);
    expect(xToTick(-500, pxPerTick, 0)).toBe(0);
  });

  it('按不同拍号准确格式化 小节:拍:刻 与时间码', () => {
    expect(ticksPerBar(4, 4)).toBe(3840);
    expect(ticksPerBar(3, 4)).toBe(2880);
    expect(ticksPerBar(6, 8)).toBe(2880);

    expect(formatBarBeatTick(0, 4, 4)).toBe('001:1:000');
    expect(formatBarBeatTick(3840 + 960 + 240, 4, 4)).toBe('002:2:240');
    expect(formatBarBeatTick(2880, 3, 4)).toBe('002:1:000');
    expect(formatTimecode(48_000 * 65 + 24_000, 48_000)).toBe('01:05.500');
  });

  it('音乐刻与音频帧在 120 BPM / 48 kHz 下精确往返', () => {
    const frame = tickToFrame(PPQ, 120, 48_000);
    expect(frame).toBe(24_000);
    expect(frameToTick(frame, 120, 48_000)).toBe(PPQ);
  });

  it('视口裁剪区间正确覆盖可见刻与轨道索引', () => {
    const range = visibleTickRange(200, 500, 0.1, 0);
    expect(range.startTick).toBe(2000);
    expect(range.endTick).toBe(7000);

    const tracks = visibleTrackRange(80, 200, 76, 10);
    expect(tracks.startIndex).toBe(1);
    expect(tracks.endIndex).toBe(4);
    expect(visibleTrackRange(0, 200, 76, 0)).toEqual({ startIndex: 0, endIndex: 0 });
  });

  it('网格吸附支持固定档位与自由模式', () => {
    expect(snapTick(470, 480)).toBe(480);
    expect(snapTick(239, 480)).toBe(0);
    expect(snapTick(513.4, 0)).toBe(513);
  });

  it('片段命中测试区分主体拖拽与右边缘缩放热区', () => {
    const clips = [makeClip('c1', 0, 1000), makeClip('c2', 2000, 1000)];
    // c1 像素范围 [0, 100]，右边缘 8px 为 [92, 100]
    expect(hitTestClip(clips, 40, 0.1, 0)?.region).toBe('body');
    expect(hitTestClip(clips, 40, 0.1, 0)?.clip.id).toBe('c1');
    expect(hitTestClip(clips, 96, 0.1, 0)?.region).toBe('resize-right');
    expect(hitTestClip(clips, 150, 0.1, 0)).toBeNull();
    expect(hitTestClip(clips, 250, 0.1, 0)?.clip.id).toBe('c2');
  });

  it('按每像素帧数选择最优波形 Mipmap 层级 [64, 256, 1024, 4096]', () => {
    expect(pickMipmapLevel(12)).toBe(0);
    expect(pickMipmapLevel(64)).toBe(0);
    expect(pickMipmapLevel(300)).toBe(1);
    expect(pickMipmapLevel(1500)).toBe(2);
    expect(pickMipmapLevel(9000)).toBe(3);
  });

  it('增益 dB 与立体声声像格式化准确无 NaN', () => {
    expect(gainToDb(1)).toBeCloseTo(0, 5);
    expect(dbToGain(0)).toBeCloseTo(1, 5);
    expect(dbToGain(-120)).toBe(0);
    expect(formatDb(1)).toBe('0.0 dB');
    expect(formatDb(0)).toBe('-∞ dB');
    expect(formatPan(0)).toBe('C');
    expect(formatPan(-0.5)).toBe('L50');
    expect(formatPan(1)).toBe('R100');
  });

  it('紧凑走带格式、循环手柄命中与播放头擦洗判定准确', () => {
    expect(formatCompactBbt(0, 4, 4)).toBe('001:01.000');
    expect(formatCompactBbt(3840 + 960 * 2 + 120, 4, 4)).toBe('002:03.120');

    // 循环范围 [1000, 3000]，pxPerTick = 0.1 -> X 坐标 100px 与 300px
    expect(
      hitTestLoopEdge({
        pointerX: 103,
        pointerY: 12,
        rulerHeight: 26,
        loopEnabled: true,
        loopStartTick: 1000,
        loopEndTick: 3000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBe('loop-start');
    expect(
      hitTestLoopEdge({
        pointerX: 296,
        pointerY: 12,
        rulerHeight: 26,
        loopEnabled: true,
        loopStartTick: 1000,
        loopEndTick: 3000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBe('loop-end');
    expect(
      hitTestLoopEdge({
        pointerX: 100,
        pointerY: 12,
        rulerHeight: 26,
        loopEnabled: false,
        loopStartTick: 1000,
        loopEndTick: 3000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBeNull();

    // 标尺内任意 X 或标尺下方播放头竖线 8px 内均可触发擦洗
    expect(
      isPlayheadScrubHit({
        pointerX: 220,
        pointerY: 14,
        rulerHeight: 26,
        playheadTick: 1000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBe(true);
    expect(
      isPlayheadScrubHit({
        pointerX: 105,
        pointerY: 40,
        rulerHeight: 26,
        playheadTick: 1000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBe(true);
    expect(
      isPlayheadScrubHit({
        pointerX: 220,
        pointerY: 40,
        rulerHeight: 26,
        playheadTick: 1000,
        pxPerTick: 0.1,
        scrollX: 0,
      }),
    ).toBe(false);

    // 进度条比例 <-> 音乐刻往返与越界钳制
    expect(progressRatioToTick(0.5, 3840 * 4)).toBe(3840 * 2);
    expect(progressRatioToTick(-0.5, 3840)).toBe(0);
    expect(progressRatioToTick(1.8, 3840)).toBe(3840);
    expect(tickToProgressRatio(1920, 3840)).toBeCloseTo(0.5, 6);
    expect(tickToProgressRatio(9999, 3840)).toBe(1);
  });
});
