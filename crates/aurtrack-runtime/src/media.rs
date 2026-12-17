use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use aurtrack_command::CommandError;
use aurtrack_command::args::MediaImportArgs;
use aurtrack_core::{AssetId, SampleRate};
use aurtrack_doc::{
    CACHE_DIR_NAME, MEDIA_DIR_NAME, MediaAsset, Project, import_media_bytes, resolve_media_path,
};
use aurtrack_engine::LoadedMediaBank;
use aurtrack_media::{ContentHash, DecodedAudio, WaveformPeaks, decode_bytes, decode_file};

use crate::{RuntimeError, WaveformTile};

/// 波形峰值缓存子目录名（位于工程 `cache/peaks/<blake3>.atpk`）。
pub(crate) const PEAKS_CACHE_SUBDIR: &str = "peaks";

/// 返回工程目录下波形峰值缓存目录（`<project_dir>/cache/peaks`）。
pub(crate) fn peaks_cache_dir(project_dir: &Path) -> PathBuf {
    project_dir.join(CACHE_DIR_NAME).join(PEAKS_CACHE_SUBDIR)
}

/// 已解码但尚未提交到工程文档的外部音频素材载荷。
pub(crate) struct DecodedImport {
    pub(crate) raw_bytes: Vec<u8>,
    pub(crate) ext: String,
    pub(crate) display_name: String,
    pub(crate) decoded: DecodedAudio,
    pub(crate) peaks: WaveformPeaks,
}

/// 媒体导入落地结果，供 `RuntimeSession` 原子提交文档并同步引擎与缓存。
pub(crate) struct CommittedMediaImport {
    pub(crate) asset: MediaAsset,
    pub(crate) decoded: DecodedAudio,
    pub(crate) peaks: WaveformPeaks,
    pub(crate) deduplicated: bool,
    pub(crate) next_project: Project,
    pub(crate) pending_bytes: Option<(String, Vec<u8>)>,
}

/// 读取源音频文件、解码为立体声 `f32` 并生成多级波形峰值（纯只读阶段，适用于 `dry_run`）。
pub(crate) fn decode_import_source(args: &MediaImportArgs) -> Result<DecodedImport, CommandError> {
    if args.source_path.trim().is_empty() {
        return Err(CommandError::InvalidArgs(
            "源音频文件路径不能为空".to_owned(),
        ));
    }
    let src_path = Path::new(&args.source_path);
    if !src_path.is_file() {
        return Err(CommandError::NotFound(format!(
            "源音频文件不存在：{}",
            src_path.display()
        )));
    }

    let raw_bytes = fs::read(src_path).map_err(|err| {
        CommandError::InternalError(format!(
            "读取源音频文件 `{}` 失败：{err}",
            src_path.display()
        ))
    })?;
    let ext = sanitize_audio_ext(src_path.extension().and_then(OsStr::to_str));
    let display_name = args
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                src_path
                    .file_name()
                    .and_then(OsStr::to_str)
                    .unwrap_or("audio")
                    .to_owned()
            },
            ToOwned::to_owned,
        );

    let decoded = decode_bytes(&raw_bytes, Some(&ext))
        .map_err(|err| CommandError::InternalError(err.to_string()))?;
    let peaks = WaveformPeaks::from_audio(&decoded)
        .map_err(|err| CommandError::InternalError(err.to_string()))?;

    Ok(DecodedImport {
        raw_bytes,
        ext,
        display_name,
        decoded,
        peaks,
    })
}

