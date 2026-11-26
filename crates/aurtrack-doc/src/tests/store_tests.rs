use std::fs::{self, File};
use std::io::Write;

use aurtrack_core::{AssetId, ClipId, SampleRate, TICKS_PER_QUARTER, Tick, TrackId};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::{
    CACHE_DIR_NAME, Clip, DocError, MEDIA_DIR_NAME, MediaAsset, PROJECT_FILE_NAME, Project, Track,
    TrackKind, export_archive, import_archive, import_media_bytes, load_folder, resolve_media_path,
    save_folder,
};

use super::{TempDir, TestResult, build_rich_project};

#[test]
fn folder_save_and_load_round_trip_is_atomic_and_creates_layout() -> TestResult {
    let temp = TempDir::new("folder-roundtrip")?;
    let project_dir = temp.path().join("MySong.aurtrack");
    let mut project = build_rich_project()?;

    save_folder(&project, &project_dir)?;
    assert!(project_dir.join(PROJECT_FILE_NAME).is_file());
    assert!(project_dir.join(MEDIA_DIR_NAME).is_dir());
    assert!(project_dir.join(CACHE_DIR_NAME).is_dir());

    let loaded = load_folder(&project_dir)?;
    assert_eq!(loaded, project);

    // 二次覆盖保存后应保持原子更新且不残留临时文件。
    project.name = "更新后的工程名".to_owned();
    save_folder(&project, &project_dir)?;
    let reloaded = load_folder(&project_dir)?;
    assert_eq!(reloaded, project);

    for entry in fs::read_dir(&project_dir)? {
        let name = entry?.file_name();
        let text = name.to_string_lossy();
        assert!(
            !text.contains(".tmp."),
            "原子保存后不应残留临时文件：{text}"
        );
    }

    // 非法工程在写入前即被拦截，不污染磁盘。
    let invalid_dir = temp.path().join("Invalid.aurtrack");
    let invalid = Project::new("非法").with_length_bars(0);
    assert!(matches!(
        save_folder(&invalid, &invalid_dir),
        Err(DocError::Validation(_))
    ));
    assert!(!invalid_dir.exists());
    Ok(())
}

#[test]
fn import_media_bytes_deduplicates_by_blake3_hash() -> TestResult {
    let temp = TempDir::new("media-dedup")?;
    let project_dir = temp.path().join("Dedup.aurtrack");
    let mut project = Project::new("去重测试");

    let payload_a = b"RIFF-fake-wav-content-alpha";
    let payload_b = b"RIFF-fake-wav-content-beta";

    let id1 = import_media_bytes(
        &mut project,
        &project_dir,
        "底鼓 A",
        "WAV",
        payload_a,
        SampleRate::DEFAULT,
        24_000,
        2,
    )?;
    let id2 = import_media_bytes(
        &mut project,
        &project_dir,
        "底鼓 A 副本",
        ".wav",
        payload_a,
        SampleRate::DEFAULT,
        24_000,
        2,
    )?;
    assert_eq!(id1, id2);
    assert_eq!(project.assets.len(), 1);

    let id3 = import_media_bytes(
        &mut project,
        &project_dir,
        "军鼓 B",
        "flac",
        payload_b,
        SampleRate::DEFAULT,
        12_000,
        2,
    )?;
    assert_ne!(id1, id3);
    assert_eq!(project.assets.len(), 2);

    let Some(asset_a) = project.assets.get(&id1) else {
        panic!("缺少已导入的素材 A");
    };
    let expected_hash = blake3::hash(payload_a).to_hex().to_string();
    assert_eq!(asset_a.blake3, expected_hash);
    assert_eq!(asset_a.relative_path, format!("media/{expected_hash}.wav"));

    let resolved = resolve_media_path(&project_dir, asset_a)?;
    assert_eq!(fs::read(&resolved)?, payload_a);

    // 恶意扩展名必须被拒绝。
    let bad_ext = import_media_bytes(
        &mut project,
        &project_dir,
        "非法扩展名",
        "../evil",
        payload_a,
        SampleRate::DEFAULT,
        1024,
        2,
    );
    assert!(matches!(bad_ext, Err(DocError::PathTraversal(_))));
    Ok(())
}

#[test]
fn resolve_media_path_blocks_traversal_attacks() -> TestResult {
    let temp = TempDir::new("path-traversal")?;
    let project_dir = temp.path().join("Safe.aurtrack");
    fs::create_dir_all(project_dir.join(MEDIA_DIR_NAME))?;

    let malicious_paths = [
        "../secret.wav",
        "media/../../secret.wav",
        "media\\..\\..\\secret.wav",
        "/etc/passwd",
        "\\Windows\\win.ini",
        "C:\\Windows\\win.ini",
        "C:evil.wav",
        "",
        ".",
        "media/a\0b.wav",
    ];

    for bad in malicious_paths {
        let asset = MediaAsset::new(
            AssetId::generate(),
            "恶意素材",
            bad,
            "0000",
            SampleRate::DEFAULT,
            100,
            2,
        );
        assert!(
            matches!(
                resolve_media_path(&project_dir, &asset),
                Err(DocError::PathTraversal(_))
            ),
            "非法路径未被拦截：{bad:?}"
        );
    }
    Ok(())
}

