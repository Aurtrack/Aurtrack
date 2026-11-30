use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use aurtrack_core::{ClipId, SampleRate, TICKS_PER_QUARTER, Tick, TrackId};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::{
    CACHE_DIR_NAME, Clip, DocError, MAX_UI_LAYOUT_BYTES, PROJECT_FILE_NAME, Project, Track,
    TrackKind, UI_LAYOUT_FILE_NAME, export_archive, import_archive, import_media_bytes,
    load_folder, load_ui_layout, save_folder, save_ui_layout,
};

use super::{BoxError, TempDir, TestResult};

#[test]
fn load_ui_layout_returns_none_when_missing() -> TestResult {
    let temp = TempDir::new("ui-layout-missing")?;
    let missing_dir = temp.path().join("NotCreated.aurtrack");
    assert_eq!(load_ui_layout(&missing_dir)?, None);

    let project_dir = temp.path().join("Plain.aurtrack");
    let project = Project::new("无界面边车工程");
    save_folder(&project, &project_dir)?;
    assert_eq!(load_ui_layout(&project_dir)?, None);
    Ok(())
}

#[test]
fn save_and_load_ui_layout_round_trip() -> TestResult {
    let temp = TempDir::new("ui-layout-roundtrip")?;
    let project_dir = temp.path().join("WithLayout.aurtrack");
    let project = Project::new("含界面布局工程");
    save_folder(&project, &project_dir)?;

    let initial_layout = r#"{
  "version": 1,
  "timeline": { "zoom_x": 1.75, "scroll_x": 120 },
  "panels": { "mixer_open": true, "inspector_width": 280 },
  "tracks": { "trk-lead": { "height": 96, "collapsed": false } }
}"#;
    save_ui_layout(&project_dir, initial_layout)?;
    assert!(project_dir.join(UI_LAYOUT_FILE_NAME).is_file());
    assert_eq!(
        load_ui_layout(&project_dir)?,
        Some(initial_layout.to_owned())
    );

    // 二次覆盖写入应保持原子替换且不残留临时文件。
    let updated_layout = r#"{"version":1,"timeline":{"zoom_x":2.5,"scroll_x":480}}"#;
    save_ui_layout(&project_dir, updated_layout)?;
    assert_eq!(
        load_ui_layout(&project_dir)?,
        Some(updated_layout.to_owned())
    );
    assert_eq!(load_folder(&project_dir)?, project);

    for entry in fs::read_dir(&project_dir)? {
        let name = entry?.file_name();
        let text = name.to_string_lossy();
        assert!(
            !text.contains(".tmp."),
            "原子保存 ui_layout.json 后不应残留临时文件：{text}"
        );
    }
    Ok(())
}

#[test]
fn save_and_load_ui_layout_reject_malformed_empty_and_oversized_payloads() -> TestResult {
    let temp = TempDir::new("ui-layout-invalid")?;
    let project_dir = temp.path().join("InvalidLayout.aurtrack");
    fs::create_dir_all(&project_dir)?;

    // 空字符串与纯空白必须被拒绝。
    assert!(matches!(
        save_ui_layout(&project_dir, ""),
        Err(DocError::Validation(_))
    ));
    assert!(matches!(
        save_ui_layout(&project_dir, "   \r\n\t  "),
        Err(DocError::Validation(_))
    ));

    // 非法 JSON 必须被拒绝。
    assert!(matches!(
        save_ui_layout(&project_dir, "{invalid-json"),
        Err(DocError::Json(_))
    ));

    // 超过 MAX_UI_LAYOUT_BYTES（4 MiB）的合法 JSON 载荷必须被拒绝。
    let oversized = format!("\"{}\"", "a".repeat(MAX_UI_LAYOUT_BYTES - 1));
    assert_eq!(oversized.len(), MAX_UI_LAYOUT_BYTES + 1);
    assert!(matches!(
        save_ui_layout(&project_dir, &oversized),
        Err(DocError::Validation(_))
    ));
    assert!(!project_dir.join(UI_LAYOUT_FILE_NAME).exists());

    // 直接在磁盘篡改出非法 JSON 与超大文件时，读取路径同样必须拦截。
    let layout_path = project_dir.join(UI_LAYOUT_FILE_NAME);
    fs::write(&layout_path, "{corrupted")?;
    assert!(matches!(
        load_ui_layout(&project_dir),
        Err(DocError::Json(_))
    ));

    fs::write(&layout_path, oversized.as_bytes())?;
    assert!(matches!(
        load_ui_layout(&project_dir),
        Err(DocError::Validation(_))
    ));

    // 若 ui_layout.json 意外是一个目录，读取必须拒绝。
    fs::remove_file(&layout_path)?;
    fs::create_dir(&layout_path)?;
    assert!(matches!(
        load_ui_layout(&project_dir),
        Err(DocError::Validation(_))
    ));
    Ok(())
}

