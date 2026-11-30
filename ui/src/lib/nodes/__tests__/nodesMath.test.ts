import { describe, expect, it } from 'vitest';
import { computeAutoLayout, mergeWithAutoLayout } from '../autoLayout';
import {
  CATEGORY_HEADER_STYLE,
  SOCKET_COLORS,
  connectionKey,
  isSocketCompatible,
} from '../compatibility';
import {
  NODE_BODY_PAD_Y,
  NODE_HEADER_HEIGHT,
  NODE_WIDTH,
  PORT_ROW_HEIGHT,
  REPEAT_FRAME_PAD_BOTTOM,
  REPEAT_FRAME_PAD_TOP,
  REPEAT_FRAME_PAD_X,
  buildBezierPath,
  computeNodeHeight,
  computeRepeatZoneFrames,
  distanceToBezier,
  fitRectsInViewport,
  getNodeRect,
  getPortAnchor,
  normalizeRect,
  rectsIntersect,
  screenToWorld,
  worldToScreen,
  zoomCameraAtPoint,
} from '../geometry';
import {
  MAX_ZOOM,
  MIN_ZOOM,
  NODE_CATEGORIES,
  SOCKET_TYPES,
  parseUiLayoutFile,
  serializeUiLayoutFile,
  type CameraState,
  type ConnectionLayoutInput,
  type NodeLayoutInput,
  type PortDescriptor,
  type SocketType,
  type UiLayoutFile,
} from '../types';

function port(id: string, socketType: SocketType, defaultVal: number | null = null): PortDescriptor {
  return { id, name: id, socket_type: socketType, default_value: defaultVal, min: null, max: null, unit: 'generic', multi_input: false };
}

function node(
  id: string,
  typeId: string,
  inputs: PortDescriptor[],
  outputs: PortDescriptor[],
  repeatZone?: { zone_id: string; iterations: number },
): NodeLayoutInput {
  return { id, type_id: typeId, inputs, outputs, repeat_zone: repeatZone ?? null };
}

function conn(fromNode: string, fromPort: string, toNode: string, toPort: string, muted = false): ConnectionLayoutInput {
  return { from_node: fromNode, from_port: fromPort, to_node: toNode, to_port: toPort, muted };
}

function assertNoPairOverlap(nodes: readonly NodeLayoutInput[], positions: Record<string, { x: number; y: number }>): void {
  const rects = nodes.map((item) => getNodeRect(item, positions[item.id]));
  for (let i = 0; i < rects.length; i += 1) {
    for (let j = i + 1; j < rects.length; j += 1) {
      expect(rectsIntersect(rects[i], rects[j])).toBe(false);
    }
  }
}

