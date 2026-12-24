// M8 英文界面文案（与 zh-CN-m8 保持 100% 键集合与占位符一致）。

import type { M8I18nDictionary } from './zh-CN-m8';

export const EN_M8: M8I18nDictionary = {
  // M8.1 MIDI expression controller lanes
  'piano.expr.lane': 'Expression',
  'piano.expr.velocity': 'Velocity',
  'piano.expr.pitchBend': 'Pitch Bend',
  'piano.expr.modWheel': 'Mod Wheel (CC1)',
  'piano.expr.expression': 'Expression (CC11)',
  'piano.expr.sustain': 'Sustain (CC64)',
  'piano.expr.brightness': 'Brightness (CC74)',
  'piano.expr.hint': 'Click/drag to draw or edit points · Right-click to delete · Sustain holds at ≥50%',
  'piano.expr.clearLane': 'Clear Lane',
  'piano.expr.eventsCount': '{count} pts',
  'piano.expr.sustainOn': 'ON',
  'piano.expr.sustainOff': 'OFF',

  // M8.2 Audio transient slicing & drum groove extraction
  'clip.slice.title': 'Transient Slicing',
  'clip.slice.sensitivity': 'Sensitivity',
  'clip.slice.minGap': 'Min Gap (ms)',
  'clip.slice.splitBtn': 'Slice Audio Clips',
  'clip.slice.grooveBtn': 'Extract MIDI Groove',
  'clip.slice.running': 'Analyzing transients…',
  'clip.slice.frozenHint': 'Track is frozen. Unfreeze before transient slicing.',
  'clip.slice.noneFound': 'No transients detected; try raising sensitivity or lowering min gap',
  'clip.slice.toastSplit': 'Sliced audio at transients ({count} clips created)',
  'clip.slice.toastGroove': 'Extracted {count} drum hits into a transparent MIDI drum track',

  // M8.3 Project templates & crash recovery
  'menu.newFromTemplate': 'New From Template…',
  'templates.title': 'Project Templates',
  'templates.subtitle': 'Pick a ready-to-play transparent arrangement or mix template',
  'templates.projectName': 'Project Name (Optional)',
  'templates.projectNamePlaceholder': 'Leave empty for template default',
  'templates.loading': 'Loading project templates…',
  'templates.empty': 'No project templates available',
  'templates.create': 'Create Project',
  'templates.creating': 'Creating project…',
  'templates.close': 'Close',
  'templates.meta': '{bpm} BPM · {num}/{den} · {tracks} tracks · {buses} buses',
  'templates.cat.starter': 'Starter',
  'templates.cat.electronic': 'Electronic',
  'templates.cat.lofi': 'Lo-Fi',
  'templates.cat.mixing': 'Mixing',
  'templates.toastCreated': 'Created "{name}" from template ({tracks} tracks, {bpm} BPM)',
  'recovery.bannerTitle': 'Unsaved Crash Recovery Snapshot Found',
  'recovery.bannerDetail': 'Project "{name}" · Rev #{revision} · Saved at {time}',
  'recovery.recover': 'Recover',
  'recovery.recovering': 'Recovering…',
  'recovery.discard': 'Discard',
  'recovery.toastRecovered': 'Recovered autosaved project "{name}"',
  'recovery.toastDiscarded': 'Discarded crash recovery snapshot',
};
