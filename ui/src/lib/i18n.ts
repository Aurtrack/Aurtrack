// 轻量级多语言翻译工具：默认简体中文，并保证与英文文案键集合完全对齐。

import { en } from './locales/en';
import { zhCN, type I18nDictionary } from './locales/zh-CN';

export type Locale = 'zh-CN' | 'en';
export type I18nKey = keyof I18nDictionary;

export const translations: Record<Locale, I18nDictionary> = {
  'zh-CN': zhCN,
  en,
};

/**
 * 按当前语言查找文案并替换 `{param}` 占位符。
 */
export function translate(
  locale: Locale,
  key: I18nKey,
  params?: Record<string, string | number>,
): string {
  const dict = translations[locale] ?? translations['zh-CN'];
  let text = dict[key] ?? translations['zh-CN'][key] ?? String(key);
  if (params) {
    for (const [name, value] of Object.entries(params)) {
      text = text.replaceAll(`{${name}}`, String(value));
    }
  }
  return text;
}
