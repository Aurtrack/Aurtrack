// M8 简体中文界面文案：MIDI 表情控制器通道、音频瞬态切分、工程模板库与崩溃自动恢复。

export const ZH_CN_M8 = {
  // M8.1 MIDI 表情控制器通道
  'piano.expr.lane': '表情轨',
  'piano.expr.velocity': '力度 (Vel)',
  'piano.expr.pitchBend': '弯音 (PB)',
  'piano.expr.modWheel': '调制轮 (CC1)',
  'piano.expr.expression': '表情 (CC11)',
  'piano.expr.sustain': '延音踏板 (CC64)',
  'piano.expr.brightness': '明亮度 (CC74)',
  'piano.expr.hint': '左键单击/拖动绘制或编辑表情点 · 右键删除点 · 延音踏板 ≥50% 保持',
  'piano.expr.clearLane': '清空当前表情轨',
  'piano.expr.eventsCount': '{count} 点',
  'piano.expr.sustainOn': '踩下',
  'piano.expr.sustainOff': '松开',

  // M8.2 音频瞬态检测切分与鼓组律动提取
  'clip.slice.title': '瞬态检测与切分',
  'clip.slice.sensitivity': '检测灵敏度',
  'clip.slice.minGap': '最小间隔 (ms)',
  'clip.slice.splitBtn': '按瞬态切分片段',
  'clip.slice.grooveBtn': '提取 MIDI 鼓组律动',
  'clip.slice.running': '正在分析瞬态…',
  'clip.slice.frozenHint': '所属轨道已冻结，解冻后可执行瞬态切分。',
  'clip.slice.noneFound': '未检测到明显瞬态，请尝试提高检测灵敏度或减小最小间隔',
  'clip.slice.toastSplit': '已按瞬态切分音频，新增 {count} 个片段',
  'clip.slice.toastGroove': '已提取 {count} 个瞬态鼓点并生成透明鼓组 MIDI 轨',

  // M8.3 工程模板库与崩溃自动恢复
  'menu.newFromTemplate': '从模板新建工程…',
  'templates.title': '工程模板库',
  'templates.subtitle': '选择开箱即用的透明编曲/混音模板，一键创建并立即回放',
  'templates.projectName': '工程名称（可选）',
  'templates.projectNamePlaceholder': '留空则使用模板默认名称',
  'templates.loading': '正在加载内置工程模板…',
  'templates.empty': '未找到可用工程模板',
  'templates.create': '使用此模板创建',
  'templates.creating': '正在创建工程…',
  'templates.close': '关闭',
  'templates.meta': '{bpm} BPM · {num}/{den} · {tracks} 轨 · {buses} 总线',
  'templates.cat.starter': '起步',
  'templates.cat.electronic': '电子',
  'templates.cat.lofi': 'Lo-Fi',
  'templates.cat.mixing': '混音',
  'templates.toastCreated': '已从模板创建工程「{name}」（{tracks} 轨，{bpm} BPM）',
  'recovery.bannerTitle': '检测到未保存的自动恢复快照',
  'recovery.bannerDetail': '工程「{name}」· 修订 #{revision} · 保存于 {time}',
  'recovery.recover': '立即恢复',
  'recovery.recovering': '正在恢复…',
  'recovery.discard': '放弃快照',
  'recovery.toastRecovered': '已恢复自动保存工程「{name}」',
  'recovery.toastDiscarded': '已放弃并清理自动保存恢复快照',
} as const;

export type M8I18nDictionary = Record<keyof typeof ZH_CN_M8, string>;