#[test]
fn export_and_import_archive_preserves_ui_layout_in_deterministic_order() -> TestResult {
    let temp = TempDir::new("archive-ui-layout")?;
    let source_dir = temp.path().join("Source.aurtrack");
    let archive_path = temp.path().join("Source.aurtrack.zip");
    let restored_dir = temp.path().join("Restored.aurtrack");

    let mut project = Project::new("归档含界面布局");
    let sample_bytes = b"simulated-wav-for-ui-layout-archive";
    let asset_id = import_media_bytes(
        &mut project,
        &source_dir,
        "铺底采样",
        "wav",
        sample_bytes,
        SampleRate::DEFAULT,
        48_000,
        2,
    )?;
    project = project.with_track(
        Track::new(TrackId::generate(), "铺底", TrackKind::Audio).with_clip(Clip::new_audio(
            ClipId::generate(),
            "采样片段",
            Tick::ZERO,
            Tick(TICKS_PER_QUARTER * 4),
            asset_id,
        )),
    );
    save_folder(&project, &source_dir)?;

    let layout_json = r#"{"version":1,"node_positions":{"nde-1":[120,240]},"zoom":1.25}"#;
    save_ui_layout(&source_dir, layout_json)?;
    fs::write(
        source_dir.join(CACHE_DIR_NAME).join("peaks.bin"),
        b"rebuildable-cache",
    )?;

    export_archive(&source_dir, &archive_path)?;

    // 核查条目顺序：project.json -> ui_layout.json -> media/...，且不包含 cache/。
    let zip_file = File::open(&archive_path)?;
    let mut reader = ZipArchive::new(zip_file)?;
    let mut entry_names = Vec::new();
    for idx in 0..reader.len() {
        entry_names.push(reader.by_index(idx)?.name()?.into_owned());
    }
    drop(reader);

    assert!(entry_names.len() >= 3, "归档条目不足：{entry_names:?}");
    assert_eq!(entry_names[0], PROJECT_FILE_NAME);
    assert_eq!(entry_names[1], UI_LAYOUT_FILE_NAME);
    assert!(entry_names[2].starts_with("media/"));
    assert!(
        entry_names.iter().all(|name| !name.starts_with("cache/")),
        "归档中不应包含 cache/：{entry_names:?}"
    );

    let restored = import_archive(&archive_path, &restored_dir)?;
    assert_eq!(restored, project);
    assert_eq!(load_ui_layout(&restored_dir)?, Some(layout_json.to_owned()));
    Ok(())
}

#[test]
fn export_and_import_archive_works_when_ui_layout_is_absent() -> TestResult {
    let temp = TempDir::new("archive-no-ui-layout")?;
    let source_dir = temp.path().join("NoLayout.aurtrack");
    let archive_path = temp.path().join("NoLayout.aurtrack.zip");
    let restored_dir = temp.path().join("RestoredNoLayout.aurtrack");

    let project = Project::new("无边车归档");
    save_folder(&project, &source_dir)?;
    assert!(!source_dir.join(UI_LAYOUT_FILE_NAME).exists());

    export_archive(&source_dir, &archive_path)?;

    let zip_file = File::open(&archive_path)?;
    let mut reader = ZipArchive::new(zip_file)?;
    let mut entry_names = Vec::new();
    for idx in 0..reader.len() {
        entry_names.push(reader.by_index(idx)?.name()?.into_owned());
    }
    drop(reader);

    assert_eq!(entry_names, vec![PROJECT_FILE_NAME.to_owned()]);

    let restored = import_archive(&archive_path, &restored_dir)?;
    assert_eq!(restored, project);
    assert_eq!(load_ui_layout(&restored_dir)?, None);
    Ok(())
}

