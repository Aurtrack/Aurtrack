use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;

use aurtrack_core::{AssetId, GroupId, NodeId, SampleRate};
use aurtrack_graph::{
    Connection, Node, NodeGraph, NodeGroup, PRESET_FX_GAIN, PRESET_PIANO_TRANSPARENT,
    PRESET_SAMPLER_BASIC, PortRef, node_types, validate_group_library,
};
use serde_json::{Map, Value};
use zip::ZipArchive;

use crate::{
    ImportedPresetMedia, PRESET_FILE_EXTENSION, PRESET_MANIFEST_FILE_NAME, PresetExportOptions,
    Project, UI_LAYOUT_FILE_NAME, export_preset, import_media_bytes, import_preset,
    inspect_preset_archive, resolve_media_path,
};

use super::{BoxError, TempDir, TestResult};

fn require<'a, T>(opt: Option<&'a T>, msg: &str) -> Result<&'a T, BoxError> {
    opt.ok_or_else(|| msg.into())
}

fn require_mut<'a, T>(opt: Option<&'a mut T>, msg: &str) -> Result<&'a mut T, BoxError> {
    opt.ok_or_else(|| msg.into())
}

fn layout_groups(raw: Option<&String>) -> Result<Map<String, Value>, BoxError> {
    let text = require(raw, "缺少返回的 ui_layout.json")?;
    let parsed: Value = serde_json::from_str(text)?;
    Ok(require(
        parsed.get("groups").and_then(Value::as_object),
        "布局缺少 groups 对象",
    )?
    .clone())
}

fn read_zip_names(path: &Path) -> Result<Vec<String>, BoxError> {
    let mut archive = ZipArchive::new(File::open(path)?)?;
    let mut names = Vec::with_capacity(archive.len());
    for idx in 0..archive.len() {
        names.push(archive.by_index(idx)?.name()?.into_owned());
    }
    Ok(names)
}

fn build_nested_repeat_project() -> Result<(Project, GroupId, GroupId), BoxError> {
    let mut project = Project::new("嵌套预设源工程");
    let mut child = require(
        project.groups.get(&GroupId::new(PRESET_PIANO_TRANSPARENT)?),
        "缺少内置透明钢琴预设",
    )?
    .clone();
    let child_id = GroupId::new("grp-repeat-child")?;
    child.id = child_id.clone();
    child.name = "透明泛音内核".to_owned();

    let mut graph = NodeGraph::new();
    graph.add_node(Node::new(NodeId::new("in")?, node_types::GROUP_INPUT))?;
    graph.add_node(
        Node::new(NodeId::new("core")?, node_types::NODE_GROUP).with_group_ref(child_id.clone()),
    )?;
    graph.add_node(
        Node::new(NodeId::new("amp")?, node_types::STEREO_GAIN).with_param("gain", 0.9),
    )?;
    graph.add_node(Node::new(NodeId::new("out")?, node_types::GROUP_OUTPUT))?;
    for (fn_, fp, tn, tp) in [
        ("in", "note", "core", "note"),
        ("core", "audio", "amp", "audio"),
        ("amp", "out", "out", "audio"),
    ] {
        graph.connect(Connection::new(
            PortRef::new(NodeId::new(fn_)?, fp),
            PortRef::new(NodeId::new(tn)?, tp),
        ))?;
    }

    let parent_id = GroupId::new("grp-nested-piano")?;
    let parent = NodeGroup::new(
        parent_id.clone(),
        "层叠透明钢琴",
        true,
        child.interface.clone(),
        graph,
    );
    project.groups.insert(child_id.clone(), child);
    project.groups.insert(parent_id.clone(), parent);
    validate_group_library(&project.groups)?;
    Ok((project, parent_id, child_id))
}

