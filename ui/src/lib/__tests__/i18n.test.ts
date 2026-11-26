import { describe, expect, it } from 'vitest';
import { translate } from '../i18n';
import { en } from '../locales/en';
import { zhCN } from '../locales/zh-CN';

function extractPlaceholders(text: string): string[] {
  return [...text.matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((m) => m[1]).sort();
}

describe('i18n 文案契约', () => {
  it('zh-CN 与 en 拥有完全一致的键集合且无空值', () => {
    const zhKeys = Object.keys(zhCN).sort();
    const enKeys = Object.keys(en).sort();
    expect(enKeys).toEqual(zhKeys);
    expect(zhKeys.length).toBeGreaterThan(40);

    for (const key of zhKeys as (keyof typeof zhCN)[]) {
      expect(zhCN[key].trim().length, `zh-CN 缺少有效文案: ${key}`).toBeGreaterThan(0);
      expect(en[key].trim().length, `en 缺少有效文案: ${key}`).toBeGreaterThan(0);
      expect(
        extractPlaceholders(en[key]),
        `占位符不一致: ${key}`,
      ).toEqual(extractPlaceholders(zhCN[key]));
    }
  });

  it('translate 正确按语言查找并替换参数占位符', () => {
    expect(translate('zh-CN', 'devices.transparentNodes', { count: 14 })).toBe('14 个透明原语节点');
    expect(translate('en', 'devices.transparentNodes', { count: 14 })).toBe('14 transparent primitive nodes');
    expect(translate('zh-CN', 'app.tab.pianoRoll')).toBe('钢琴卷帘');
    expect(translate('en', 'app.tab.pianoRoll')).toBe('Piano Roll');
  });
});