/// 在克隆的工程文档上登记媒体素材（按 `blake3` 自动去重），有 `project_dir` 时同步落盘与写 `.atpk` 缓存。
pub(crate) fn stage_media_import(
    project: &Project,
    project_dir: Option<&Path>,
    prepared: DecodedImport,
) -> Result<CommittedMediaImport, CommandError> {
    let hash_hex = prepared.decoded.hash.as_str().to_owned();
    let existing = project.find_asset_by_blake3(&hash_hex).cloned();
    let deduplicated = existing.is_some();
    let mut next_project = project.clone();
    let mut pending_bytes = None;

    let asset_id = if let Some(dir) = project_dir {
        let id = import_media_bytes(
            &mut next_project,
            dir,
            &prepared.display_name,
            &prepared.ext,
            &prepared.raw_bytes,
            prepared.decoded.sample_rate,
            prepared.decoded.frames() as u64,
            2,
        )?;
        let _ = prepared.peaks.save_to_cache(peaks_cache_dir(dir));
        id
    } else if let Some(existing_asset) = existing {
        pending_bytes = Some((existing_asset.relative_path.clone(), prepared.raw_bytes));
        existing_asset.id
    } else {
        let relative_path = format!("{MEDIA_DIR_NAME}/{hash_hex}.{}", prepared.ext);
        let id = AssetId::generate();
        let asset = MediaAsset::new(
            id.clone(),
            &prepared.display_name,
            &relative_path,
            &hash_hex,
            prepared.decoded.sample_rate,
            prepared.decoded.frames() as u64,
            2,
        );
        next_project.assets.insert(id.clone(), asset);
        pending_bytes = Some((relative_path, prepared.raw_bytes));
        id
    };

    let Some(asset) = next_project.assets.get(&asset_id).cloned() else {
        return Err(CommandError::InternalError(format!(
            "登记媒体素材 `{asset_id}` 后未能从工程表中检索到元数据"
        )));
    };

    Ok(CommittedMediaImport {
        asset,
        decoded: prepared.decoded,
        peaks: prepared.peaks,
        deduplicated,
        next_project,
        pending_bytes,
    })
}

/// 在 `project.open` 或 `project.import_archive` 后重载全部媒体素材并加载/重建 `.atpk` 波形缓存。
pub(crate) fn reload_project_media(
    project: &Project,
    project_dir: &Path,
) -> Result<(LoadedMediaBank, BTreeMap<AssetId, WaveformPeaks>), RuntimeError> {
    let mut bank = LoadedMediaBank::new(project.sample_rate);
    let mut peaks_map = BTreeMap::new();
    let peaks_dir = peaks_cache_dir(project_dir);

    for (asset_id, asset) in &project.assets {
        let full_path = resolve_media_path(project_dir, asset)?;
        let decoded = decode_file(&full_path)?;
        let expected_hash =
            ContentHash::new(&asset.blake3).unwrap_or_else(|_| decoded.hash.clone());
        let peaks = if let Ok(cached) = WaveformPeaks::load_from_cache(&peaks_dir, &expected_hash) {
            cached
        } else {
            let generated = WaveformPeaks::from_audio(&decoded)?;
            let _ = generated.save_to_cache(&peaks_dir);
            generated
        };
        peaks_map.insert(asset_id.clone(), peaks);
        bank.insert_decoded(asset_id.clone(), decoded)?;
    }

    Ok((bank, peaks_map))
}

/// 在 `project.save` / 另存为前将尚未落盘的媒体字节与旧目录媒体文件补齐到目标工程目录。
pub(crate) fn materialize_media_for_save(
    project: &Project,
    previous_dir: Option<&Path>,
    target_dir: &Path,
    pending_media: &BTreeMap<String, Vec<u8>>,
    waveform_cache: &BTreeMap<AssetId, WaveformPeaks>,
) -> Result<(), RuntimeError> {
    let peaks_dir = peaks_cache_dir(target_dir);
    for (asset_id, asset) in &project.assets {
        let dest_path = resolve_media_path(target_dir, asset)?;
        if !dest_path.exists() {
            if let Some(bytes) = pending_media.get(&asset.relative_path) {
                write_file_with_parents(&dest_path, bytes)?;
            } else if let Some(prev_dir) = previous_dir
                && prev_dir != target_dir
                && let Ok(src_path) = resolve_media_path(prev_dir, asset)
                && src_path.is_file()
            {
                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src_path, &dest_path)?;
            }
        }
        if let Some(peaks) = waveform_cache.get(asset_id) {
            let _ = peaks.save_to_cache(&peaks_dir);
        }
    }
    Ok(())
}