fn build_sampler_group(
    project: &Project,
    group_id: &GroupId,
    asset_id: &AssetId,
) -> Result<NodeGroup, BoxError> {
    let mut group = require(
        project.groups.get(&GroupId::new(PRESET_SAMPLER_BASIC)?),
        "缺少内置采样器预设",
    )?
    .clone();
    group.id = group_id.clone();
    group.name = "自定义采样器".to_owned();
    require_mut(
        group.graph.nodes.get_mut(&NodeId::new("sampler")?),
        "缺少 sampler 节点",
    )?
    .asset_ref = Some(asset_id.clone());
    Ok(group)
}

#[test]
fn round_trip_nested_repeat_group_filters_and_remaps_ui_layout() -> TestResult {
    let temp = TempDir::new("preset-nested")?;
    let (source, parent_id, child_id) = build_nested_repeat_project()?;
    let preset_path = temp.path().join(format!("piano.{PRESET_FILE_EXTENSION}"));
    let layout = r#"{"version":1,"groups":{"grp-nested-piano":{"nodes":{"core":{"x":120,"y":40}}},"grp-repeat-child":{"nodes":{"rep_in":{"x":10,"y":20}}},"grp-unrelated":{"nodes":{}},"__proto__":{"nodes":{}},"constructor":{"nodes":{}},"prototype":{"nodes":{}}}}"#;
    let opts = PresetExportOptions::new(parent_id.clone())
        .with_name("星辰透明钢琴")
        .with_description("含嵌套重复区的可分享乐器预设")
        .with_author("Aurtrack 测试")
        .with_tags(vec!["piano".to_owned(), "transparent".to_owned()])
        .with_default_param("gain", 0.8)
        .with_default_polyphony(12)
        .with_ui_layout_json(layout);

    let exported = export_preset(&source, None, &BTreeMap::new(), &opts, &preset_path)?;
    assert_eq!(
        (
            exported.group_count,
            exported.asset_count,
            exported.has_ui_layout
        ),
        (2, 0, true)
    );
    assert!(exported.total_bytes > 0);
    assert_eq!(
        read_zip_names(&preset_path)?,
        vec![PRESET_MANIFEST_FILE_NAME, UI_LAYOUT_FILE_NAME]
    );

    let summary = inspect_preset_archive(&preset_path)?;
    assert_eq!(
        (&summary.path, summary.name.as_str(), summary.is_instrument),
        (&preset_path, "星辰透明钢琴", true)
    );
    assert_eq!(
        (
            summary.node_count,
            summary.group_count,
            summary.has_repeat_zone,
            summary.has_samples
        ),
        (4, 2, true, false)
    );
    assert_eq!(summary.tags, vec!["piano", "transparent"]);

    // 干净目标保留原始 ID，并剔除无关组与保留键。
    let mut target = Project::new("目标工程");
    let report = import_preset(&preset_path, &mut target, None)?;
    assert_eq!(
        (&report.root_group_id, &report.original_root_group_id),
        (&parent_id, &parent_id)
    );
    assert!(report.renamed_groups.is_empty());
    assert_eq!(report.warnings, Vec::<String>::new());
    assert_eq!(
        (report.default_params.get("gain"), report.default_polyphony),
        (Some(&0.8), Some(12))
    );
    let clean_groups = layout_groups(report.ui_layout_json.as_ref())?;
    assert_eq!(clean_groups.len(), 2);
    assert!(
        clean_groups.contains_key("grp-nested-piano")
            && clean_groups.contains_key("grp-repeat-child")
    );

    // 本地修改子组后再次导入：自底向上重映射子组、父组及布局键。
    require_mut(target.groups.get_mut(&child_id), "缺少子组")?.name = "已被本地修改".to_owned();
    let collided = import_preset(&preset_path, &mut target, None)?;
    let new_child = require(collided.renamed_groups.get(&child_id), "子组应被重映射")?;
    let new_parent = require(collided.renamed_groups.get(&parent_id), "父组应被重映射")?;
    assert_eq!(&collided.root_group_id, new_parent);
    assert!(new_child.as_str().starts_with("grp-") && new_parent.as_str().starts_with("grp-"));
    let parent_node = require(target.groups.get(new_parent), "缺少重映射父组")?;
    assert_eq!(
        parent_node
            .graph
            .nodes
            .get(&NodeId::new("core")?)
            .and_then(|n| n.group_ref.as_ref()),
        Some(new_child)
    );
    let remapped = layout_groups(collided.ui_layout_json.as_ref())?;
    assert!(
        remapped.contains_key(new_parent.as_str()) && remapped.contains_key(new_child.as_str())
    );
    assert!(
        !remapped.contains_key(parent_id.as_str()) && !remapped.contains_key(child_id.as_str())
    );
    Ok(())
}

