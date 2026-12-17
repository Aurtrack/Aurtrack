import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dawApi } from '../api';
import type { UserPresetDto } from '../bindings';
import { createDemoBootstrap } from '../demoFallback';
import { createEmptyUiLayoutFile, parseUiLayoutFile } from '../nodes/types';
import { daw } from '../stores/daw.svelte';
import { nodeEditor } from '../stores/nodeEditor.svelte';
import { presetsStore } from '../stores/presets.svelte';

function makeUserPreset(patch: Partial<UserPresetDto> = {}): UserPresetDto {
  return {
    path: 'C:/presets/warm_pad.aurpreset',
    name: 'Warm Pad',
    description: 'Lush stereo pad',
    author: 'Aurtrack',
    tags: ['pad', 'synth'],
    is_instrument: true,
    node_count: 12,
    group_count: 2,
    has_repeat_zone: true,
    has_samples: false,
    ...patch,
  };
}

beforeEach(() => {
  presetsStore.modalOpen = false;
  presetsStore.userPresets = [];
  presetsStore.presetDir = null;
  presetsStore.loading = false;
  presetsStore.busy = false;
  daw.bootstrap = createDemoBootstrap();
  daw.selectedTrackId = 'trk-demo-piano';
  daw.selectedBusId = 'bus-reverb-aux';
  daw.deviceTarget = 'track';
  daw.toast = null;
  daw.locale = 'en';
  nodeEditor.disposeTimers();
  nodeEditor.layoutFile = createEmptyUiLayoutFile();
});

afterEach(() => {
  nodeEditor.disposeTimers();
  vi.restoreAllMocks();
});

describe('preset IPC preview fallbacks', () => {
  it('returns safe empty defaults outside Tauri runtime', async () => {
    expect(await dawApi.pickPresetPath(true, 'lead.aurpreset')).toBeNull();
    expect(await dawApi.listUserPresets()).toEqual([]);
    expect(await dawApi.getPresetDirectory()).toBeNull();
  });
});

