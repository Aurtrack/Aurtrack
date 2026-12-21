// 工程文件、归档导入导出、音频导入与离线渲染等复合业务动作，减轻主状态仓库体积。

import {
  dawApi,
  type NormalizeMode,
  type RenderWavResultDto,
  type WavBitDepth,
} from '../api';
import type { DesktopBootstrapDto, ProjectSnapshotDto, TrackDto } from '../bindings';
import type { I18nKey } from '../i18n';
import { frameToTick, ticksPerBar } from '../math/timelineMath';
import { isAudioTrack } from './dawHelpers';

export interface DawOpsContext {
  getBootstrap: () => DesktopBootstrapDto | null;
  getProject: () => ProjectSnapshotDto | null;
  getSelectedTrack: () => TrackDto | null;
  t: (key: I18nKey, params?: Record<string, string | number>) => string;
  showToast: (text: string, kind?: 'info' | 'success' | 'error') => void;
  runCommand: <T = Record<string, unknown>>(
    cmd: string,
    args?: Record<string, unknown>,
    options?: { gestureId?: string | null; silent?: boolean },
  ) => Promise<T | null>;
  createTrack: (kind: 'midi' | 'audio') => Promise<string | null>;
  createClip: (trackId: string, startTick: number, durationTick: number, assetId?: string) => Promise<void>;
  clearWaveforms: () => void;
  setRenderReport: (report: RenderWavResultDto | null) => void;
}

export async function opNewProject(ctx: DawOpsContext, name: string): Promise<void> {
  const trimmed = name.trim() || ctx.t('transport.defaultNewName');
  const ok = await ctx.runCommand('project.create', { name: trimmed });
  if (ok) {
    ctx.clearWaveforms();
    ctx.setRenderReport(null);
  }
}

export async function opOpenProjectFolder(ctx: DawOpsContext): Promise<void> {
  const dir = await dawApi.pickProjectFolder(false).catch(() => null);
  if (!dir) return;
  const ok = await ctx.runCommand('project.open', { dir });
  if (ok) ctx.clearWaveforms();
}

export async function opSaveProject(ctx: DawOpsContext, saveAs = false): Promise<void> {
  let dir = saveAs ? null : (ctx.getBootstrap()?.project_dir ?? null);
  if (!dir) {
    dir = await dawApi.pickProjectFolder(true).catch(() => null);
    if (!dir) return;
  }
  const ok = await ctx.runCommand('project.save', { dir });
  if (ok) ctx.showToast(ctx.t('toast.saved'), 'success');
}

export async function opExportArchive(ctx: DawOpsContext): Promise<void> {
  let dir = ctx.getBootstrap()?.project_dir ?? null;
  if (!dir) {
    dir = await dawApi.pickProjectFolder(true).catch(() => null);
    if (!dir) return;
    const saved = await ctx.runCommand('project.save', { dir });
    if (!saved) return;
  }
  const archivePath = await dawApi.pickArchivePath(true).catch(() => null);
  if (!archivePath) return;
  const ok = await ctx.runCommand('project.export_archive', {
    archive_path: archivePath,
    project_dir: dir,
  });
  if (ok) ctx.showToast(ctx.t('toast.archiveExported'), 'success');
}

export async function opImportArchive(ctx: DawOpsContext): Promise<void> {
  const archivePath = await dawApi.pickArchivePath(false).catch(() => null);
  if (!archivePath) return;
  const targetDir = await dawApi.pickProjectFolder(true).catch(() => null);
  if (!targetDir) return;
  const ok = await ctx.runCommand('project.import_archive', {
    archive_path: archivePath,
    target_dir: targetDir,
    open: true,
  });
  if (ok) {
    ctx.clearWaveforms();
    ctx.showToast(ctx.t('toast.archiveImported'), 'success');
  }
}

export async function opImportAudioFile(ctx: DawOpsContext): Promise<void> {
  const sourcePath = await dawApi.pickAudioFile().catch(() => null);
  if (!sourcePath) return;
  const imported = await ctx.runCommand<{
    asset_id: string;
    name: string;
    frames: number;
    sample_rate: number;
  }>('media.import', { source_path: sourcePath });
  const project = ctx.getProject();
  if (!imported?.asset_id || !project) return;

  const selTrack = ctx.getSelectedTrack();
  let audioTrackId = isAudioTrack(selTrack) ? selTrack?.id ?? null : null;
  if (!audioTrackId) {
    audioTrackId = project.tracks.find((track) => isAudioTrack(track))?.id ?? null;
  }
  if (!audioTrackId) {
    audioTrackId = await ctx.createTrack('audio');
  }
  const latestProj = ctx.getProject();
  if (!audioTrackId || !latestProj) return;

  const barTicks = ticksPerBar(latestProj.time_sig_num, latestProj.time_sig_den);
  const clipDuration = Math.max(
    barTicks,
    frameToTick(imported.frames, latestProj.tempo_bpm, imported.sample_rate),
  );
  await ctx.createClip(audioTrackId, 0, clipDuration, imported.asset_id);
  ctx.showToast(ctx.t('toast.audioImported', { name: imported.name }), 'success');
}

export async function opRenderWav(
  ctx: DawOpsContext,
  args: {
    output_path: string;
    start_tick?: number;
    end_tick?: number;
    sample_rate?: number;
    bit_depth?: WavBitDepth;
    normalize_mode?: NormalizeMode;
    normalize_target_db?: number;
    analyze: boolean;
  },
): Promise<RenderWavResultDto | null> {
  const data = await ctx.runCommand<RenderWavResultDto>('render.wav', args);
  if (data) {
    ctx.setRenderReport(data);
    ctx.showToast(ctx.t('toast.wavExported'), 'success');
  }
  return data;
}
