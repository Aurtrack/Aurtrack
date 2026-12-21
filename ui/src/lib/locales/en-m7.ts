// M7 英文界面文案（与 zh-CN-m7 保持 100% 键集合与占位符一致）。

import type { M7I18nDictionary } from './zh-CN-m7';

export const EN_M7: M7I18nDictionary = {
  // M7.1 Audio clip reverse, speed rate, pitch shift & preserve pitch
  'clip.reverse': 'Reverse',
  'clip.playbackRate': 'Speed Rate',
  'clip.pitchSemitones': 'Pitch (st)',
  'clip.preservePitch': 'Preserve Pitch',
  'clip.preservePitchHint': 'Keep original pitch when changing playback rate (WSOLA time-stretch)',
  'clip.badgeRev': 'REV',

  // M7.2 Device sidechain modulation input
  'devices.sidechain': 'Sidechain',
  'devices.sidechainNone': 'None',
  'devices.sidechainPre': '{name} (Pre)',
  'devices.sidechainPost': '{name} (Post)',
  'devices.sidechainBus': 'Bus: {name}',
  'devices.sidechainBadge': 'SC',
  'nodes.sidechainTag': 'SC ← {name}',

  // M7.3 Tempo & time signature lane
  'tempo.laneTitle': 'Tempo / Meter',
  'tempo.toggle': 'Tempo',
  'tempo.addPoint': '+ Tempo',
  'tempo.addTimeSig': '+ Meter',
  'tempo.bpm': 'BPM',
  'tempo.curveStep': 'Step',
  'tempo.curveLinear': 'Linear',
  'tempo.delete': 'Delete',
  'tempo.meter': 'Meter',
  'tempo.hint': 'Double-click lane to add tempo · Drag point (Shift free) · Double-click point to toggle Step/Linear · Right-click to delete · Click + Meter for time signature',
  'tempo.promptBpm': 'Enter target tempo BPM (20–999):',
  'tempo.promptTimeSig': 'Enter time signature (e.g. 3/4, 6/8, 7/8):',
};
