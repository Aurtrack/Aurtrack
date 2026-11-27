// Aurtrack Studio 前端入口：加载瑞士制图蓝图浅色主题与模块化布局样式并挂载 Svelte 5 根组件。

import { mount } from 'svelte';
import './styles/theme.css';
import './styles/layout.css';
import App from './App.svelte';

const target = document.getElementById('app');
if (!target) {
  throw new Error('未找到根挂载节点 #app');
}

mount(App, { target });
