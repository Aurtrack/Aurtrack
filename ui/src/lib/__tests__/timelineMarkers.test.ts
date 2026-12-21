import { describe, expect, it } from 'vitest';
import type { MarkerDto } from '../bindings';
import {
  hitTestMarkerFlag,
  markerAccentColor,
  markerFlagWidth,
} from '../canvas/drawTimelineMarkers';

function makeMarker(id: string, name: string, tick: number, color: string | null = 'accent'): MarkerDto {
  return { id, name, tick, color };
}

describe('drawTimelineMarkers', () => {
  it('将语义色标签映射为蓝图十六进制色并对空值或未知标签回退至主钴蓝', () => {
    expect(markerAccentColor('accent')).toBe('#2f5fd0');
    expect(markerAccentColor('teal')).toBe('#0f766e');
    expect(markerAccentColor('amber')).toBe('#b45309');
    expect(markerAccentColor('rose')).toBe('#be185d');
    expect(markerAccentColor('violet')).toBe('#7c3aed');

    expect(markerAccentColor(null)).toBe('#2f5fd0');
    expect(markerAccentColor(undefined)).toBe('#2f5fd0');
    expect(markerAccentColor('')).toBe('#2f5fd0');
    expect(markerAccentColor('unknown-tag')).toBe('#2f5fd0');
  });

  it('旗标宽度估算在短文本与超长文本下合理钳制且兼容中文字符', () => {
    expect(markerFlagWidth('A')).toBe(28);
    expect(markerFlagWidth('Very Long Section Marker Label Exceeding Cap')).toBe(112);
    expect(markerFlagWidth('副歌 2')).toBeGreaterThan(markerFlagWidth('AB 2'));
  });

  it('命中测试在旗标矩形内命中、在标尺下方与空白处未命中', () => {
    const markers = [
      makeMarker('m1', 'Intro', 0, 'accent'),
      makeMarker('m2', 'Chorus', 3840, 'teal'),
    ];
    const rulerH = 26;
    const pxPerTick = 0.05; // m1 at x=0, m2 at x=192
    const introW = markerFlagWidth('Intro');

    expect(hitTestMarkerFlag(markers, 0, 8, rulerH, pxPerTick, 0)?.id).toBe('m1');
    expect(hitTestMarkerFlag(markers, introW, 14, rulerH, pxPerTick, 0)?.id).toBe('m1');
    expect(hitTestMarkerFlag(markers, introW + 2, 8, rulerH, pxPerTick, 0)).toBeNull();
    expect(hitTestMarkerFlag(markers, 200, 10, rulerH, pxPerTick, 0)?.id).toBe('m2');

    // 标尺下半区及标尺外均不应命中旗标
    expect(hitTestMarkerFlag(markers, 10, 20, rulerH, pxPerTick, 0)).toBeNull();
    expect(hitTestMarkerFlag(markers, 10, 30, rulerH, pxPerTick, 0)).toBeNull();
    expect(hitTestMarkerFlag(markers, 10, -1, rulerH, pxPerTick, 0)).toBeNull();
  });

  it('正确响应水平滚动 scrollX 与缩放倍率 pxPerTick', () => {
    const markers = [makeMarker('m1', 'Bridge', 3840, 'amber')];
    const rulerH = 26;

    // 3840 * 0.05 - 100 = 92
    expect(hitTestMarkerFlag(markers, 91, 8, rulerH, 0.05, 100)).toBeNull();
    expect(hitTestMarkerFlag(markers, 92, 8, rulerH, 0.05, 100)?.id).toBe('m1');
    expect(hitTestMarkerFlag(markers, 110, 8, rulerH, 0.05, 100)?.id).toBe('m1');

    // 放大至 0.25 px/tick 并滚动 400 px -> 3840 * 0.25 - 400 = 560
    expect(hitTestMarkerFlag(markers, 558, 8, rulerH, 0.25, 400)).toBeNull();
    expect(hitTestMarkerFlag(markers, 565, 8, rulerH, 0.25, 400)?.id).toBe('m1');
  });

  it('重叠旗标优先命中顶层（后绘制）标记，并防御空列表与非法标尺高度', () => {
    const markers = [
      makeMarker('m1', 'Section 1', 1000, 'accent'),
      makeMarker('m2', 'Drop', 1200, 'rose'),
    ];
    // pxPerTick = 0.1 -> m1 x=100 (w~65), m2 x=120 (w~37), 重叠区 x=130 应命中 m2
    expect(hitTestMarkerFlag(markers, 130, 8, 26, 0.1, 0)?.id).toBe('m2');
    expect(hitTestMarkerFlag(markers, 108, 8, 26, 0.1, 0)?.id).toBe('m1');
    expect(hitTestMarkerFlag([], 10, 8, 26, 0.1, 0)).toBeNull();
    expect(hitTestMarkerFlag(markers, 130, 8, 0, 0.1, 0)).toBeNull();
  });
});
