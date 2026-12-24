//! 桌面端崩溃自动保存与启动恢复生命周期管理。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use aurtrack_command::cmd_ids;
use aurtrack_doc::{
    RecoverySnapshot, clear_recovery_snapshot, inspect_recovery_snapshot, load_recovery_snapshot,
    write_recovery_snapshot,
};
use aurtrack_runtime::RuntimeSession;
use serde_json::Value;

use crate::dto::{DesktopBootstrapDto, RecoverySummaryDto};
use crate::snapshot::{
    built_in_preset_summaries, history_to_dto, project_to_dto_with_gui_state,
    recovery_summary_to_dto,
};
use crate::state::DEFAULT_PROJECT_ID;

/// 后台自动保存写入间隔（秒）。
const AUTOSAVE_INTERVAL_SECS: u64 = 30;
/// 停机响应切片时长（每 1 秒拆分为 5 次 200 ms 检查，加速应用退出收敛）。
const SHUTDOWN_POLL_STEP: Duration = Duration::from_millis(200);
const POLL_STEPS_PER_SEC: u32 = 5;

/// 在启动阶段非破坏性地检查既有崩溃恢复快照，损坏或缺失时静默返回 `None`。
pub(crate) fn inspect_pending_recovery(path: Option<&Path>) -> Option<RecoverySummaryDto> {
    let path = path?;
    let summary = inspect_recovery_snapshot(path).ok().flatten()?;
    Some(recovery_summary_to_dto(&summary))
}