describe('PresetsStore', () => {
  it('refreshes preset directory and user presets when opened', async () => {
    const sample = makeUserPreset();
    vi.spyOn(dawApi, 'getPresetDirectory').mockResolvedValue('C:/presets');
    vi.spyOn(dawApi, 'listUserPresets').mockResolvedValue([sample]);

    await presetsStore.refresh();
    expect(presetsStore.presetDir).toBe('C:/presets');
    expect(presetsStore.userPresets).toEqual([sample]);
    expect(presetsStore.loading).toBe(false);
  });

  it('exports group preset with unsaved layout and omits empty layout for backend fallback', async () => {
    const pickSpy = vi.spyOn(dawApi, 'pickPresetPath').mockResolvedValue('C:/presets/Piano.aurpreset');
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValue({
      group_id: 'preset.piano.transparent',
      output_path: 'C:/presets/Piano.aurpreset',
      group_count: 2,
      asset_count: 1,
      total_bytes: 4096,
      has_ui_layout: true,
    });

    // Empty in-memory layout -> omit ui_layout_json so backend can read on-disk ui_layout.json.
    const okEmpty = await presetsStore.exportGroupPreset('preset.piano.transparent', {
      deviceId: 'dev-demo-piano',
      defaultName: 'Piano',
    });
    expect(okEmpty).toBe(true);
    expect(pickSpy).toHaveBeenCalledWith(true, 'Piano.aurpreset');
    expect(cmdSpy).toHaveBeenLastCalledWith(
      'preset.export',
      {
        group_id: 'preset.piano.transparent',
        device_id: 'dev-demo-piano',
        output_path: 'C:/presets/Piano.aurpreset',
        include_samples: true,
        ui_layout_json: undefined,
      },
      { skipRefresh: true },
    );

    // Populated in-memory layout -> serialized and forwarded.
    nodeEditor.layoutFile = {
      version: 1,
      groups: { 'preset.piano.transparent': { nodes: { in: { x: 42, y: 84 } } } },
    };
    const okWithLayout = await presetsStore.exportGroupPreset('preset.piano.transparent');
    expect(okWithLayout).toBe(true);
    expect(pickSpy).toHaveBeenLastCalledWith(true, 'preset.piano.transparent.aurpreset');
    const lastArgs = cmdSpy.mock.calls[1]?.[1] as { ui_layout_json?: string };
    expect(typeof lastArgs.ui_layout_json).toBe('string');
    expect(parseUiLayoutFile(lastArgs.ui_layout_json!).groups['preset.piano.transparent']?.nodes.in).toEqual({
      x: 42,
      y: 84,
    });
    expect(daw.toast?.kind).toBe('success');
    expect(daw.toast?.text).toContain('2');
    expect(daw.toast?.text).toContain('1');
  });

  it('aborts export and import cleanly when picker is cancelled', async () => {
    vi.spyOn(dawApi, 'pickPresetPath').mockResolvedValue(null);
    const cmdSpy = vi.spyOn(daw, 'runCommand');
    expect(await presetsStore.exportGroupPreset('preset.fx.gain')).toBe(false);
    expect(await presetsStore.importPresetFile()).toBe(false);
    expect(cmdSpy).not.toHaveBeenCalled();
  });

  it('imports preset, merges sanitized ui_layout_json, and appends warnings to toast', async () => {
    nodeEditor.layoutFile = {
      version: 1,
      groups: { existing: { nodes: { a: { x: 1, y: 2 } } } },
    };
    const rawLayout =
      '{"version":1,"groups":{"imported_pad":{"nodes":{"osc":{"x":120,"y":60}}},"__proto__":{"nodes":{"bad":{"x":9,"y":9}}}}}';
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValue({
      root_group_id: 'imported_pad',
      original_root_group_id: 'imported_pad',
      name: 'Warm Pad',
      is_instrument: true,
      group_count: 1,
      asset_count: 0,
      mounted_device_id: 'dev-new-1',
      ui_layout_json: rawLayout,
      warnings: ['Renamed colliding group'],
    });

    const ok = await presetsStore.importPresetFile('C:/presets/warm_pad.aurpreset', true);
    expect(ok).toBe(true);
    expect(cmdSpy).toHaveBeenCalledWith('preset.import', {
      archive_path: 'C:/presets/warm_pad.aurpreset',
      mount_target_id: 'trk-demo-piano',
    });
    expect(nodeEditor.layoutFile.groups.existing?.nodes.a).toEqual({ x: 1, y: 2 });
    expect(nodeEditor.layoutFile.groups.imported_pad?.nodes.osc).toEqual({ x: 120, y: 60 });
    expect(Object.prototype.hasOwnProperty.call(nodeEditor.layoutFile.groups, '__proto__')).toBe(false);
    expect(daw.toast?.kind).toBe('success');
    expect(daw.toast?.text).toContain('Warm Pad');
    expect(daw.toast?.text).toContain('Renamed colliding group');
  });

  it('mounts existing groups with track_id or bus_id matching DeviceAddGroupArgs', async () => {
    const cmdSpy = vi.spyOn(daw, 'runCommand').mockResolvedValue({ device_id: 'dev-1' });
    expect(await presetsStore.mountExistingGroup('preset.synth.basic', 'Basic Synth')).toBe(true);
    expect(cmdSpy).toHaveBeenLastCalledWith('device.add_group', {
      track_id: 'trk-demo-piano',
      group_id: 'preset.synth.basic',
    });

    daw.deviceTarget = 'bus';
    expect(await presetsStore.mountExistingGroup('preset.fx.delay')).toBe(true);
    expect(cmdSpy).toHaveBeenLastCalledWith('device.add_group', {
      bus_id: 'bus-reverb-aux',
      group_id: 'preset.fx.delay',
    });

    daw.selectedTrackId = null;
    daw.selectedBusId = null;
    expect(await presetsStore.mountExistingGroup('preset.fx.gain')).toBe(false);
    expect(daw.toast?.kind).toBe('info');
  });
});
