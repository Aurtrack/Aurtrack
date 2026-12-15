use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

use aurtrack_core::NodeId;

use crate::clap_handlers::lock_unpoisoned;
use crate::gui::{ClapGuiHandle, ClapGuiInner};

#[derive(Debug)]
struct RegistryEntry {
    instance_id: u64,
    path: String,
    plugin_id: String,
    handle: Weak<ClapGuiInner>,
}

/// 活跃 CLAP 插件实例 GUI 句柄注册表。
///
/// 按设备槽位 [`NodeId`] 弱引用登记正在存活的处理器；处理器析构或关闭后会自动清理失效条目，
/// 在双缓冲替换期间同一槽位短暂并存多个实例时，优先解析已打开窗口或最早存活的旧实例。
#[derive(Debug, Default, Clone)]
pub struct ClapGuiRegistry {
    slots: Arc<Mutex<BTreeMap<NodeId, Vec<RegistryEntry>>>>,
}

impl ClapGuiRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 将指定槽位的插件实例 GUI 句柄登记到注册表。
    pub fn register(&self, slot_id: NodeId, path: &str, plugin_id: &str, handle: &ClapGuiHandle) {
        let instance_id = handle.instance_id();
        let mut slots = lock_unpoisoned(&self.slots);
        let entries = slots.entry(slot_id).or_default();
        prune_entries(entries);
        entries.retain(|entry| entry.instance_id != instance_id);
        entries.push(RegistryEntry {
            instance_id,
            path: path.to_string(),
            plugin_id: plugin_id.to_string(),
            handle: handle.downgrade(),
        });
    }

    /// 解析指定槽位当前应操作的活跃插件实例 GUI 句柄。
    ///
    /// 自动清理已析构或已关闭的弱引用，仅匹配 `(path, plugin_id)`；
    /// 优先返回 `is_open() == true` 的实例，其次返回存活中 `instance_id` 最小的实例。
    pub fn resolve(&self, slot_id: &NodeId, path: &str, plugin_id: &str) -> Option<ClapGuiHandle> {
        let mut slots = lock_unpoisoned(&self.slots);
        let entries = slots.get_mut(slot_id)?;
        prune_entries(entries);
        if entries.is_empty() {
            slots.remove(slot_id);
            return None;
        }
        pick_preferred_handle(entries, |entry| {
            entry.path == path && entry.plugin_id == plugin_id
        })
    }

    /// 返回每个仍有活跃插件实例的槽位及其首选句柄，供主线程定时 `pump()` 与拉取参数反馈。
    pub fn active_slots(&self) -> Vec<(NodeId, ClapGuiHandle)> {
        let mut slots = lock_unpoisoned(&self.slots);
        let mut active = Vec::new();
        slots.retain(|slot_id, entries| {
            prune_entries(entries);
            if let Some(handle) = pick_preferred_handle(entries, |_| true) {
                active.push((slot_id.clone(), handle));
                true
            } else {
                false
            }
        });
        active
    }

    /// 关闭注册表中全部仍存活且已打开的插件 GUI（通常在桌面端退出前调用）。
    pub fn close_all(&self) {
        let handles: Vec<ClapGuiHandle> = {
            let mut slots = lock_unpoisoned(&self.slots);
            let mut collected = Vec::new();
            slots.retain(|_, entries| {
                prune_entries(entries);
                for entry in entries.iter() {
                    if let Some(inner) = entry.handle.upgrade()
                        && !inner.is_shut_down()
                    {
                        collected.push(ClapGuiHandle::from_inner(inner));
                    }
                }
                !entries.is_empty()
            });
            collected
        };
        for handle in handles {
            handle.close();
        }
    }
}

fn prune_entries(entries: &mut Vec<RegistryEntry>) {
    entries.retain(|entry| {
        entry
            .handle
            .upgrade()
            .is_some_and(|inner| !inner.is_shut_down())
    });
}

fn pick_preferred_handle(
    entries: &[RegistryEntry],
    predicate: impl Fn(&RegistryEntry) -> bool,
) -> Option<ClapGuiHandle> {
    entries
        .iter()
        .filter(|entry| predicate(entry))
        .filter_map(|entry| {
            let inner = entry.handle.upgrade()?;
            if inner.is_shut_down() {
                return None;
            }
            let handle = ClapGuiHandle::from_inner(inner);
            Some(((!handle.is_open(), entry.instance_id), handle))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, handle)| handle)
}