/// 基于当前内存媒体仓库按目标采样率构建对齐后的 `LoadedMediaBank`（零磁盘 I/O）。
pub(crate) fn resample_media_bank_for_rate(
    project: &Project,
    source_bank: &LoadedMediaBank,
    target_rate: SampleRate,
) -> Result<LoadedMediaBank, RuntimeError> {
    if source_bank.sample_rate() == target_rate {
        return Ok(source_bank.clone());
    }
    let mut aligned = LoadedMediaBank::new(target_rate);
    for asset_id in project.assets.keys() {
        if let Some(decoded) = source_bank.get(asset_id) {
            aligned.insert_decoded(asset_id.clone(), (**decoded).clone())?;
        }
    }
    Ok(aligned)
}

/// 按层级与桶区间切片返回波形瓦片；若内存缓存未命中则自动尝试磁盘 `.atpk` 或实时回算。
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_waveform_tile(
    asset_id: &AssetId,
    level_index: usize,
    start_bin: usize,
    count: usize,
    project: Option<&Project>,
    project_dir: Option<&Path>,
    media_bank: &LoadedMediaBank,
    waveform_cache: &mut BTreeMap<AssetId, WaveformPeaks>,
) -> Result<WaveformTile, RuntimeError> {
    let peaks = match waveform_cache.entry(asset_id.clone()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            let loaded = load_or_build_peaks(asset_id, project, project_dir, media_bank)?;
            entry.insert(loaded)
        },
    };
    if peaks.levels.is_empty() {
        return Err(RuntimeError::InvalidState(format!(
            "媒体素材 `{asset_id}` 的波形峰值缓存缺少有效层级"
        )));
    }

    let resolved_level = level_index.min(peaks.levels.len() - 1);
    let level = &peaks.levels[resolved_level];
    let total_bins = level.buckets();
    let clamped_start = start_bin.min(total_bins);
    let end_bin = clamped_start.saturating_add(count).min(total_bins);

    let left_slice = &level.left[clamped_start..end_bin];
    let right_slice = &level.right[clamped_start..end_bin];
    Ok(WaveformTile {
        asset_id: asset_id.clone(),
        level_index: resolved_level,
        samples_per_bin: level.frames_per_bucket,
        start_bin: clamped_start,
        total_bins,
        total_frames: peaks.total_frames,
        sample_rate: peaks.sample_rate.as_u32(),
        min_left: left_slice.iter().map(|pair| pair.min).collect(),
        max_left: left_slice.iter().map(|pair| pair.max).collect(),
        min_right: right_slice.iter().map(|pair| pair.min).collect(),
        max_right: right_slice.iter().map(|pair| pair.max).collect(),
    })
}

fn load_or_build_peaks(
    asset_id: &AssetId,
    project: Option<&Project>,
    project_dir: Option<&Path>,
    media_bank: &LoadedMediaBank,
) -> Result<WaveformPeaks, RuntimeError> {
    if let Some(asset) = project.and_then(|proj| proj.assets.get(asset_id))
        && let Some(dir) = project_dir
    {
        let peaks_dir = peaks_cache_dir(dir);
        if let Ok(expected_hash) = ContentHash::new(&asset.blake3)
            && let Ok(cached) = WaveformPeaks::load_from_cache(&peaks_dir, &expected_hash)
        {
            return Ok(cached);
        }
        if let Ok(full_path) = resolve_media_path(dir, asset)
            && full_path.is_file()
        {
            let decoded = decode_file(&full_path)?;
            let generated = WaveformPeaks::from_audio(&decoded)?;
            let _ = generated.save_to_cache(&peaks_dir);
            return Ok(generated);
        }
    }

    if let Some(decoded) = media_bank.get(asset_id) {
        return Ok(WaveformPeaks::from_audio(decoded)?);
    }

    Err(RuntimeError::NotFound(format!(
        "媒体素材 `{asset_id}` 不存在或尚未加载"
    )))
}

pub(crate) fn sanitize_audio_ext(ext: Option<&str>) -> String {
    let cleaned = ext
        .map(|raw| raw.trim().trim_start_matches('.'))
        .filter(|raw| {
            !raw.is_empty()
                && raw.len() <= 16
                && raw.as_bytes().iter().all(u8::is_ascii_alphanumeric)
        });
    cleaned.map_or_else(|| "wav".to_owned(), str::to_ascii_lowercase)
}

fn write_file_with_parents(dest: &Path, bytes: &[u8]) -> Result<(), RuntimeError> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(dest, bytes)?;
    Ok(())
}
