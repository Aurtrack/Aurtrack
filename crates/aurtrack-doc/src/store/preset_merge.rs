use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use aurtrack_core::{AssetId, GroupId};
use aurtrack_graph::NodeGroup;

use crate::error::DocError;
use crate::model::Project;
use crate::store::preset_types::{BUILTIN_PRESET_GROUP_PREFIX, ImportedPresetMedia};
use crate::store::{MEDIA_DIR_NAME, import_media_bytes};
use crate::track::MediaAsset;

pub(super) struct VerifiedMedia {
    pub(super) orig_id: AssetId,
    pub(super) asset: MediaAsset,
    pub(super) ext: String,
    pub(super) bytes: Vec<u8>,
}

pub(super) struct IngestedAssets {
    pub(super) remap: BTreeMap<AssetId, AssetId>,
    pub(super) renamed: BTreeMap<AssetId, AssetId>,
    pub(super) imported_media: Vec<ImportedPresetMedia>,
    pub(super) default_asset_id: Option<AssetId>,
}

pub(super) struct MergedGroups {
    pub(super) remap: BTreeMap<GroupId, GroupId>,
    pub(super) renamed: BTreeMap<GroupId, GroupId>,
}

/// 按 `blake3` 去重并导入已校验的预设媒体；未落盘工程直接登记并随报告返回原始字节。
pub(super) fn ingest_preset_assets(
    project: &mut Project,
    project_dir: Option<&Path>,
    verified_media: Vec<VerifiedMedia>,
    default_asset_id: Option<&AssetId>,
    warnings: &mut Vec<String>,
) -> Result<IngestedAssets, DocError> {
    let mut remap = BTreeMap::new();
    let mut renamed = BTreeMap::new();
    let mut imported_media = Vec::new();

    for item in verified_media {
        let final_id =
            if let Some(existing) = project.find_asset_by_blake3(&item.asset.blake3).cloned() {
                if let Some(dir) = project_dir {
                    import_media_bytes(
                        project,
                        dir,
                        &item.asset.name,
                        &item.ext,
                        &item.bytes,
                        item.asset.sample_rate,
                        item.asset.frames,
                        item.asset.channels,
                    )?;
                }
                existing.id
            } else {
                let (id, relative_path) = if let Some(dir) = project_dir {
                    let id = import_media_bytes(
                        project,
                        dir,
                        &item.asset.name,
                        &item.ext,
                        &item.bytes,
                        item.asset.sample_rate,
                        item.asset.frames,
                        item.asset.channels,
                    )?;
                    let rel = project.assets.get(&id).map_or_else(
                        || format!("{MEDIA_DIR_NAME}/{}.{}", item.asset.blake3, item.ext),
                        |stored| stored.relative_path.clone(),
                    );
                    (id, rel)
                } else {
                    let id = allocate_fresh_asset_id(project);
                    let rel = format!("{MEDIA_DIR_NAME}/{}.{}", item.asset.blake3, item.ext);
                    let stored = MediaAsset::new(
                        id.clone(),
                        item.asset.name,
                        rel.clone(),
                        item.asset.blake3.clone(),
                        item.asset.sample_rate,
                        item.asset.frames,
                        item.asset.channels,
                    );
                    project.assets.insert(id.clone(), stored);
                    (id, rel)
                };
                imported_media.push(ImportedPresetMedia {
                    asset_id: id.clone(),
                    blake3: item.asset.blake3,
                    relative_path,
                    bytes: item.bytes,
                });
                id
            };

        if final_id != item.orig_id {
            renamed.insert(item.orig_id.clone(), final_id.clone());
        }
        remap.insert(item.orig_id, final_id);
    }

    let remapped_default = match default_asset_id {
        Some(orig_id) => {
            if let Some(mapped) = remap.get(orig_id) {
                Some(mapped.clone())
            } else {
                warnings.push(format!(
                    "预设默认素材 `{orig_id}` 未包含在预设包中，已自动清空引用"
                ));
                None
            }
        },
        None => None,
    };

    Ok(IngestedAssets {
        remap,
        renamed,
        imported_media,
        default_asset_id: remapped_default,
    })
}

