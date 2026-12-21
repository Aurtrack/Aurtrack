// M7 简体中文界面文案：音频片段非破坏性编辑、设备侧链输入与速度/拍号变轨。

export const ZH_CN_M7 = {
  // M7.1 音频片段反转、倍速、移调与保调拉伸
  'clip.reverse': '反向播放',
  'clip.playbackRate': '播放倍速',
  'clip.pitchSemitones': '移调 (半音)',
  'clip.preservePitch': '保调拉伸',
  'clip.preservePitchHint': '变速时保持原始音高不变（WSOLA 实时保调时间拉伸）',
  'clip.badgeRev': '倒放',

  // M7.2 设备侧链调制输入
  'devices.sidechain': '侧链输入',
  'devices.sidechainNone': '无侧链',
  'devices.sidechainPre': '{name}（推前）',
  'devices.sidechainPost': '{name}（推后）',
  'devices.sidechainBus': '总线：{name}',
  'devices.sidechainBadge': '侧链',
  'nodes.sidechainTag': '侧链 ← {name}',

  // M7.3 速度与拍号变化轨
  'tempo.laneTitle': '速度 / 拍号',
  'tempo.toggle': '速度轨',
  'tempo.addPoint': '+ 速度点',
  'tempo.addTimeSig': '+ 拍号',
  'tempo.bpm': 'BPM',
  'tempo.curveStep': '阶跃',
  'tempo.curveLinear': '线性斜坡',
  'tempo.delete': '删除',
  'tempo.meter': '拍号',
  'tempo.hint': '双击速度轨加点 · 拖点调速（Shift 自由）· 双击点切阶跃/线性 · 右键点删除 · 点 + 拍号变更拍号',
  'tempo.promptBpm': '请输入目标速度 BPM (20–999)：',
  'tempo.promptTimeSig': '请输入拍号（如 3/4、6/8、7/8）：',
} as const;

export type M7I18nDictionary = Record<keyof typeof ZH_CN_M7, string>;
