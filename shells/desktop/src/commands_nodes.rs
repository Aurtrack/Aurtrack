//! 节点图内省与 `ui_layout.json` 边车布局持久化异步命令集合。
//!
//! 全部命令经 `spawn_blocking` 卸载到后台阻塞线程池执行，避免阻塞 WebView2 主界面线程；
//! 磁盘读写在释放 `RuntimeSession` 互斥锁之后执行，杜绝 IO 拖慢实时音频遥测与命令总线。

use std::path::Path;
use std::sync::{Arc, Mutex};

use aurtrack_runtime::RuntimeSession;
use tauri::State;

use crate::commands::{lock_session, run_blocking};
use crate::dto_nodes::{NodeGroupDetailDto, NodeTypeInfoDto, UserPresetDto};
use crate::snapshot_nodes::{group_detail_to_dto, node_catalog_to_dto, preset_summary_to_dto};
use crate::state::DesktopState;

/// 拉取统一节点类型目录的全部静态原语与端口元数据（供节点编辑器添加菜单与类型校验使用）。
#[tauri::command]
#[specta::specta]
pub async fn get_node_catalog() -> Result<Vec<NodeTypeInfoDto>, String> {
    run_blocking(|| Ok(node_catalog_to_dto())).await
}

/// 查询当前工程节点组库中指定节点组的完整内部图、动态解析端口与复用引用计数。
#[allow(clippy::needless_pass_by_value)] // Tauri 命令宏要求注入 `State<'_, T>` 按值传递。
#[tauri::command]
#[specta::specta]
pub async fn get_group_graph(
    state: State<'_, DesktopState>,
    group_id: String,
) -> Result<NodeGroupDetailDto, String> {
    let session = state.session_arc();
    run_blocking(move || get_group_graph_blocking(&session, &group_id)).await
}

/// 读取当前已保存工程目录下的 `ui_layout.json` 界面布局边车文件；未保存工程返回 `Ok(None)`。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn load_ui_layout(state: State<'_, DesktopState>) -> Result<Option<String>, String> {
    let session = state.session_arc();
    run_blocking(move || load_ui_layout_blocking(&session)).await
}

/// 将前端界面布局 JSON 原子写入当前工程目录的 `ui_layout.json`；未保存工程静默跳过（前端回退 localStorage）。
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
#[specta::specta]
pub async fn save_ui_layout(
    state: State<'_, DesktopState>,
    layout_json: String,
) -> Result<(), String> {
    let session = state.session_arc();
    run_blocking(move || save_ui_layout_blocking(&session, &layout_json)).await
}

/// 扫描默认用户预设目录中的全部有效 `.aurpreset` 预设包并返回轻量摘要列表。
#[tauri::command]
#[specta::specta]
pub async fn list_user_presets() -> Result<Vec<UserPresetDto>, String> {
    run_blocking(|| {
        Ok(aurtrack_runtime::list_user_presets()
            .into_iter()
            .map(preset_summary_to_dto)
            .collect())
    })
    .await
}

/// 返回跨平台默认用户预设目录路径；无法解析系统配置目录时返回 `Ok(None)`。
#[tauri::command]
#[specta::specta]
pub async fn get_preset_directory() -> Result<Option<String>, String> {
    run_blocking(|| {
        Ok(aurtrack_runtime::default_preset_directory()
            .map(|dir| dir.to_string_lossy().into_owned()))
    })
    .await
}

pub(crate) fn get_group_graph_blocking(
    session: &Arc<Mutex<RuntimeSession>>,
    group_id: &str,
) -> Result<NodeGroupDetailDto, String> {
    lock_session(session, |rt| {
        let project = rt
            .project()
            .ok_or_else(|| "当前运行时会话尚未加载工程".to_owned())?;
        group_detail_to_dto(project, group_id)
    })
}

pub(crate) fn load_ui_layout_blocking(
    session: &Arc<Mutex<RuntimeSession>>,
) -> Result<Option<String>, String> {
    let project_dir = lock_session(session, |rt| Ok(rt.project_dir().map(Path::to_path_buf)))?;
    let Some(dir) = project_dir else {
        return Ok(None);
    };
    aurtrack_doc::load_ui_layout(&dir).map_err(|err| err.to_string())
}

pub(crate) fn save_ui_layout_blocking(
    session: &Arc<Mutex<RuntimeSession>>,
    layout_json: &str,
) -> Result<(), String> {
    let project_dir = lock_session(session, |rt| Ok(rt.project_dir().map(Path::to_path_buf)))?;
    let Some(dir) = project_dir else {
        return Ok(());
    };
    aurtrack_doc::save_ui_layout(&dir, layout_json).map_err(|err| err.to_string())
}