describe('nodes/compatibility 端口兼容性与蓝图样式', () => {
  it('isSocketCompatible 全 25 组 (from, to) 矩阵与 Rust aurtrack-graph 严格一致', () => {
    const expected: Record<SocketType, Record<SocketType, boolean>> = {
      audio_stereo: { audio_stereo: true, audio_mono: false, control: false, int: false, note: false },
      audio_mono: { audio_stereo: false, audio_mono: true, control: true, int: false, note: false },
      control: { audio_stereo: false, audio_mono: true, control: true, int: false, note: false },
      int: { audio_stereo: false, audio_mono: true, control: true, int: true, note: false },
      note: { audio_stereo: false, audio_mono: false, control: false, int: false, note: true },
    };

    let count = 0;
    for (const from of SOCKET_TYPES) {
      for (const to of SOCKET_TYPES) {
        expect(isSocketCompatible(from, to), `${from} -> ${to}`).toBe(expected[from][to]);
        count += 1;
      }
    }
    expect(count).toBe(25);
  });

  it('SOCKET_COLORS、CATEGORY_HEADER_STYLE 与 connectionKey 覆盖完整且确定', () => {
    for (const socket of SOCKET_TYPES) expect(SOCKET_COLORS[socket]).toMatch(/^#[0-9a-f]{6}$/i);
    for (const cat of NODE_CATEGORIES) {
      expect(CATEGORY_HEADER_STYLE[cat].bg).toMatch(/^#[0-9a-f]{6}$/i);
      expect(CATEGORY_HEADER_STYLE[cat].accent).toMatch(/^#[0-9a-f]{6}$/i);
      expect(CATEGORY_HEADER_STYLE[cat].ink).toMatch(/^#[0-9a-f]{6}$/i);
    }
    expect(connectionKey({ from_node: 'osc1', from_port: 'out', to_node: 'flt1', to_port: 'in' })).toBe(
      'osc1:out->flt1:in',
    );
  });
});

describe('nodes/types ui_layout.json 序列化与容错清洗', () => {
  it('parseUiLayoutFile 与 serializeUiLayoutFile 正确往返并过滤损坏/NaN/越界数据', () => {
    const file: UiLayoutFile = {
      version: 1,
      groups: {
        'grp-synth': {
          nodes: { n1: { x: 48, y: 96 }, n2: { x: 368, y: 120.5 } },
          camera: { tx: -120, ty: 45, zoom: 1.25 },
        },
      },
    };
    expect(parseUiLayoutFile(serializeUiLayoutFile(file))).toEqual(file);
    expect(parseUiLayoutFile('{not valid json')).toEqual({ version: 1, groups: {} });
    expect(parseUiLayoutFile(JSON.stringify({ version: 2, groups: {} }))).toEqual({ version: 1, groups: {} });

    const dirtyJson = JSON.stringify({
      version: 1,
      groups: {
        g1: {
          nodes: { ok: { x: 10, y: 20 }, badNull: { x: null, y: 10 }, badStr: { x: '10', y: 20 } },
          camera: { tx: 10, ty: -5, zoom: 99 },
        },
        g2: { nodes: { a: { x: 1, y: 2 } }, camera: { tx: 0, ty: 0, zoom: -3 } },
      },
    });
    const parsed = parseUiLayoutFile(dirtyJson);
    expect(parsed.groups.g1.nodes).toEqual({ ok: { x: 10, y: 20 } });
    expect(parsed.groups.g1.camera).toEqual({ tx: 10, ty: -5, zoom: MAX_ZOOM });
    expect(parsed.groups.g2.camera).toBeUndefined();

    const memDirty: UiLayoutFile = {
      version: 1,
      groups: {
        g1: {
          nodes: {
            valid: { x: 5, y: 6 },
            nanNode: { x: Number.NaN, y: 10 },
            infNode: { x: 10, y: Number.POSITIVE_INFINITY },
          },
          camera: { tx: 0, ty: 0, zoom: 0.01 },
        },
      },
    };
    const reparsed = parseUiLayoutFile(serializeUiLayoutFile(memDirty));
    expect(reparsed.groups.g1.nodes).toEqual({ valid: { x: 5, y: 6 } });
    expect(reparsed.groups.g1.camera?.zoom).toBe(MIN_ZOOM);
  });
});

describe('nodes/geometry 锚点、贝塞尔曲线、矩形与相机变换', () => {
  const filterNode = node(
    'flt1',
    'filter.biquad.lowpass',
    [port('signal', 'audio_mono'), port('cutoff', 'control', 1200)],
    [port('out', 'audio_mono')],
  );

  it('computeNodeHeight 与 getPortAnchor 精确对齐卡片几何度量', () => {
    const expectedH = NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y * 2 + 3 * PORT_ROW_HEIGHT;
    expect(computeNodeHeight(filterNode)).toBe(expectedH);
    expect(computeNodeHeight(filterNode, new Set(['signal']))).toBe(expectedH);

    const pos = { x: 100, y: 50 };
    expect(getPortAnchor(filterNode, pos, 'output', 'out')).toEqual({
      x: 100 + NODE_WIDTH,
      y: 50 + NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y + PORT_ROW_HEIGHT / 2,
    });
    expect(getPortAnchor(filterNode, pos, 'input', 'signal')).toEqual({
      x: 100,
      y: 50 + NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y + PORT_ROW_HEIGHT * 1.5,
    });
    expect(getPortAnchor(filterNode, pos, 'input', 'cutoff')).toEqual({
      x: 100,
      y: 50 + NODE_HEADER_HEIGHT + NODE_BODY_PAD_Y + PORT_ROW_HEIGHT * 2.5,
    });
    expect(getPortAnchor(filterNode, pos, 'input', 'missing')).toBeNull();
  });

  it('buildBezierPath 与 distanceToBezier 准确生成曲线并支持点击命中测试', () => {
    const path = buildBezierPath(0, 100, 200, 100);
    expect(path.startsWith('M 0 100 C ')).toBe(true);
    expect(path.endsWith('200 100')).toBe(true);

    expect(distanceToBezier(100, 100, 0, 100, 200, 100)).toBeCloseTo(0, 5);
    expect(distanceToBezier(100, 112, 0, 100, 200, 100)).toBeCloseTo(12, 4);
    expect(distanceToBezier(100, 150, 0, 100, 200, 200)).toBeLessThan(0.5);
    expect(distanceToBezier(0, 200, 0, 100, 200, 200)).toBeGreaterThan(40);
    expect(distanceToBezier(300, 50, 300, 50, 100, 120)).toBeCloseTo(0, 5);
  });

  it('normalizeRect 与 rectsIntersect 正确处理反向框选与边界接触', () => {
    expect(normalizeRect(200, 150, 50, 30)).toEqual({ x: 50, y: 30, width: 150, height: 120 });
    const a = { x: 0, y: 0, width: 100, height: 80 };
    expect(rectsIntersect(a, { x: 50, y: 40, width: 100, height: 80 })).toBe(true);
    expect(rectsIntersect(a, { x: 100, y: 0, width: 50, height: 80 })).toBe(false);
    expect(rectsIntersect(a, { x: 150, y: 150, width: 40, height: 40 })).toBe(false);
  });

  it('screenToWorld / worldToScreen 往返恒等，zoomCameraAtPoint 保持不动点，fitRectsInViewport 居中适配', () => {
    const cam: CameraState = { tx: 140, ty: -65, zoom: 1.5 };
    const world = screenToWorld(410, 295, cam);
    const back = worldToScreen(world.x, world.y, cam);
    expect(back.x).toBeCloseTo(410, 6);
    expect(back.y).toBeCloseTo(295, 6);

    const pivotWorld = screenToWorld(320, 240, cam);
    const zoomed = zoomCameraAtPoint(cam, 320, 240, 1.4);
    const pivotAfter = worldToScreen(pivotWorld.x, pivotWorld.y, zoomed);
    expect(zoomed.zoom).toBeCloseTo(2.1, 6);
    expect(pivotAfter.x).toBeCloseTo(320, 6);
    expect(pivotAfter.y).toBeCloseTo(240, 6);

    const clamped = zoomCameraAtPoint(cam, 320, 240, 100);
    expect(clamped.zoom).toBe(MAX_ZOOM);
    const clampedPivot = worldToScreen(pivotWorld.x, pivotWorld.y, clamped);
    expect(clampedPivot.x).toBeCloseTo(320, 6);
    expect(clampedPivot.y).toBeCloseTo(240, 6);

    const rects = [
      { x: -200, y: 100, width: 224, height: 116 },
      { x: 900, y: 500, width: 224, height: 140 },
    ];
    const fitted = fitRectsInViewport(rects, 1000, 600, 48);
    expect(fitted.zoom).toBeGreaterThanOrEqual(MIN_ZOOM);
    expect(fitted.zoom).toBeLessThanOrEqual(MAX_ZOOM);
    const tl = worldToScreen(-200, 100, fitted);
    const br = worldToScreen(1124, 640, fitted);
    expect(tl.x).toBeGreaterThanOrEqual(47.9);
    expect(tl.y).toBeGreaterThanOrEqual(47.9);
    expect(br.x).toBeLessThanOrEqual(952.1);
    expect(br.y).toBeLessThanOrEqual(552.1);
    expect((tl.x + br.x) / 2).toBeCloseTo(500, 4);
    expect((tl.y + br.y) / 2).toBeCloseTo(300, 4);
  });
});

describe('nodes/geometry RepeatZoneFrame 内部体识别与外框计算', () => {
  it('仅纳入入口前向可达且出口反向可达的内部节点，排除上下游外部节点', () => {
    const nodes = [
      node('g-in', 'group.input', [], [port('audio', 'audio_mono')]),
      node('ext-param', 'value.float', [], [port('v', 'control')]),
      node('rep-in', 'zone.repeat.input', [port('acc', 'audio_mono')], [port('iteration', 'int'), port('acc', 'audio_mono')], { zone_id: 'harmonics', iterations: 4 }),
      node('body-mul', 'math.mul', [port('a', 'control'), port('b', 'control')], [port('out', 'control')]),
      node('body-osc', 'osc.sine', [port('freq', 'control')], [port('out', 'audio_mono')]),
      node('rep-out', 'zone.repeat.output', [port('acc', 'audio_mono')], [port('acc', 'audio_mono')], { zone_id: 'harmonics', iterations: 4 }),
      node('g-out', 'group.output', [port('audio', 'audio_mono')], []),
      node('unrelated', 'value.int', [], [port('v', 'int')]),
    ];
    const connections = [
      conn('g-in', 'audio', 'rep-in', 'acc'),
      conn('rep-in', 'iteration', 'body-mul', 'a'),
      conn('ext-param', 'v', 'body-mul', 'b'),
      conn('body-mul', 'out', 'body-osc', 'freq'),
      conn('body-osc', 'out', 'rep-out', 'acc'),
      conn('rep-out', 'acc', 'g-out', 'audio'),
    ];
    const positions = {
      'g-in': { x: 0, y: 0 },
      'ext-param': { x: 0, y: 200 },
      'rep-in': { x: 320, y: 100 },
      'body-mul': { x: 640, y: 100 },
      'body-osc': { x: 960, y: 100 },
      'rep-out': { x: 1280, y: 100 },
      'g-out': { x: 1600, y: 100 },
      unrelated: { x: 640, y: 400 },
    };

    const frames = computeRepeatZoneFrames(nodes, connections, positions);
    expect(frames).toHaveLength(1);
    const frame = frames[0];
    expect(frame.zoneId).toBe('harmonics');
    expect(frame.iterations).toBe(4);
    expect(frame.inputNodeId).toBe('rep-in');
    expect(frame.outputNodeId).toBe('rep-out');
    expect(frame.memberNodeIds).toEqual(['body-mul', 'body-osc', 'rep-in', 'rep-out']);
    expect(frame.rect.x).toBe(320 - REPEAT_FRAME_PAD_X);
    expect(frame.rect.y).toBe(100 - REPEAT_FRAME_PAD_TOP);
    expect(frame.rect.x + frame.rect.width).toBe(1280 + NODE_WIDTH + REPEAT_FRAME_PAD_X);
    const maxBodyH = Math.max(...nodes.slice(2, 6).map((n) => computeNodeHeight(n)));
    expect(frame.rect.height).toBe(maxBodyH + REPEAT_FRAME_PAD_TOP + REPEAT_FRAME_PAD_BOTTOM);
  });
});

describe('nodes/autoLayout 确定性分层、防重叠与合并保留', () => {
  const sampleNodes = [
    node('n-out', 'group.output', [port('audio', 'audio_stereo')], []),
    node('n-pan', 'stereo.pan', [port('in', 'audio_mono'), port('pan', 'control')], [port('out', 'audio_stereo')]),
    node('n-osc', 'osc.saw', [port('freq', 'control')], [port('out', 'audio_mono')]),
    node('n-env', 'env.adsr', [port('gate', 'control')], [port('out', 'control')]),
    node('n-mul', 'math.mul', [port('a', 'audio_mono'), port('b', 'control')], [port('out', 'audio_mono')]),
    node('n-sep', 'note.separate', [port('note', 'note')], [port('freq', 'control'), port('gate', 'control')]),
    node('n-in', 'group.input', [], [port('note', 'note')]),
    node('n-pan-val', 'value.float', [], [port('v', 'control')]),
  ];
  const sampleConns = [
    conn('n-in', 'note', 'n-sep', 'note'),
    conn('n-sep', 'freq', 'n-osc', 'freq'),
    conn('n-sep', 'gate', 'n-env', 'gate'),
    conn('n-osc', 'out', 'n-mul', 'a'),
    conn('n-env', 'out', 'n-mul', 'b'),
    conn('n-mul', 'out', 'n-pan', 'in'),
    conn('n-pan-val', 'v', 'n-pan', 'pan'),
    conn('n-pan', 'out', 'n-out', 'audio'),
  ];

  it('确定性输出：打乱输入顺序结果一致，group.input 严格最左，group.output 严格最右且零重叠', () => {
    const posA = computeAutoLayout(sampleNodes, sampleConns);
    const posB = computeAutoLayout([...sampleNodes].reverse(), [...sampleConns].reverse());
    expect(posA).toEqual(posB);

    for (const item of sampleNodes) {
      if (item.id !== 'n-in') expect(posA[item.id].x).toBeGreaterThan(posA['n-in'].x);
      if (item.id !== 'n-out') expect(posA[item.id].x).toBeLessThan(posA['n-out'].x);
    }

    assertNoPairOverlap(sampleNodes, posA);
  });

  it('重复区满足 input 列 < 内部体列 < output 列，且外框与无关并行节点零重叠', () => {
    const nodes = [
      node('in', 'group.input', [], [port('s', 'audio_mono')]),
      node('side', 'filter.biquad.lowpass', [port('s', 'audio_mono')], [port('o', 'audio_mono')]),
      node('z-in', 'zone.repeat.input', [port('acc', 'audio_mono')], [port('iteration', 'int'), port('acc', 'audio_mono')], { zone_id: 'z1', iterations: 3 }),
      node('z-body', 'math.add', [port('a', 'audio_mono')], [port('o', 'audio_mono')]),
      node('z-out', 'zone.repeat.output', [port('acc', 'audio_mono')], [port('acc', 'audio_mono')], { zone_id: 'z1', iterations: 3 }),
      node('mix', 'math.add', [port('a', 'audio_mono'), port('b', 'audio_mono')], [port('o', 'audio_mono')]),
      node('out', 'group.output', [port('s', 'audio_mono')], []),
    ];
    const conns = [
      conn('in', 's', 'side', 's'),
      conn('in', 's', 'z-in', 'acc'),
      conn('z-in', 'acc', 'z-body', 'a'),
      conn('z-body', 'o', 'z-out', 'acc'),
      conn('side', 'o', 'mix', 'a'),
      conn('z-out', 'acc', 'mix', 'b'),
      conn('mix', 'o', 'out', 's'),
    ];

    const positions = computeAutoLayout(nodes, conns);
    expect(positions['z-in'].x).toBeLessThan(positions['z-body'].x);
    expect(positions['z-body'].x).toBeLessThan(positions['z-out'].x);
    assertNoPairOverlap(nodes, positions);

    const frames = computeRepeatZoneFrames(nodes, conns, positions);
    expect(frames).toHaveLength(1);
    const members = new Set(frames[0].memberNodeIds);
    for (const item of nodes) {
      if (!members.has(item.id)) {
        expect(rectsIntersect(frames[0].rect, getNodeRect(item, positions[item.id]))).toBe(false);
      }
    }
  });

  it('mergeWithAutoLayout 精确保留用户手动坐标并仅对缺失节点自动排布与避让重叠', () => {
    const auto = computeAutoLayout(sampleNodes, sampleConns);
    const saved = {
      'n-in': { x: 12, y: 34 },
      'n-env': { x: auto['n-osc'].x, y: auto['n-osc'].y },
      'n-out': { x: 2400, y: 500 },
      'n-mul': { x: Number.NaN, y: 10 },
    };

    const merged = mergeWithAutoLayout(sampleNodes, sampleConns, saved);
    expect(merged['n-in']).toEqual({ x: 12, y: 34 });
    expect(merged['n-env']).toEqual({ x: auto['n-osc'].x, y: auto['n-osc'].y });
    expect(merged['n-out']).toEqual({ x: 2400, y: 500 });
    expect(Number.isFinite(merged['n-mul'].x)).toBe(true);
    expect(Number.isFinite(merged['n-mul'].y)).toBe(true);
    assertNoPairOverlap(sampleNodes, merged);
  });
});