/// 派生后台定时自动保存线程：每 1 秒检查退出标志，每 30 秒在存在未保存修改且无待处理恢复提示时原子落盘。
pub(crate) fn spawn_autosave_loop(
    session: Arc<Mutex<RuntimeSession>>,
    recovery_path: PathBuf,
    last_saved_revision: Arc<AtomicU64>,
    last_autosaved_revision: Arc<AtomicU64>,
    pending_recovery: Arc<Mutex<Option<RecoverySummaryDto>>>,
    shutdown: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, String> {
    thread::Builder::new()
        .name("aurtrack-desktop-autosave".to_owned())
        .spawn(move || {
            let mut elapsed_secs = 0_u64;
            while !shutdown.load(Ordering::Acquire) {
                for _ in 0..POLL_STEPS_PER_SEC {
                    if shutdown.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(SHUTDOWN_POLL_STEP);
                }
                elapsed_secs = elapsed_secs.saturating_add(1);
                if elapsed_secs < AUTOSAVE_INTERVAL_SECS {
                    continue;
                }
                elapsed_secs = 0;
                let _ = try_write_autosave_once(
                    &session,
                    &recovery_path,
                    &last_saved_revision,
                    &last_autosaved_revision,
                    &pending_recovery,
                );
            }
        })
        .map_err(|err| format!("启动桌面自动保存线程失败：{err}"))
}

/// 执行单次条件自动保存：仅在无未决恢复快照、存在未保存修订且尚未自动保存该修订时原子落盘。
pub(crate) fn try_write_autosave_once(
    session: &Mutex<RuntimeSession>,
    recovery_path: &Path,
    last_saved_revision: &AtomicU64,
    last_autosaved_revision: &AtomicU64,
    pending_recovery: &Mutex<Option<RecoverySummaryDto>>,
) -> Result<bool, String> {
    if has_pending_recovery(pending_recovery) {
        return Ok(false);
    }

    let snapshot_payload = {
        let Ok(guard) = session.try_lock() else {
            return Ok(false);
        };
        let rev = guard.revision();
        if rev == last_saved_revision.load(Ordering::Acquire)
            || rev == last_autosaved_revision.load(Ordering::Acquire)
        {
            return Ok(false);
        }
        let Some(project) = guard.project().cloned() else {
            return Ok(false);
        };
        let origin_dir = guard
            .project_dir()
            .map(|dir| dir.to_string_lossy().into_owned());
        (rev, project, origin_dir)
    };

    let (rev, project, origin_dir) = snapshot_payload;
    let snapshot = RecoverySnapshot::new(project, origin_dir, rev);
    write_recovery_snapshot(recovery_path, &snapshot)
        .map_err(|err| format!("写入自动保存快照失败：{err}"))?;
    last_autosaved_revision.store(rev, Ordering::Release);
    Ok(true)
}

/// 在统一命令成功执行后同步已保存修订号，并在显式保存工程后清理已解决的自动保存快照。
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_recovery_after_command(
    cmd: &str,
    dry_run: bool,
    envelope: &Value,
    current_revision: u64,
    recovery_path: Option<&Path>,
    last_saved_revision: &AtomicU64,
    last_autosaved_revision: &AtomicU64,
    pending_recovery: &Mutex<Option<RecoverySummaryDto>>,
) {
    if dry_run || envelope.get("ok").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if matches!(
        cmd,
        cmd_ids::PROJECT_SAVE
            | cmd_ids::PROJECT_OPEN
            | cmd_ids::PROJECT_CREATE
            | cmd_ids::PROJECT_CREATE_FROM_TEMPLATE
            | cmd_ids::PROJECT_IMPORT_ARCHIVE
    ) {
        last_saved_revision.store(current_revision, Ordering::Release);
        last_autosaved_revision.store(current_revision, Ordering::Release);
        if cmd == cmd_ids::PROJECT_SAVE
            && !has_pending_recovery(pending_recovery)
            && let Some(path) = recovery_path
        {
            let _ = clear_recovery_snapshot(path);
        }
    }
}

/// 载入磁盘崩溃恢复快照到 `RuntimeSession`，清除待处理提示与快照文件并返回最新引导快照。
#[allow(clippy::too_many_arguments)]
pub(crate) fn recover_autosave_blocking(
    session: &Mutex<RuntimeSession>,
    recovery_path: Option<&Path>,
    pending_recovery: &Mutex<Option<RecoverySummaryDto>>,
    active_sample_rate_hz: &AtomicU32,
    last_revision: &AtomicU64,
    last_saved_revision: &AtomicU64,
    last_autosaved_revision: &AtomicU64,
    ipc_session_file: Option<String>,
) -> Result<DesktopBootstrapDto, String> {
    let Some(path) = recovery_path else {
        return Err("当前运行模式未配置自动恢复快照路径".to_owned());
    };
    let snapshot = match load_recovery_snapshot(path) {
        Ok(Some(snap)) => snap,
        Ok(None) => {
            clear_pending_recovery(pending_recovery);
            return Err("未找到可恢复的自动保存快照".to_owned());
        },
        Err(err) => return Err(format!("读取崩溃恢复快照失败：{err}")),
    };

    let origin_dir = snapshot.origin_dir.map(PathBuf::from);
    let bootstrap = {
        let mut rt = session
            .lock()
            .map_err(|_| "桌面运行时会话互斥锁异常中断".to_owned())?;
        rt.load_recovered_project(snapshot.project, origin_dir)
            .map_err(|err| format!("载入崩溃恢复工程失败：{err}"))?;

        let rev = rt.revision();
        active_sample_rate_hz.store(rt.active_sample_rate().as_u32(), Ordering::Release);
        last_revision.store(rev, Ordering::Release);
        // 恢复后的工程尚未由用户显式落盘，重置已保存标记以便后续继续受自动保存保护。
        last_saved_revision.store(0, Ordering::Release);
        last_autosaved_revision.store(0, Ordering::Release);

        let project = rt
            .project()
            .ok_or_else(|| "恢复快照后未能读取工程文档".to_owned())?;
        let project_dir = rt
            .project_dir()
            .map(|dir| dir.to_string_lossy().into_owned());
        DesktopBootstrapDto {
            project: project_to_dto_with_gui_state(project, DEFAULT_PROJECT_ID, &|id| {
                rt.clap_slot_gui_state(id)
            }),
            revision: rev as f64,
            project_dir,
            history: history_to_dto(&rt.history_status()),
            audio_output_active: rt.is_audio_output_active(),
            active_audio_device: rt.active_audio_device().map(ToOwned::to_owned),
            last_audio_error: rt.last_audio_error().map(ToOwned::to_owned),
            ipc_session_file,
            built_in_presets: built_in_preset_summaries(),
            recovery_snapshot: None,
        }
    };

    clear_pending_recovery(pending_recovery);
    clear_recovery_snapshot(path).map_err(|err| format!("清理已恢复的自动保存快照失败：{err}"))?;
    Ok(bootstrap)
}

/// 放弃崩溃恢复快照：清除待处理提示并删除磁盘上的自动保存文件。
pub(crate) fn discard_autosave_blocking(
    recovery_path: Option<&Path>,
    pending_recovery: &Mutex<Option<RecoverySummaryDto>>,
) -> Result<(), String> {
    clear_pending_recovery(pending_recovery);
    if let Some(path) = recovery_path {
        clear_recovery_snapshot(path).map_err(|err| format!("删除崩溃恢复快照失败：{err}"))?;
    }
    Ok(())
}

pub(crate) fn has_pending_recovery(pending_recovery: &Mutex<Option<RecoverySummaryDto>>) -> bool {
    pending_recovery.lock().is_ok_and(|guard| guard.is_some())
}

pub(crate) fn snapshot_pending_recovery(
    pending_recovery: &Mutex<Option<RecoverySummaryDto>>,
) -> Option<RecoverySummaryDto> {
    pending_recovery.lock().ok().and_then(|guard| guard.clone())
}

fn clear_pending_recovery(pending_recovery: &Mutex<Option<RecoverySummaryDto>>) {
    if let Ok(mut guard) = pending_recovery.lock() {
        *guard = None;
    }
}
