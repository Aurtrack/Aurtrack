// 时间线可变行高布局计算与垂直视口裁剪工具（纯函数，支持轨道行与展开的自动化子泳道）。

/** 默认单条轨道行高度（像素，与 TimelineCanvas.svelte 中的 ROW_HEIGHT 保持一致）。 */
export const DEFAULT_TRACK_ROW_HEIGHT = 76;

/** 默认单条自动化子泳道高度（像素）。 */
export const DEFAULT_AUTO_LANE_HEIGHT = 54;

/** 自动化子泳道与上方行之间的额外垂直间距（像素）。 */
export const AUTO_LANE_GAP = 0;

/** 轨道主行布局描述。 */
export type TrackRowLayout = {
  kind: 'track';
  trackId: string;
  trackIndex: number;
  top: number;
  height: number;
};

/** 自动化子泳道行布局描述（`trackId` 与 `busId` 均为空时表示总输出主轨泳道）。 */
export type AutoLaneRowLayout = {
  kind: 'automation';
  trackId: string | null;
  busId: string | null;
  laneId: string;
  top: number;
  height: number;
};

/** 时间线垂直行布局联合类型。 */
export type TimelineRowLayout = TrackRowLayout | AutoLaneRowLayout;

/** 附加在时间线底部的总线/主轨自动化泳道输入项。 */
export type ExtraLaneRowSpec = {
  laneId: string;
  busId: string | null;
};

/** 时间线垂直行布局计算结果。 */
export type TimelineLayoutResult = {
  rows: TimelineRowLayout[];
  totalHeight: number;
};

/**
 * 依据轨道列表、展开状态、每轨自动化泳道映射及底部附加泳道构建升序排列的行布局表。
 */
export function buildTimelineRows(
  trackIds: readonly string[],
  expandedTrackIds: ReadonlySet<string>,
  trackLaneIds: ReadonlyMap<string, readonly string[]>,
  extraLaneRows: readonly ExtraLaneRowSpec[] = [],
  trackHeight = DEFAULT_TRACK_ROW_HEIGHT,
  laneHeight = DEFAULT_AUTO_LANE_HEIGHT,
): TimelineLayoutResult {
  const safeTrackHeight =
    Number.isFinite(trackHeight) && trackHeight > 0 ? trackHeight : DEFAULT_TRACK_ROW_HEIGHT;
  const safeLaneHeight =
    Number.isFinite(laneHeight) && laneHeight > 0 ? laneHeight : DEFAULT_AUTO_LANE_HEIGHT;

  const rows: TimelineRowLayout[] = [];
  let cursorY = 0;

  for (let trackIndex = 0; trackIndex < trackIds.length; trackIndex += 1) {
    const trackId = trackIds[trackIndex];
    rows.push({
      kind: 'track',
      trackId,
      trackIndex,
      top: cursorY,
      height: safeTrackHeight,
    });
    cursorY += safeTrackHeight;

    if (expandedTrackIds.has(trackId)) {
      const laneIds = trackLaneIds.get(trackId);
      if (laneIds) {
        for (const laneId of laneIds) {
          cursorY += AUTO_LANE_GAP;
          rows.push({
            kind: 'automation',
            trackId,
            busId: null,
            laneId,
            top: cursorY,
            height: safeLaneHeight,
          });
          cursorY += safeLaneHeight;
        }
      }
    }
  }

  for (const extra of extraLaneRows) {
    if (rows.length > 0) {
      cursorY += AUTO_LANE_GAP;
    }
    rows.push({
      kind: 'automation',
      trackId: null,
      busId: extra.busId,
      laneId: extra.laneId,
      top: cursorY,
      height: safeLaneHeight,
    });
    cursorY += safeLaneHeight;
  }

  return { rows, totalHeight: cursorY };
}

/**
 * 使用二分查找定位包含内容坐标 `contentY`（半开区间 `[top, top + height)`）的行布局。
 * 要求 `rows` 按 `top` 升序且互不重叠；未命中任何行时返回 `null`。
 */
export function findRowAtContentY(
  rows: readonly TimelineRowLayout[],
  contentY: number,
): TimelineRowLayout | null {
  if (rows.length === 0 || !Number.isFinite(contentY)) {
    return null;
  }
  let lo = 0;
  let hi = rows.length - 1;
  while (lo <= hi) {
    const mid = lo + ((hi - lo) >> 1);
    const row = rows[mid];
    if (contentY < row.top) {
      hi = mid - 1;
    } else if (contentY >= row.top + row.height) {
      lo = mid + 1;
    } else {
      return row;
    }
  }
  return null;
}

/**
 * 返回与垂直视口 `[scrollY, scrollY + viewportHeight]` 存在正面积交集的所有行（保持原序）。
 */
export function visibleRows(
  rows: readonly TimelineRowLayout[],
  scrollY: number,
  viewportHeight: number,
): TimelineRowLayout[] {
  if (
    rows.length === 0 ||
    !Number.isFinite(scrollY) ||
    !Number.isFinite(viewportHeight) ||
    viewportHeight <= 0
  ) {
    return [];
  }
  const viewTop = scrollY;
  const viewBottom = scrollY + viewportHeight;

  let lo = 0;
  let hi = rows.length;
  while (lo < hi) {
    const mid = lo + ((hi - lo) >> 1);
    const row = rows[mid];
    if (row.top + row.height <= viewTop) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }

  const result: TimelineRowLayout[] = [];
  for (let i = lo; i < rows.length; i += 1) {
    const row = rows[i];
    if (row.top >= viewBottom) {
      break;
    }
    if (row.top + row.height > viewTop) {
      result.push(row);
    }
  }
  return result;
}