#[test]
fn export_archive_rejects_symlink_ui_layout() -> TestResult {
    let temp = TempDir::new("export-symlink-ui-layout")?;
    let source_dir = temp.path().join("Symlink.aurtrack");
    let archive_path = temp.path().join("Symlink.aurtrack.zip");
    let external_file = temp.path().join("outside-secret.json");
    let external_dir = temp.path().join("outside-dir");
    fs::write(&external_file, r#"{"secret":true}"#)?;
    fs::create_dir_all(&external_dir)?;

    let project = Project::new("符号链接拦截测试");
    save_folder(&project, &source_dir)?;

    let layout_link = source_dir.join(UI_LAYOUT_FILE_NAME);
    let created_dir_junction =
        create_ui_layout_symlink(&external_file, &external_dir, &layout_link)?;

    assert!(
        fs::symlink_metadata(&layout_link)?.file_type().is_symlink(),
        "测试前置条件失败：未能创建系统可识别的符号链接/重解析点"
    );

    let load_result = load_ui_layout(&source_dir);
    let export_result = export_archive(&source_dir, &archive_path);

    if created_dir_junction {
        let _ = fs::remove_dir(&layout_link);
    } else {
        let _ = fs::remove_file(&layout_link);
    }

    assert!(
        matches!(load_result, Err(DocError::PathTraversal(_))),
        "读取符号链接 ui_layout.json 必须被拒绝：{load_result:?}"
    );
    assert!(
        matches!(export_result, Err(DocError::PathTraversal(_))),
        "导出符号链接 ui_layout.json 必须被拒绝：{export_result:?}"
    );
    assert!(!archive_path.exists());
    Ok(())
}

#[test]
fn import_archive_rejects_symlink_or_invalid_ui_layout_and_skips_cache_ui_layout() -> TestResult {
    let temp = TempDir::new("import-ui-layout-security")?;
    let valid_project_json = serde_json::to_vec(&Project::new("归档校验"))?;

    // 1. 归档中的符号链接 ui_layout.json 必须被拦截，且不得留下部分解包目录。
    let symlink_zip = temp.path().join("symlink-layout.zip");
    let symlink_target = temp.path().join("extract-symlink");
    {
        let file = File::create(&symlink_zip)?;
        let mut writer = ZipWriter::new(file);
        writer.start_file(PROJECT_FILE_NAME, SimpleFileOptions::default())?;
        writer.write_all(&valid_project_json)?;
        writer.add_symlink(
            UI_LAYOUT_FILE_NAME,
            "/etc/passwd",
            SimpleFileOptions::default(),
        )?;
        let finished = writer.finish()?;
        drop(finished);
    }
    assert!(matches!(
        import_archive(&symlink_zip, &symlink_target),
        Err(DocError::PathTraversal(_))
    ));
    assert!(!symlink_target.exists());

    // 2. 归档中的损坏 JSON ui_layout.json 必须被拦截，且不得留下部分解包目录。
    let bad_json_zip = temp.path().join("bad-json-layout.zip");
    let bad_json_target = temp.path().join("extract-bad-json");
    write_custom_zip(
        &bad_json_zip,
        &valid_project_json,
        UI_LAYOUT_FILE_NAME,
        b"{broken",
        SimpleFileOptions::default(),
    )?;
    assert!(matches!(
        import_archive(&bad_json_zip, &bad_json_target),
        Err(DocError::Json(_))
    ));
    assert!(!bad_json_target.exists());

    // 3. 归档中的超大 ui_layout.json 必须被拦截，且不得留下部分解包目录。
    let oversized_zip = temp.path().join("oversized-layout.zip");
    let oversized_target = temp.path().join("extract-oversized");
    let oversized_payload = format!("\"{}\"", "a".repeat(MAX_UI_LAYOUT_BYTES - 1));
    write_custom_zip(
        &oversized_zip,
        &valid_project_json,
        UI_LAYOUT_FILE_NAME,
        oversized_payload.as_bytes(),
        SimpleFileOptions::default(),
    )?;
    assert!(matches!(
        import_archive(&oversized_zip, &oversized_target),
        Err(DocError::Validation(_))
    ));
    assert!(!oversized_target.exists());

    // 4. 归档中位于 cache/ 下的 ui_layout.json 应被忽略，不污染工程目录。
    let cache_zip = temp.path().join("cache-layout.zip");
    let cache_target = temp.path().join("extract-cache");
    write_custom_zip(
        &cache_zip,
        &valid_project_json,
        "cache/ui_layout.json",
        b"{ignored-in-cache",
        SimpleFileOptions::default(),
    )?;
    let imported = import_archive(&cache_zip, &cache_target)?;
    assert_eq!(imported.name, "归档校验");
    assert_eq!(load_ui_layout(&cache_target)?, None);
    assert!(
        !cache_target
            .join(CACHE_DIR_NAME)
            .join(UI_LAYOUT_FILE_NAME)
            .exists()
    );
    Ok(())
}

fn write_custom_zip(
    zip_path: &Path,
    project_json: &[u8],
    extra_entry: &str,
    extra_bytes: &[u8],
    extra_options: SimpleFileOptions,
) -> Result<(), BoxError> {
    let file = File::create(zip_path)?;
    let mut writer = ZipWriter::new(file);
    writer.start_file(PROJECT_FILE_NAME, SimpleFileOptions::default())?;
    writer.write_all(project_json)?;
    writer.start_file(extra_entry, extra_options)?;
    writer.write_all(extra_bytes)?;
    let finished = writer.finish()?;
    drop(finished);
    Ok(())
}

#[cfg(unix)]
fn create_ui_layout_symlink(
    external_file: &Path,
    _external_dir: &Path,
    link_path: &Path,
) -> Result<bool, BoxError> {
    std::os::unix::fs::symlink(external_file, link_path)?;
    Ok(false)
}

#[cfg(windows)]
fn create_ui_layout_symlink(
    external_file: &Path,
    external_dir: &Path,
    link_path: &Path,
) -> Result<bool, BoxError> {
    match std::os::windows::fs::symlink_file(external_file, link_path) {
        Ok(()) => Ok(false),
        // 无管理员权限且未开启开发者模式时（ERROR_PRIVILEGE_NOT_HELD = 1314），
        // 回退创建无需提权的 NTFS 目录联接（Rust 1.78+ 将其识别为 `is_symlink() == true`）。
        Err(err) if err.raw_os_error() == Some(1314) => {
            let output = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link_path)
                .arg(external_dir)
                .output()?;
            if !output.status.success() {
                return Err(format!("创建 NTFS 目录联接失败：{}", output.status).into());
            }
            Ok(true)
        },
        Err(err) => Err(err.into()),
    }
}
