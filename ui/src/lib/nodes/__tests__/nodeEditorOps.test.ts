import { describe, expect, it, vi } from 'vitest';
import type { GraphNodeDto, NodeGroupDetailDto } from '../../bindings';
import { attachGlobalShortcuts } from '../../shortcuts';
import {
  DEFAULT_CAMERA,
  cloneGroupLayout,
  computeCentroid,
  computeUnwrappedPositions,
  findConnectionByKey,
  patchGroupLayoutCamera,
  patchGroupLayoutNodes,
  sanitizeCamera,
  sanitizePositionsMap,
  toLayoutNodes,
} from '../../stores/nodeEditorOps';
import { MAX_ZOOM, MIN_ZOOM, type UiLayoutFile } from '../types';

function makeGraphNode(id: string, typeId: string): GraphNodeDto {
  return {
    id,
    type_id: typeId,
    label: id,
    category: 'math',
    bypassed: false,
    group_ref: null,
    asset_ref: null,
    repeat_zone: null,
    params: [],
    inputs: [{ id: 'a', name: 'A', socket_type: 'control', default_value: 0, min: null, max: null, unit: '', multi_input: false }],
    outputs: [{ id: 'out', name: 'Out', socket_type: 'control', default_value: null, min: null, max: null, unit: '', multi_input: false }],
  };
}

describe('stores/nodeEditorOps 纯布局与辅助函数', () => {
  it('computeCentroid、sanitizePositionsMap 与 sanitizeCamera 正确清洗非法数值', () => {
    expect(
      computeCentroid(['a', 'b'], { a: { x: 100, y: 200 }, b: { x: 300, y: 400 } }),
    ).toEqual({ x: 200, y: 300 });
    expect(computeCentroid([], {})).toEqual({ x: 240, y: 120 });

    expect(
      sanitizePositionsMap({
        ok: { x: 12, y: 34 },
        bad: { x: Number.NaN, y: 10 },
        inf: { x: 10, y: Number.POSITIVE_INFINITY },
      }),
    ).toEqual({ ok: { x: 12, y: 34 } });

    expect(sanitizeCamera({ tx: Number.NaN, ty: 20, zoom: 99 }, DEFAULT_CAMERA)).toEqual({
      tx: DEFAULT_CAMERA.tx,
      ty: 20,
      zoom: MAX_ZOOM,
    });
    expect(sanitizeCamera({ tx: -10, ty: 5, zoom: 0.01 })).toEqual({
      tx: -10,
      ty: 5,
      zoom: MIN_ZOOM,
    });
  });

  it('patchGroupLayoutNodes、patchGroupLayoutCamera 与 cloneGroupLayout 不可变更新且保留另一半状态', () => {
    const base: UiLayoutFile = { version: 1, groups: {} };
    const withNodes = patchGroupLayoutNodes(base, 'g1', () => ({ n1: { x: 10, y: 20 } }));
    const withCam = patchGroupLayoutCamera(withNodes, 'g1', { tx: -40, ty: 15, zoom: 1.5 });
    expect(withCam.groups.g1).toEqual({
      nodes: { n1: { x: 10, y: 20 } },
      camera: { tx: -40, ty: 15, zoom: 1.5 },
    });

    const cloned = cloneGroupLayout(withCam, 'g1', 'g2', {}, DEFAULT_CAMERA);
    expect(cloned.groups.g2).toEqual(withCam.groups.g1);
    expect(cloned.groups.g2.nodes).not.toBe(withCam.groups.g1.nodes);
  });

  it('computeUnwrappedPositions 与 findConnectionByKey 正确排布解包节点并检索连线', () => {
    const detail: NodeGroupDetailDto = {
      id: 'g1',
      name: 'Test',
      is_instrument: false,
      is_builtin: false,
      usage_count: 1,
      inputs: [],
      outputs: [],
      nodes: [makeGraphNode('n1', 'math.add'), makeGraphNode('n2', 'math.mul')],
      connections: [
        { from_node: 'n1', from_port: 'out', to_node: 'n2', to_port: 'a', muted: false },
      ],
    };

    expect(toLayoutNodes(detail.nodes)).toHaveLength(2);
    expect(findConnectionByKey(detail, 'n1:out->n2:a')).toEqual(detail.connections[0]);
    expect(findConnectionByKey(detail, 'missing')).toBeNull();

    const placed = computeUnwrappedPositions(detail, ['n1', 'n2'], { x: 500, y: 300 });
    expect(placed.n1.x).toBeLessThan(placed.n2.x);
    expect((placed.n1.x + placed.n2.x) / 2).toBeCloseTo(500, 0);
  });
});

describe('shortcuts.ts defaultPrevented 守卫', () => {
  it('已由局部面板（如节点编辑器）处理的快捷键不再穿透触发全局 Delete 或键盘弹奏', () => {
    const listeners = new Map<string, (ev: KeyboardEvent) => void>();
    vi.stubGlobal('window', {
      addEventListener: (type: string, fn: (ev: KeyboardEvent) => void) => listeners.set(type, fn),
      removeEventListener: (type: string) => listeners.delete(type),
    });

    const deleteSelection = vi.fn();
    const auditionSelectedTrack = vi.fn();
    const detach = attachGlobalShortcuts({
      isKeyboardPianoEnabled: () => true,
      getPianoOctave: () => 4,
      setPianoOctave: vi.fn(),
      togglePlayback: vi.fn(),
      undo: vi.fn(),
      redo: vi.fn(),
      saveProject: vi.fn(),
      toggleLoop: vi.fn(),
      deleteSelection,
      auditionSelectedTrack,
    });

    const onKeyDown = listeners.get('keydown');
    expect(onKeyDown).toBeDefined();

    // 已被局部编辑器 preventDefault 的 Delete 和字母键均不应穿透。
    onKeyDown!({
      defaultPrevented: true,
      code: 'Delete',
      key: 'Delete',
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      target: null,
      preventDefault: vi.fn(),
    } as unknown as KeyboardEvent);
    onKeyDown!({
      defaultPrevented: true,
      code: 'KeyZ',
      key: 'z',
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      target: null,
      preventDefault: vi.fn(),
    } as unknown as KeyboardEvent);

    expect(deleteSelection).not.toHaveBeenCalled();
    expect(auditionSelectedTrack).not.toHaveBeenCalled();

    // 未被 preventDefault 的 Delete 仍正常触发全局删除。
    onKeyDown!({
      defaultPrevented: false,
      code: 'Delete',
      key: 'Delete',
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      target: null,
      preventDefault: vi.fn(),
    } as unknown as KeyboardEvent);
    expect(deleteSelection).toHaveBeenCalledTimes(1);

    detach();
    vi.unstubAllGlobals();
  });
});