/// 自底向上（后序 DFS）合并预设节点组：先重写子节点与素材引用，再按结构等价复用或分配新 `GroupId`。
pub(super) fn merge_preset_groups(
    project: &mut Project,
    root_group_id: &GroupId,
    mut staged_groups: BTreeMap<GroupId, NodeGroup>,
    asset_remap: &BTreeMap<AssetId, AssetId>,
    warnings: &mut Vec<String>,
) -> MergedGroups {
    for (orig_id, group) in &mut staged_groups {
        for (node_id, node) in &mut group.graph.nodes {
            if let Some(orig_asset) = &node.asset_ref {
                if let Some(mapped) = asset_remap.get(orig_asset) {
                    node.asset_ref = Some(mapped.clone());
                } else {
                    warnings.push(format!(
                        "节点组 `{orig_id}` 的节点 `{node_id}` 引用的素材 `{orig_asset}` 未包含在预设包中，已自动清空引用"
                    ));
                    node.asset_ref = None;
                }
            }
        }
    }

    let order = post_order_groups(root_group_id, &staged_groups);
    let mut remap: BTreeMap<GroupId, GroupId> = BTreeMap::new();
    let mut renamed = BTreeMap::new();

    for orig_id in order {
        let Some(mut candidate) = staged_groups.remove(&orig_id) else {
            continue;
        };
        for node in candidate.graph.nodes.values_mut() {
            if let Some(child_ref) = &node.group_ref
                && let Some(mapped_child) = remap.get(child_ref)
            {
                node.group_ref = Some(mapped_child.clone());
            }
        }

        let final_id = if let Some(existing) = project.groups.get(&orig_id) {
            if existing == &candidate {
                orig_id.clone()
            } else {
                insert_renamed_group(project, &orig_id, candidate, &mut renamed)
            }
        } else if orig_id.as_str().starts_with(BUILTIN_PRESET_GROUP_PREFIX) {
            insert_renamed_group(project, &orig_id, candidate, &mut renamed)
        } else {
            project.groups.insert(orig_id.clone(), candidate);
            orig_id.clone()
        };
        remap.insert(orig_id, final_id);
    }

    MergedGroups { remap, renamed }
}

fn insert_renamed_group(
    project: &mut Project,
    orig_id: &GroupId,
    mut candidate: NodeGroup,
    renamed: &mut BTreeMap<GroupId, GroupId>,
) -> GroupId {
    let fresh = allocate_fresh_group_id(project);
    candidate.id = fresh.clone();
    project.groups.insert(fresh.clone(), candidate);
    renamed.insert(orig_id.clone(), fresh.clone());
    fresh
}

fn post_order_groups(
    root_group_id: &GroupId,
    groups: &BTreeMap<GroupId, NodeGroup>,
) -> Vec<GroupId> {
    let mut visited = BTreeSet::new();
    let mut order = Vec::with_capacity(groups.len());
    visit_post_order(root_group_id, groups, &mut visited, &mut order);
    for group_id in groups.keys() {
        visit_post_order(group_id, groups, &mut visited, &mut order);
    }
    order
}

fn visit_post_order(
    group_id: &GroupId,
    groups: &BTreeMap<GroupId, NodeGroup>,
    visited: &mut BTreeSet<GroupId>,
    order: &mut Vec<GroupId>,
) {
    if !visited.insert(group_id.clone()) {
        return;
    }
    if let Some(group) = groups.get(group_id) {
        for node in group.graph.nodes.values() {
            if let Some(child_id) = &node.group_ref
                && groups.contains_key(child_id)
            {
                visit_post_order(child_id, groups, visited, order);
            }
        }
        order.push(group_id.clone());
    }
}

fn allocate_fresh_asset_id(project: &Project) -> AssetId {
    loop {
        let candidate = AssetId::generate();
        if !project.assets.contains_key(&candidate) {
            return candidate;
        }
    }
}

fn allocate_fresh_group_id(project: &Project) -> GroupId {
    loop {
        let candidate = GroupId::generate();
        if !project.groups.contains_key(&candidate) {
            return candidate;
        }
    }
}