#[test]
fn sample_bundling_blake3_dedup_and_exclude_samples_warning() -> TestResult {
    let temp = TempDir::new("preset-samples")?;
    let (source_dir, target_dir) = (
        temp.path().join("Source.aurtrack"),
        temp.path().join("Target.aurtrack"),
    );
    let (full_path, lite_path, unsaved_path) = (
        temp.path().join("full.aurpreset"),
        temp.path().join("lite.aurpreset"),
        temp.path().join("unsaved.aurpreset"),
    );

    let sample_bytes = b"RIFF-fake-preset-sample-pcm-payload";
    let sample_hash = blake3::hash(sample_bytes).to_hex().to_string();
    let mut source = Project::new("采样源");
    let src_asset = import_media_bytes(
        &mut source,
        &source_dir,
        "暖弦",
        "wav",
        sample_bytes,
        SampleRate::DEFAULT,
        4_096,
        2,
    )?;
    let group_id = GroupId::new("grp-warm-sampler")?;
    source.groups.insert(
        group_id.clone(),
        build_sampler_group(&source, &group_id, &src_asset)?,
    );

    let full_opts =
        PresetExportOptions::new(group_id.clone()).with_default_asset_id(src_asset.clone());
    assert_eq!(
        export_preset(
            &source,
            Some(&source_dir),
            &BTreeMap::new(),
            &full_opts,
            &full_path
        )?
        .asset_count,
        1
    );
    let summary = inspect_preset_archive(&full_path)?;
    assert_eq!(
        (summary.has_samples, summary.has_repeat_zone),
        (true, false)
    );

    // 已保存工程：首次导入落盘并回传 bytes；二次导入按 blake3 去重复用。
    let mut saved = Project::new("已保存目标");
    let first = import_preset(&full_path, &mut saved, Some(&target_dir))?;
    assert_eq!((saved.assets.len(), first.imported_media.len()), (1, 1));
    assert_eq!(
        (
            first.imported_media[0].blake3.as_str(),
            first.imported_media[0].bytes.as_slice()
        ),
        (sample_hash.as_str(), sample_bytes.as_slice())
    );
    let saved_id = first.imported_media[0].asset_id.clone();
    assert_eq!(first.default_asset_id.as_ref(), Some(&saved_id));
    let saved_asset = require(saved.assets.get(&saved_id), "缺少落盘素材")?;
    assert_eq!(
        fs::read(resolve_media_path(&target_dir, saved_asset)?)?,
        sample_bytes
    );

    let second = import_preset(&full_path, &mut saved, Some(&target_dir))?;
    assert_eq!(saved.assets.len(), 1);
    assert_eq!(second.imported_media, Vec::<ImportedPresetMedia>::new());
    assert_eq!(second.default_asset_id, Some(saved_id));

    // 未保存工程：从 pending_media 导出，导入与二次去重均正常。
    let pending = BTreeMap::from([(format!("media/{sample_hash}.wav"), sample_bytes.to_vec())]);
    export_preset(&source, None, &pending, &full_opts, &unsaved_path)?;
    let mut unsaved = Project::new("未保存目标");
    let u1 = import_preset(&unsaved_path, &mut unsaved, None)?;
    assert_eq!((unsaved.assets.len(), u1.imported_media.len()), (1, 1));
    assert_eq!(u1.imported_media[0].bytes, sample_bytes);
    let u2 = import_preset(&unsaved_path, &mut unsaved, None)?;
    assert_eq!(unsaved.assets.len(), 1);
    assert_eq!(u2.imported_media, Vec::<ImportedPresetMedia>::new());
    assert_eq!(u2.default_asset_id, u1.default_asset_id);

    // include_samples = false：清空悬空引用并产生告警。
    let lite_opts = PresetExportOptions::new(group_id)
        .with_default_asset_id(src_asset)
        .with_include_samples(false);
    assert_eq!(
        export_preset(&source, None, &BTreeMap::new(), &lite_opts, &lite_path)?.asset_count,
        0
    );
    let mut lite = Project::new("无采样目标");
    let lite_rep = import_preset(&lite_path, &mut lite, None)?;
    assert!(
        lite.assets.is_empty()
            && lite_rep.default_asset_id.is_none()
            && lite_rep.warnings.len() >= 2
    );
    let imported_grp = require(lite.groups.get(&lite_rep.root_group_id), "缺少导入组")?;
    assert_eq!(
        imported_grp
            .graph
            .nodes
            .get(&NodeId::new("sampler")?)
            .and_then(|n| n.asset_ref.as_ref()),
        None
    );
    Ok(())
}

