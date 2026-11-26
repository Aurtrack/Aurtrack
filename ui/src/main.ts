// Aurtrack Studio 前端入口：加载深色录音室主题并挂载 Svelte 5 根组件。

import { mount } from 'svelte';
import './styles/theme.css';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) {
  throw new Error('未找到根挂载节点 #app');
}

mount(App, { target });
