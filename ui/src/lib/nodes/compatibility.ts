// 节点端口类型兼容性规则与瑞士蓝图（Swiss Blueprint）视觉样式映射。
// 与 Rust 引擎 `aurtrack_graph::is_socket_compatible` 保持严格逐对一致。

import type { NodeCategory, SocketType } from './types';

/** 节点卡片标题栏的蓝图浅色配色样式。 */
export interface CategoryHeaderStyle {
  bg: string;
  accent: string;
  ink: string;
}

/**
 * 检查上游输出端口类型 `from` 是否允许连接到下游输入端口类型 `to`。
 *
 * 与 Rust `crates/aurtrack-graph/src/validate/mod.rs` 完全一致：
 * 1. 相同类型始终兼容；
 * 2. `int` 可无损提升为 `control` 或 `audio_mono`；
 * 3. `control` 与 `audio_mono` 互为单通道标量流，允许互连；
 * 4. `audio_stereo` 仅能与 `audio_stereo` 互连；
 * 5. `note` 仅能与 `note` 互连；
 * 6. 禁止 `control` / `audio_mono` 隐式截断为 `int`。
 */
export function isSocketCompatible(from: SocketType, to: SocketType): boolean {
  if (from === to) return true;
  if (from === 'int') {
    return to === 'control' || to === 'audio_mono';
  }
  if (from === 'control' || from === 'audio_mono') {
    return to === 'control' || to === 'audio_mono';
  }
  return false;
}

/** 五类信号端口对应的瑞士制图蓝图色彩编码。 */
export const SOCKET_COLORS: Record<SocketType, string> = {
  audio_stereo: '#0f766e',
  audio_mono: '#2a9d8f',
  control: '#64748b',
  int: '#4f46e5',
  note: '#2f5fd0',
};

/** 十二类节点功能分类对应的浅色柔和制图标题栏配色（高对比墨色文字 + 柔和底色 + 强调色条）。 */
export const CATEGORY_HEADER_STYLE: Record<NodeCategory, CategoryHeaderStyle> = {
  input: {
    bg: '#e6eefc',
    accent: '#2f5fd0',
    ink: '#1e3a7a',
  },
  output: {
    bg: '#e2f2ef',
    accent: '#0f766e',
    ink: '#114b46',
  },
  oscillator: {
    bg: '#f7eee0',
    accent: '#b45309',
    ink: '#6b3410',
  },
  math: {
    bg: '#ebeefb',
    accent: '#4f46e5',
    ink: '#312e81',
  },
  envelope: {
    bg: '#f8eae6',
    accent: '#c2410c',
    ink: '#7c2d12',
  },
  filter: {
    bg: '#e5f3eb',
    accent: '#15803d',
    ink: '#14532d',
  },
  dynamics: {
    bg: '#f7eaf1',
    accent: '#be185d',
    ink: '#831843',
  },
  delay: {
    bg: '#e3f2f6',
    accent: '#0e7490',
    ink: '#164e63',
  },
  sampler: {
    bg: '#f1eaf8',
    accent: '#7c3aed',
    ink: '#4c1d95',
  },
  routing: {
    bg: '#eaedf1',
    accent: '#475569',
    ink: '#1e293b',
  },
  group: {
    bg: '#e4ecf5',
    accent: '#1d4ed8',
    ink: '#1e3a8a',
  },
  zone: {
    bg: '#f5f0df',
    accent: '#a16207',
    ink: '#61410b',
  },
};

/** 生成单条有向连线的稳定唯一键（用于渲染列表 key、选择集与去重索引）。 */
export function connectionKey(c: {
  from_node: string;
  from_port: string;
  to_node: string;
  to_port: string;
}): string {
  return `${c.from_node}:${c.from_port}->${c.to_node}:${c.to_port}`;
}