#[test]
fn builtin_preset_id_collision_protects_factory_groups() -> TestResult {
    let temp = TempDir::new("preset-builtin-collision")?;
    let gain_id = GroupId::new(PRESET_FX_GAIN)?;
    let factory = Project::new("出厂");
    let mut target = Project::new("目标");

    let same_path = temp.path().join("gain-same.aurpreset");
    export_preset(
        &factory,
        None,
        &BTreeMap::new(),
        &PresetExportOptions::new(gain_id.clone()),
        &same_path,
    )?;
    let same = import_preset(&same_path, &mut target, None)?;
    assert_eq!(same.root_group_id, gain_id);
    assert!(same.renamed_groups.is_empty());

    let mut modified = Project::new("改装");
    require_mut(modified.groups.get_mut(&gain_id), "缺少出厂 gain")?.name = "魔改增益".to_owned();
    let mod_path = temp.path().join("gain-mod.aurpreset");
    export_preset(
        &modified,
        None,
        &BTreeMap::new(),
        &PresetExportOptions::new(gain_id.clone()),
        &mod_path,
    )?;
    let mod_rep = import_preset(&mod_path, &mut target, None)?;
    assert!(mod_rep.root_group_id != gain_id && mod_rep.root_group_id.as_str().starts_with("grp-"));
    assert_eq!(
        mod_rep.renamed_groups.get(&gain_id),
        Some(&mod_rep.root_group_id)
    );
    assert_eq!(
        target.groups.get(&gain_id).map(|g| g.name.as_str()),
        factory.groups.get(&gain_id).map(|g| g.name.as_str())
    );
    assert_eq!(
        target
            .groups
            .get(&mod_rep.root_group_id)
            .map(|g| g.name.as_str()),
        Some("魔改增益")
    );

    // 冒用未使用的 preset.* 前缀同样重映射。
    let spoof_id = GroupId::new("preset.custom.spoof")?;
    let mut spoof_grp = require(factory.groups.get(&gain_id), "缺少出厂 gain")?.clone();
    spoof_grp.id = spoof_id.clone();
    let mut spoof_src = Project::new("冒用");
    spoof_src.groups.insert(spoof_id.clone(), spoof_grp);
    let spoof_path = temp.path().join("spoof.aurpreset");
    export_preset(
        &spoof_src,
        None,
        &BTreeMap::new(),
        &PresetExportOptions::new(spoof_id.clone()),
        &spoof_path,
    )?;
    let spoof_rep = import_preset(&spoof_path, &mut target, None)?;
    assert!(spoof_rep.root_group_id.as_str().starts_with("grp-"));
    assert!(!target.groups.contains_key(&spoof_id));
    Ok(())
}