#[test]
fn export_and_import_archive_round_trip_excludes_cache() -> TestResult {
    let temp = TempDir::new("archive-roundtrip")?;
    let source_dir = temp.path().join("Source.aurtrack");
    let archive_path = temp.path().join("exports").join("Source.aurtrack.zip");
    let restored_dir = temp.path().join("Restored.aurtrack");

    let mut project = Project::new("归档往返");
    let sample_bytes = b"simulated-pcm-audio-data-for-archive";
    let asset_id = import_media_bytes(
        &mut project,
        &source_dir,
        "人声片段",
        "wav",
        sample_bytes,
        SampleRate::DEFAULT,
        48_000,
        2,
    )?;
    project = project.with_track(
        Track::new(TrackId::generate(), "人声", TrackKind::Audio).with_clip(Clip::new_audio(
            ClipId::generate(),
            "主歌",
            Tick::ZERO,
            Tick(TICKS_PER_QUARTER * 4),
            asset_id.clone(),
        )),
    );
    save_folder(&project, &source_dir)?;

    // 在 cache/ 中写入可重建的波形峰值缓存，确认归档导出时会被明确排除。
    let cache_file = source_dir.join(CACHE_DIR_NAME).join("waveform.peaks");
    fs::write(&cache_file, b"rebuildable-cache-payload")?;

    export_archive(&source_dir, &archive_path)?;
    assert!(archive_path.is_file());

    // 核查 ZIP 内部条目仅含 `project.json` 与 `media/...`，不含 `cache/`。
    let zip_file = File::open(&archive_path)?;
    let mut reader = ZipArchive::new(zip_file)?;
    let mut entry_names = Vec::new();
    for idx in 0..reader.len() {
        entry_names.push(reader.by_index(idx)?.name()?.into_owned());
    }
    assert!(entry_names.iter().any(|name| name == PROJECT_FILE_NAME));
    assert!(entry_names.iter().any(|name| name.starts_with("media/")));
    assert!(
        entry_names.iter().all(|name| !name.starts_with("cache/")),
        "归档中不应包含 cache/ 文件：{entry_names:?}"
    );
    drop(reader);

    let restored = import_archive(&archive_path, &restored_dir)?;
    assert_eq!(restored, project);
    assert!(restored_dir.join(CACHE_DIR_NAME).is_dir());
    assert!(
        !restored_dir
            .join(CACHE_DIR_NAME)
            .join("waveform.peaks")
            .exists()
    );

    let Some(restored_asset) = restored.assets.get(&asset_id) else {
        panic!("解包后缺少媒体素材记录");
    };
    let restored_media_path = resolve_media_path(&restored_dir, restored_asset)?;
    assert_eq!(fs::read(&restored_media_path)?, sample_bytes);
    Ok(())
}

#[test]
fn export_archive_fails_when_declared_media_file_is_missing() -> TestResult {
    let temp = TempDir::new("missing-media")?;
    let source_dir = temp.path().join("Broken.aurtrack");
    let archive_path = temp.path().join("Broken.aurtrack.zip");

    let mut project = Project::new("缺失文件");
    let asset_id = import_media_bytes(
        &mut project,
        &source_dir,
        "丢失采样",
        "wav",
        b"temp-audio",
        SampleRate::DEFAULT,
        1024,
        2,
    )?;
    save_folder(&project, &source_dir)?;

    let Some(asset) = project.assets.get(&asset_id) else {
        panic!("缺少已登记素材");
    };
    fs::remove_file(resolve_media_path(&source_dir, asset)?)?;

    assert!(matches!(
        export_archive(&source_dir, &archive_path),
        Err(DocError::MissingMediaFile { .. })
    ));
    assert!(!archive_path.exists());
    Ok(())
}

#[test]
fn import_archive_blocks_zip_slip_attacks_without_partial_extraction() -> TestResult {
    let temp = TempDir::new("zip-slip")?;
    let valid_json = serde_json::to_vec(&Project::new("诱饵工程"))?;
    let attack_entries = [
        "../escape.txt",
        "media/../../escape.txt",
        "cache/../../escape.txt",
        "media\\..\\..\\escape.txt",
    ];

    for (idx, malicious_name) in attack_entries.iter().enumerate() {
        let zip_path = temp.path().join(format!("attack-{idx}.zip"));
        let target_dir = temp.path().join(format!("extract-{idx}"));

        let file = File::create(&zip_path)?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default();

        writer.start_file(PROJECT_FILE_NAME, options)?;
        writer.write_all(&valid_json)?;

        writer.start_file(*malicious_name, options)?;
        writer.write_all(b"evil-payload")?;
        let finished = writer.finish()?;
        drop(finished);

        let result = import_archive(&zip_path, &target_dir);
        assert!(
            matches!(result, Err(DocError::PathTraversal(_))),
            "Zip Slip 攻击条目未被拦截：{malicious_name}"
        );
        // 全量预扫失败后不得向目标目录落盘，也不得越界写出 escape.txt。
        assert!(!target_dir.exists());
        assert!(!temp.path().join("escape.txt").exists());
    }
    Ok(())
}
