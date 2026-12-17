use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use aurtrack_core::{AssetId, GroupId, SampleRate};
use aurtrack_graph::PRESET_FX_GAIN;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::{
    DocError, MediaAsset, PRESET_FORMAT_VERSION, PRESET_MANIFEST_FILE_NAME, PresetExportOptions,
    PresetManifest, Project, export_preset, import_preset, inspect_preset_archive,
};

use super::{BoxError, TempDir, TestResult};

fn write_raw_zip(path: &Path, entries: &[(&str, &[u8])]) -> Result<(), BoxError> {
    let mut writer = ZipWriter::new(File::create(path)?);
    let opts = SimpleFileOptions::default();
    for &(name, bytes) in entries {
        writer.start_file(name, opts)?;
        writer.write_all(bytes)?;
    }
    drop(writer.finish()?);
    Ok(())
}

fn export_gain_manifest_bytes(dir: &Path) -> Result<Vec<u8>, BoxError> {
    let base = Project::new("基线");
    let path = dir.join("valid.aurpreset");
    let opts = PresetExportOptions::new(GroupId::new(PRESET_FX_GAIN)?);
    export_preset(&base, None, &BTreeMap::new(), &opts, &path)?;
    let mut archive = ZipArchive::new(File::open(&path)?)?;
    let mut buf = Vec::new();
    archive
        .by_name(PRESET_MANIFEST_FILE_NAME)?
        .read_to_end(&mut buf)?;
    Ok(buf)
}

#[test]
fn security_rejects_zip_slip_symlink_duplicate_and_extra_entries() -> TestResult {
    let temp = TempDir::new("preset-sec-entries")?;
    let valid = export_gain_manifest_bytes(temp.path())?;
    let mut target = Project::new("受保护");
    let snapshot = target.clone();
    let dir = temp.path().join("Protected.aurtrack");

    let slip = temp.path().join("slip.aurpreset");
    write_raw_zip(
        &slip,
        &[(PRESET_MANIFEST_FILE_NAME, &valid), ("../evil", b"x")],
    )?;
    assert!(matches!(
        import_preset(&slip, &mut target, Some(&dir)),
        Err(DocError::PathTraversal(_))
    ));
    assert!(matches!(
        inspect_preset_archive(&slip),
        Err(DocError::PathTraversal(_))
    ));

    let link = temp.path().join("symlink.aurpreset");
    {
        let mut writer = ZipWriter::new(File::create(&link)?);
        writer.start_file(PRESET_MANIFEST_FILE_NAME, SimpleFileOptions::default())?;
        writer.write_all(&valid)?;
        writer.add_symlink(
            "media/link.wav",
            "/etc/passwd",
            SimpleFileOptions::default(),
        )?;
        drop(writer.finish()?);
    }
    assert!(matches!(
        import_preset(&link, &mut target, Some(&dir)),
        Err(DocError::PathTraversal(_))
    ));

    // 通过等价路径 `./` 验证规范化重复条目拦截。
    let dup = temp.path().join("dup.aurpreset");
    write_raw_zip(
        &dup,
        &[
            (PRESET_MANIFEST_FILE_NAME, &valid),
            ("media/a.wav", b"1"),
            ("media/./a.wav", b"2"),
        ],
    )?;
    assert!(matches!(
        import_preset(&dup, &mut target, Some(&dir)),
        Err(DocError::Validation(_))
    ));

    let extra = temp.path().join("extra.aurpreset");
    write_raw_zip(
        &extra,
        &[
            (PRESET_MANIFEST_FILE_NAME, &valid),
            ("unexpected.txt", b"no"),
        ],
    )?;
    assert!(matches!(
        import_preset(&extra, &mut target, Some(&dir)),
        Err(DocError::Validation(_))
    ));

    assert_eq!(target, snapshot);
    assert!(!dir.exists());
    Ok(())
}

#[test]
fn security_rejects_malformed_json_bad_version_hash_mismatch_and_non_finite_params() -> TestResult {
    let temp = TempDir::new("preset-sec-payload")?;
    let valid = export_gain_manifest_bytes(temp.path())?;
    let gain_id = GroupId::new(PRESET_FX_GAIN)?;
    let mut target = Project::new("受保护");
    let snapshot = target.clone();
    let dir = temp.path().join("Protected.aurtrack");

    let bad_opts = PresetExportOptions::new(gain_id).with_default_param("gain", f64::INFINITY);
    assert!(matches!(
        export_preset(
            &target,
            None,
            &BTreeMap::new(),
            &bad_opts,
            &temp.path().join("inf.aurpreset")
        ),
        Err(DocError::Validation(_))
    ));

    let bad_json = temp.path().join("bad.aurpreset");
    write_raw_zip(&bad_json, &[(PRESET_MANIFEST_FILE_NAME, b"{broken")])?;
    assert!(matches!(
        import_preset(&bad_json, &mut target, Some(&dir)),
        Err(DocError::Json(_))
    ));

    let mut manifest: PresetManifest = serde_json::from_slice(&valid)?;
    manifest.format_version = PRESET_FORMAT_VERSION + 98;
    let future = temp.path().join("future.aurpreset");
    write_raw_zip(
        &future,
        &[(PRESET_MANIFEST_FILE_NAME, &serde_json::to_vec(&manifest)?)],
    )?;
    assert!(matches!(
        import_preset(&future, &mut target, Some(&dir)),
        Err(DocError::UnsupportedFormatVersion { found: 99, .. })
    ));

    manifest.format_version = PRESET_FORMAT_VERSION;
    let asset_id = AssetId::new("ast-tampered")?;
    manifest.assets.insert(
        asset_id.clone(),
        MediaAsset::new(
            asset_id,
            "篡改",
            "media/t.wav",
            "0".repeat(64),
            SampleRate::DEFAULT,
            10,
            2,
        ),
    );
    let bad_hash = temp.path().join("hash.aurpreset");
    write_raw_zip(
        &bad_hash,
        &[
            (PRESET_MANIFEST_FILE_NAME, &serde_json::to_vec(&manifest)?),
            ("media/t.wav", b"tampered-bytes"),
        ],
    )?;
    assert!(matches!(
        import_preset(&bad_hash, &mut target, Some(&dir)),
        Err(DocError::Validation(_))
    ));

    assert_eq!(target, snapshot);
    assert!(!dir.exists());
    Ok(())
}
