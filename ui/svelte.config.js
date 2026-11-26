import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

/** Svelte 5 预处理配置：交由 Vite 处理 TypeScript 与样式块。 */
export default {
  preprocess: vitePreprocess(),
};
