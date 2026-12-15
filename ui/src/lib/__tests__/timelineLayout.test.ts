import { describe, expect, it } from 'vitest';
import {
  AUTO_LANE_GAP,
  DEFAULT_AUTO_LANE_HEIGHT,
  DEFAULT_TRACK_ROW_HEIGHT,
  buildTimelineRows,
  findRowAtContentY,
  visibleRows,
  type TimelineRowLayout,
} from '../math/timelineLayout';

describe('timelineLayout', () => {
  it('默认常量与 TimelineCanvas 约定保持一致', () => {
    expect(DEFAULT_TRACK_ROW_HEIGHT).toBe(76);
    expect(DEFAULT_AUTO_LANE_HEIGHT).toBe(54);
    expect(AUTO_LANE_GAP).toBe(0);
  });

  it('buildTimelineRows 正确展开轨道子泳道、附加底部泳道并累计 totalHeight', () => {
    const trackIds = ['t1', 't2', 't3'];
    const expanded = new Set(['t1', 't3']);
    const laneMap = new Map<string, readonly string[]>([
      ['t1', ['l1', 'l2']],
      ['t2', ['l-hidden']],
      ['t3', []],
    ]);
    const extra = [
      { laneId: 'l-bus', busId: 'bus-1' },
      { laneId: 'l-master', busId: null },
    ];

    const { rows, totalHeight } = buildTimelineRows(trackIds, expanded, laneMap, extra);
    expect(rows).toEqual([
      { kind: 'track', trackId: 't1', trackIndex: 0, top: 0, height: 76 },
      { kind: 'automation', trackId: 't1', busId: null, laneId: 'l1', top: 76, height: 54 },
      { kind: 'automation', trackId: 't1', busId: null, laneId: 'l2', top: 130, height: 54 },
      { kind: 'track', trackId: 't2', trackIndex: 1, top: 184, height: 76 },
      { kind: 'track', trackId: 't3', trackIndex: 2, top: 260, height: 76 },
      { kind: 'automation', trackId: null, busId: 'bus-1', laneId: 'l-bus', top: 336, height: 54 },
      { kind: 'automation', trackId: null, busId: null, laneId: 'l-master', top: 390, height: 54 },
    ]);
    expect(totalHeight).toBe(444);

    // 支持自定义行高与空工程
    const custom = buildTimelineRows(['t1'], new Set(['t1']), new Map([['t1', ['l1']]]), [], 100, 40);
    expect(custom.totalHeight).toBe(140);
    expect(custom.rows[1].top).toBe(100);
    expect(buildTimelineRows([], new Set(), new Map())).toEqual({ rows: [], totalHeight: 0 });
  });

  it('findRowAtContentY 二分查找精确命中半开区间 [top, top + height)', () => {
    const { rows, totalHeight } = buildTimelineRows(
      ['t1', 't2'],
      new Set(['t1']),
      new Map([['t1', ['l1']]]),
    );

    expect(findRowAtContentY([], 0)).toBeNull();
    expect(findRowAtContentY(rows, -0.1)).toBeNull();
    expect(findRowAtContentY(rows, Number.NaN)).toBeNull();

    expect(findRowAtContentY(rows, 0)).toEqual(rows[0]);
    expect(findRowAtContentY(rows, 75.99)).toEqual(rows[0]);
    expect(findRowAtContentY(rows, 76)).toEqual(rows[1]);
    expect(findRowAtContentY(rows, 129.5)).toEqual(rows[1]);
    expect(findRowAtContentY(rows, 130)).toEqual(rows[2]);
    expect(findRowAtContentY(rows, totalHeight - 0.01)).toEqual(rows[2]);
    expect(findRowAtContentY(rows, totalHeight)).toBeNull();
    expect(findRowAtContentY(rows, 9999)).toBeNull();

    // 行间存在空隙时返回 null
    const gapped: TimelineRowLayout[] = [
      { kind: 'track', trackId: 'a', trackIndex: 0, top: 0, height: 40 },
      { kind: 'track', trackId: 'b', trackIndex: 1, top: 50, height: 40 },
    ];
    expect(findRowAtContentY(gapped, 45)).toBeNull();
    expect(findRowAtContentY(gapped, 50)?.kind).toBe('track');
  });

  it('visibleRows 仅返回与视口区间 [scrollY, scrollY + viewportHeight] 相交的行', () => {
    const { rows } = buildTimelineRows(
      ['t1', 't2', 't3'],
      new Set(['t1']),
      new Map([['t1', ['l1']]]),
    );
    // rows: t1 [0,76), l1 [76,130), t2 [130,206), t3 [206,282)

    expect(visibleRows([], 0, 100)).toEqual([]);
    expect(visibleRows(rows, 0, 0)).toEqual([]);
    expect(visibleRows(rows, 0, -20)).toEqual([]);
    expect(visibleRows(rows, 300, 100)).toEqual([]);
    expect(visibleRows(rows, -100, 50)).toEqual([]);

    // 恰好贴合单行边界时不额外包含相邻行
    expect(visibleRows(rows, 76, 54)).toEqual([rows[1]]);
    expect(visibleRows(rows, 0, 76)).toEqual([rows[0]]);

    // 跨越多行
    expect(visibleRows(rows, 75, 56)).toEqual([rows[0], rows[1], rows[2]]);
    expect(visibleRows(rows, 140, 200)).toEqual([rows[2], rows[3]]);
    expect(visibleRows(rows, 0, 500)).toEqual(rows);
  });
});
