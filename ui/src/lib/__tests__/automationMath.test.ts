import { describe, expect, it } from 'vitest';
import {
  evaluateAutomationAtTick,
  formatAutomationValue,
  hitTestAutomationPoint,
  laneYToValue,
  nextAutomationCurve,
  sampleAutomationSegment,
  valueToLaneY,
  type AutomationCurveKind,
  type AutomationPointLike,
  type AutomationValueRange,
} from '../math/automationMath';

function pt(
  id: string,
  tick: number,
  value: number,
  curve: AutomationCurveKind = 'linear',
): AutomationPointLike {
  return { id, tick, value, curve };
}

describe('automationMath', () => {
  it('空列表返回 null，首点之前与末点之后正确钳制', () => {
    expect(evaluateAutomationAtTick([], 0)).toBeNull();
    expect(evaluateAutomationAtTick([], 960)).toBeNull();

    const single = [pt('p1', 480, 0.75)];
    expect(evaluateAutomationAtTick(single, 0)).toBe(0.75);
    expect(evaluateAutomationAtTick(single, 480)).toBe(0.75);
    expect(evaluateAutomationAtTick(single, 9600)).toBe(0.75);
    expect(evaluateAutomationAtTick(single, Number.NaN)).toBeNull();
  });

  it('linear、step 与 smooth（精确 smoothstep）求值正确且处理重复 tick', () => {
    const points = [
      pt('p0', 0, 0, 'linear'),
      pt('p1', 1000, 1, 'step'),
      pt('p2', 2000, 0, 'smooth'),
      pt('p3', 3000, 10, 'linear'),
    ];

    expect(evaluateAutomationAtTick(points, -50)).toBe(0);
    expect(evaluateAutomationAtTick(points, 250)).toBeCloseTo(0.25, 12);
    expect(evaluateAutomationAtTick(points, 1000)).toBe(1);

    // step 段在到达下一个点之前始终保持起点值
    expect(evaluateAutomationAtTick(points, 1001)).toBe(1);
    expect(evaluateAutomationAtTick(points, 1999.9)).toBe(1);
    expect(evaluateAutomationAtTick(points, 2000)).toBe(0);

    // smooth 段使用精确 t*t*(3-2*t)
    const tQuarter = 0.25;
    expect(evaluateAutomationAtTick(points, 2250)).toBe(10 * (tQuarter * tQuarter * (3 - 2 * tQuarter)));
    expect(evaluateAutomationAtTick(points, 2500)).toBe(5);
    const tThreeQuarter = 0.75;
    expect(evaluateAutomationAtTick(points, 2750)).toBe(
      10 * (tThreeQuarter * tThreeQuarter * (3 - 2 * tThreeQuarter)),
    );
    expect(evaluateAutomationAtTick(points, 3000)).toBe(10);
    expect(evaluateAutomationAtTick(points, 4500)).toBe(10);

    // 重复 tick 保持右连续跳变且不出现除零 NaN
    const dup = [pt('a', 0, 0), pt('b', 100, 0.2), pt('c', 100, 0.8), pt('d', 200, 1)];
    expect(evaluateAutomationAtTick(dup, 50)).toBeCloseTo(0.1, 12);
    expect(evaluateAutomationAtTick(dup, 100)).toBe(0.8);
    expect(evaluateAutomationAtTick(dup, 150)).toBeCloseTo(0.9, 12);
  });

  it('valueToLaneY 与 laneYToValue 往返一致并严格钳制到值域', () => {
    const range: AutomationValueRange = { min: -1, max: 1 };
    const laneTop = 100;
    const laneHeight = 60;
    const padY = 6;

    expect(valueToLaneY(1, range, laneTop, laneHeight, padY)).toBe(106);
    expect(valueToLaneY(0, range, laneTop, laneHeight, padY)).toBe(130);
    expect(valueToLaneY(-1, range, laneTop, laneHeight, padY)).toBe(154);

    for (const v of [-1, -0.5, 0, 0.37, 1]) {
      const y = valueToLaneY(v, range, laneTop, laneHeight, padY);
      expect(laneYToValue(y, range, laneTop, laneHeight, padY)).toBeCloseTo(v, 10);
    }

    // 超出泳道上下边界时钳制至 [min, max]
    expect(laneYToValue(50, range, laneTop, laneHeight, padY)).toBe(1);
    expect(laneYToValue(250, range, laneTop, laneHeight, padY)).toBe(-1);
    expect(valueToLaneY(5, range, laneTop, laneHeight, padY)).toBe(106);
    expect(valueToLaneY(-5, range, laneTop, laneHeight, padY)).toBe(154);

    // 退化范围与零高度泳道安全返回
    expect(valueToLaneY(2, { min: 2, max: 2 }, 10, 40, 4)).toBe(30);
    expect(laneYToValue(20, { min: 2, max: 2 }, 10, 40, 4)).toBe(2);
    expect(laneYToValue(20, range, 10, 0, 4)).toBe(-1);
  });

  it('nextAutomationCurve 按 linear -> smooth -> step -> linear 循环', () => {
    expect(nextAutomationCurve('linear')).toBe('smooth');
    expect(nextAutomationCurve('smooth')).toBe('step');
    expect(nextAutomationCurve('step')).toBe('linear');
  });

  it('hitTestAutomationPoint 在半径内优先命中最近点，等距时取较后绘制点', () => {
    const range: AutomationValueRange = { min: 0, max: 1 };
    const laneTop = 40;
    const laneHeight = 54;
    const tickToScreenX = (tick: number) => tick * 0.1;
    const points = [pt('p0', 1000, 0), pt('p1', 1040, 0), pt('p2', 2000, 1)];

    const yBottom = valueToLaneY(0, range, laneTop, laneHeight);
    const yTop = valueToLaneY(1, range, laneTop, laneHeight);

    expect(
      hitTestAutomationPoint(points, 100, yBottom, laneTop, laneHeight, range, tickToScreenX, 7)?.id,
    ).toBe('p0');
    // x = 102 与 p0(100)、p1(104) 等距（2px <= 7px），应命中索引靠后的 p1
    expect(
      hitTestAutomationPoint(points, 102, yBottom, laneTop, laneHeight, range, tickToScreenX, 7)?.id,
    ).toBe('p1');
    // 恰好落在半径边界上也应命中
    expect(
      hitTestAutomationPoint(points, 207, yTop, laneTop, laneHeight, range, tickToScreenX, 7)?.id,
    ).toBe('p2');
    // 超出半径返回 null
    expect(
      hitTestAutomationPoint(points, 208, yTop, laneTop, laneHeight, range, tickToScreenX, 7),
    ).toBeNull();
    expect(
      hitTestAutomationPoint([], 100, yBottom, laneTop, laneHeight, range, tickToScreenX, 7),
    ).toBeNull();
  });

  it('formatAutomationValue 按 gain、pan、mute、param 正确格式化', () => {
    expect(formatAutomationValue(1, 'gain')).toBe('0.0 dB');
    expect(formatAutomationValue(0, 'gain')).toBe('-∞ dB');
    expect(formatAutomationValue(2, 'gain')).toBe('+6.0 dB');
    expect(formatAutomationValue(0, 'pan')).toBe('C');
    expect(formatAutomationValue(-0.5, 'pan')).toBe('L50');
    expect(formatAutomationValue(0.75, 'pan')).toBe('R75');
    expect(formatAutomationValue(0, 'mute')).toBe('OFF');
    expect(formatAutomationValue(0.49, 'mute')).toBe('OFF');
    expect(formatAutomationValue(0.5, 'mute')).toBe('ON');
    expect(formatAutomationValue(1, 'mute')).toBe('ON');
    expect(formatAutomationValue(440, 'param', 'Hz')).toBe('440.00 Hz');
    expect(formatAutomationValue(0.25, 'param')).toBe('0.25');
    expect(formatAutomationValue(-0.001, 'param', 'ms')).toBe('0.00 ms');
  });

  it('sampleAutomationSegment 正确生成线性、阶梯与平滑折线顶点', () => {
    const lin = sampleAutomationSegment(pt('a', 0, 0, 'linear'), pt('b', 100, 1));
    expect(lin).toEqual([
      { tick: 0, value: 0 },
      { tick: 100, value: 1 },
    ]);

    const step = sampleAutomationSegment(pt('a', 0, 0.2, 'step'), pt('b', 100, 0.8));
    expect(step).toEqual([
      { tick: 0, value: 0.2 },
      { tick: 100, value: 0.2 },
      { tick: 100, value: 0.8 },
    ]);

    const flatStep = sampleAutomationSegment(pt('a', 0, 0.5, 'step'), pt('b', 100, 0.5));
    expect(flatStep).toEqual([
      { tick: 0, value: 0.5 },
      { tick: 100, value: 0.5 },
    ]);

    const smooth = sampleAutomationSegment(pt('a', 0, 0, 'smooth'), pt('b', 100, 1), 4);
    expect(smooth).toHaveLength(5);
    expect(smooth[0]).toEqual({ tick: 0, value: 0 });
    expect(smooth[1]).toEqual({ tick: 25, value: 0.15625 });
    expect(smooth[2]).toEqual({ tick: 50, value: 0.5 });
    expect(smooth[3]).toEqual({ tick: 75, value: 0.84375 });
    expect(smooth[4]).toEqual({ tick: 100, value: 1 });
  });
});
