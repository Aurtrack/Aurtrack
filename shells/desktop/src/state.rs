//! 桌面端全局状态管理：持有 `RuntimeSession`、本机鉴权 IPC 服务、后台线程与启停生命周期。

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use aurtrack_command::{CommandError, CommandRequest, cmd_ids};
use aurtrack_core::SampleRate;
use aurtrack_doc::{clear_recovery_snapshot, default_recovery_path};
use aurtrack_graph::PRESET_PIANO_TRANSPARENT;
use aurtrack_host::ScannerConfig;
use aurtrack_ipc::{ServerHandle, start_server};
use aurtrack_runtime::{
    ClapGuiRegistry, MainThreadDispatcher, RuntimeConfig, RuntimeEvent, RuntimeSession,
};
use serde_json::{Value, json};

use crate::dto::{DesktopBootstrapDto, RecoverySummaryDto};
use crate::plugin_gui::PluginGuiManager;
#[cfg(test)]
use crate::recovery::try_write_autosave_once;
use crate::recovery::{
    discard_autosave_blocking, has_pending_recovery, inspect_pending_recovery,
    recover_autosave_blocking, snapshot_pending_recovery, sync_recovery_after_command,
};
use crate::snapshot::{built_in_preset_summaries, history_to_dto, project_to_dto_with_gui_state};

/// 桌面宿主持有的默认工程稳定标识（工程改名时保持稳定，避免前端不必要地重建视口状态）。
pub(crate) const DEFAULT_PROJECT_ID: &str = "aurtrack-project";

/// Tauri 桌面外壳托管的共享应用状态。
pub struct DesktopState {
    session: Arc<Mutex<RuntimeSession>>,
    ipc_server: Mutex<Option<ServerHandle>>,
    ipc_session_file: Option<String>,
    scanner_config: ScannerConfig,
    gui_registry: ClapGuiRegistry,
    plugin_gui: PluginGuiManager,
    active_sample_rate_hz: Arc<AtomicU32>,
    last_revision: Arc<AtomicU64>,
    recovery_path: Option<PathBuf>,
    last_saved_revision: Arc<AtomicU64>,
    last_autosaved_revision: Arc<AtomicU64>,
    pending_recovery: Arc<Mutex<Option<RecoverySummaryDto>>>,
    shutdown: Arc<AtomicBool>,
    background_threads: Mutex<Vec<JoinHandle<()>>>,
}

impl fmt::Debug for DesktopState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DesktopState")
            .field("ipc_session_file", &self.ipc_session_file)
            .field(
                "active_sample_rate_hz",
                &self.active_sample_rate_hz.load(Ordering::Relaxed),
            )
            .field("shutdown", &self.shutdown.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl DesktopState {
    /// 创建完整桌面运行态：启用实时立体声音频输出、初始化开箱可弹奏钢琴工程并启动本机鉴权 IPC 服务。
    pub fn new_desktop() -> Result<(Self, mpsc::Receiver<RuntimeEvent>), String> {
        Self::build_desktop(None)
    }

    /// 创建绑定宿主 OS UI 主线程派发器的完整桌面运行态（使 CLAP 插件与原生 GUI 严格驻留主线程）。
    pub fn new_desktop_with_dispatcher(
        dispatcher: Arc<dyn MainThreadDispatcher>,
    ) -> Result<(Self, mpsc::Receiver<RuntimeEvent>), String> {
        Self::build_desktop(Some(dispatcher))
    }

    fn build_desktop(
        dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
    ) -> Result<(Self, mpsc::Receiver<RuntimeEvent>), String> {
        let mut config = RuntimeConfig::default().with_audio_output(true);
        let plugin_gui = match dispatcher {
            Some(dispatcher) => {
                config = config.with_main_thread_dispatcher(Arc::clone(&dispatcher));
                PluginGuiManager::with_dispatcher(dispatcher)
            },
            None => PluginGuiManager::default(),
        };
        let scanner_config = config.scanner_config.clone();
        let mut session =
            RuntimeSession::new(config).map_err(|err| format!("初始化运行时会话失败：{err}"))?;
        seed_starter_project(&mut session)?;

        let active_sr = detect_active_sample_rate(&session);
        let initial_revision = session.revision();
        let gui_registry = session.clap_gui_registry();
        let (event_tx, event_rx) = mpsc::channel();
        session.subscribe_events(event_tx);

        let shared_session = Arc::new(Mutex::new(session));
        let (ipc_handle, ipc_session_file) = start_local_ipc(&shared_session);
        let recovery_path = default_recovery_path();
        let initial_pending = inspect_pending_recovery(recovery_path.as_deref());

        let state = Self {
            session: shared_session,
            ipc_server: Mutex::new(ipc_handle),
            ipc_session_file,
            scanner_config,
            gui_registry,
            plugin_gui,
            active_sample_rate_hz: Arc::new(AtomicU32::new(active_sr.as_u32())),
            last_revision: Arc::new(AtomicU64::new(initial_revision)),
            recovery_path,
            last_saved_revision: Arc::new(AtomicU64::new(initial_revision)),
            last_autosaved_revision: Arc::new(AtomicU64::new(initial_revision)),
            pending_recovery: Arc::new(Mutex::new(initial_pending)),
            shutdown: Arc::new(AtomicBool::new(false)),
            background_threads: Mutex::new(Vec::new()),
        };
        Ok((state, event_rx))
    }

    /// 创建无头测试态：不打开硬件音频输出，不触碰真实用户恢复目录，也不占用全局本机 IPC 会话文件。
    pub fn new_headless() -> Result<Self, String> {
        Self::build_headless(None)
    }

    /// 创建挂载自定义临时恢复路径的无头状态（用于确定性测试崩溃恢复生命周期）。
    pub fn new_headless_with_recovery_path(path: PathBuf) -> Result<Self, String> {
        Self::build_headless(Some(path))
    }

    fn build_headless(recovery_path: Option<PathBuf>) -> Result<Self, String> {
        let config = RuntimeConfig::headless();
        let scanner_config = config.scanner_config.clone();
        let mut session =
            RuntimeSession::new(config).map_err(|err| format!("初始化无头运行时失败：{err}"))?;
        seed_starter_project(&mut session)?;

        let active_sr = detect_active_sample_rate(&session);
        let initial_revision = session.revision();
        let gui_registry = session.clap_gui_registry();
        let initial_pending = inspect_pending_recovery(recovery_path.as_deref());
        Ok(Self {
            session: Arc::new(Mutex::new(session)),
            ipc_server: Mutex::new(None),
            ipc_session_file: None,
            scanner_config,
            gui_registry,
            plugin_gui: PluginGuiManager::default(),
            active_sample_rate_hz: Arc::new(AtomicU32::new(active_sr.as_u32())),
            last_revision: Arc::new(AtomicU64::new(initial_revision)),
            recovery_path,
            last_saved_revision: Arc::new(AtomicU64::new(initial_revision)),
            last_autosaved_revision: Arc::new(AtomicU64::new(initial_revision)),
            pending_recovery: Arc::new(Mutex::new(initial_pending)),
            shutdown: Arc::new(AtomicBool::new(false)),
            background_threads: Mutex::new(Vec::new()),
        })
    }

    /// 返回桌面端 CLAP 插件原生 GUI 宿主窗口管理器引用。
    pub fn plugin_gui(&self) -> &PluginGuiManager {
        &self.plugin_gui
    }

    /// 生成供前端初始化与增量刷新的完整桌面引导快照。
    pub fn bootstrap_dto(&self) -> Result<DesktopBootstrapDto, String> {
        self.with_session(|session| {
            let project = session
                .project()
                .ok_or_else(|| "当前运行时会话尚未加载工程".to_owned())?;
            let project_dir = session
                .project_dir()
                .map(|dir| dir.to_string_lossy().into_owned());
            let history = history_to_dto(&session.history_status());
            let revision = session.revision();
            self.last_revision.store(revision, Ordering::Release);

            Ok(DesktopBootstrapDto {
                project: project_to_dto_with_gui_state(project, DEFAULT_PROJECT_ID, &|id| {
                    session.clap_slot_gui_state(id)
                }),
                revision: revision as f64,
                project_dir,
                history,
                audio_output_active: session.is_audio_output_active(),
                active_audio_device: session.active_audio_device().map(ToOwned::to_owned),
                last_audio_error: session.last_audio_error().map(ToOwned::to_owned),
                ipc_session_file: self.ipc_session_file.clone(),
                built_in_presets: built_in_preset_summaries(),
                recovery_snapshot: snapshot_pending_recovery(&self.pending_recovery),
            })
        })
    }

    /// 经由统一命令总线执行任意文档或运行时命令，返回序列化后的标准 JSON 响应信封。
    pub fn execute_command_json(
        &self,
        cmd: String,
        args_json: &str,
        dry_run: Option<bool>,
        gesture_id: Option<String>,
    ) -> Result<String, String> {
        let args: Value = if args_json.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(args_json)
                .map_err(|err| format!("命令参数 JSON 解析失败：{err}"))?
        };
        let is_dry_run = dry_run.unwrap_or(false);
        let cmd_name = cmd.clone();
        let mut request = CommandRequest::new(cmd, args).with_dry_run(is_dry_run);
        if let Some(gesture) = gesture_id {
            request = request.with_gesture_id(gesture);
        }

        let (envelope, rev) = self.with_session(|session| {
            let response = session.dispatch_to_json(request);
            self.refresh_active_sample_rate(session);
            let rev = session.revision();
            self.last_revision.store(rev, Ordering::Release);
            Ok((response, rev))
        })?;
        sync_recovery_after_command(
            &cmd_name,
            is_dry_run,
            &envelope,
            rev,
            self.recovery_path.as_deref(),
            &self.last_saved_revision,
            &self.last_autosaved_revision,
            &self.pending_recovery,
        );

        serde_json::to_string(&envelope).map_err(|err| format!("序列化命令响应失败：{err}"))
    }

    /// 恢复磁盘上的崩溃自动保存快照，返回更新后的完整引导快照。
    pub fn recover_autosave(&self) -> Result<DesktopBootstrapDto, String> {
        recover_autosave_blocking(
            &self.session,
            self.recovery_path.as_deref(),
            &self.pending_recovery,
            &self.active_sample_rate_hz,
            &self.last_revision,
            &self.last_saved_revision,
            &self.last_autosaved_revision,
            self.ipc_session_file.clone(),
        )
    }

    /// 放弃并清理磁盘上的崩溃自动保存快照。
    pub fn discard_autosave(&self) -> Result<(), String> {
        discard_autosave_blocking(self.recovery_path.as_deref(), &self.pending_recovery)
    }

    /// 立即尝试执行一次条件自动保存（用于测试与显式检查点）。
    #[cfg(test)]
    pub(crate) fn flush_autosave_now(&self) -> Result<bool, String> {
        let Some(path) = self.recovery_path.as_deref() else {
            return Ok(false);
        };
        try_write_autosave_once(
            &self.session,
            path,
            &self.last_saved_revision,
            &self.last_autosaved_revision,
            &self.pending_recovery,
        )
    }

    /// 在持锁区间内访问 `RuntimeSession`，统一转换互斥锁毒化错误为中文消息。
    pub fn with_session<T>(
        &self,
        action: impl FnOnce(&mut RuntimeSession) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self
            .session
            .lock()
            .map_err(|_| "桌面运行时会话互斥锁异常中断".to_owned())?;
        action(&mut guard)
    }

    /// 返回当前生效音频采样率的原子缓存引用（供遥测线程换算播放头刻数）。
    pub(crate) fn active_sample_rate_atomic(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.active_sample_rate_hz)
    }

    /// 根据当前硬件输出设备或工程采样率同步采样率缓存。
    pub(crate) fn refresh_active_sample_rate(&self, session: &RuntimeSession) {
        let rate = detect_active_sample_rate(session);
        self.active_sample_rate_hz
            .store(rate.as_u32(), Ordering::Release);
    }

    pub(crate) fn clap_gui_registry(&self) -> ClapGuiRegistry {
        self.gui_registry.clone()
    }

    pub(crate) fn last_revision_atomic(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.last_revision)
    }

    /// 无阻塞读取当前工程修订号（会话锁正被后台命令占用时回退到最近缓存值，避免主线程死锁）。
    pub(crate) fn current_revision(&self) -> f64 {
        if let Ok(guard) = self.session.try_lock() {
            let rev = guard.revision();
            self.last_revision.store(rev, Ordering::Release);
            rev as f64
        } else {
            self.last_revision.load(Ordering::Acquire) as f64
        }
    }

    pub(crate) fn session_arc(&self) -> Arc<Mutex<RuntimeSession>> {
        Arc::clone(&self.session)
    }

    pub(crate) fn shutdown_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    pub(crate) fn scanner_config(&self) -> ScannerConfig {
        self.scanner_config.clone()
    }

    pub(crate) fn ipc_session_file_owned(&self) -> Option<String> {
        self.ipc_session_file.clone()
    }

    pub(crate) fn recovery_path_owned(&self) -> Option<PathBuf> {
        self.recovery_path.clone()
    }

    pub(crate) fn last_saved_revision_atomic(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.last_saved_revision)
    }

    pub(crate) fn last_autosaved_revision_atomic(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.last_autosaved_revision)
    }

    pub(crate) fn pending_recovery_arc(&self) -> Arc<Mutex<Option<RecoverySummaryDto>>> {
        Arc::clone(&self.pending_recovery)
    }

    pub(crate) fn register_background_thread(&self, handle: JoinHandle<()>) {
        if let Ok(mut threads) = self.background_threads.lock() {
            threads.push(handle);
        }
    }

    /// 幂等优雅停机：通知退出、回收后台线程、在无未决恢复提示时清理自动保存文件，并关闭本机 IPC 服务端。
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);

        if let Ok(mut threads) = self.background_threads.lock() {
            for handle in threads.drain(..) {
                let _ = handle.join();
            }
        }

        if !has_pending_recovery(&self.pending_recovery)
            && let Some(path) = self.recovery_path.as_deref()
        {
            let _ = clear_recovery_snapshot(path);
        }

        if let Ok(mut server) = self.ipc_server.lock()
            && let Some(mut handle) = server.take()
        {
            handle.shutdown();
        }
    }
}

impl Drop for DesktopState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 初始化开箱可立即弹奏的默认工程：新建 `"未命名工程"`，挂载 `"钢琴"` MIDI 轨与透明多泛音钢琴预设。
fn seed_starter_project(session: &mut RuntimeSession) -> Result<(), String> {
    session
        .execute(CommandRequest::new(
            cmd_ids::PROJECT_CREATE,
            json!({ "name": "未命名工程" }),
        ))
        .map_err(|err| format!("创建默认工程失败：{err}"))?;

    let track_resp = session
        .execute(CommandRequest::new(
            cmd_ids::TRACK_CREATE,
            json!({ "name": "钢琴", "kind": "midi" }),
        ))
        .map_err(|err| format!("创建默认钢琴轨道失败：{err}"))?;

    let track_id = track_resp
        .data
        .get("track_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "创建默认钢琴轨道后未返回有效的 track_id".to_owned())?;

    session
        .execute(CommandRequest::new(
            cmd_ids::DEVICE_ADD_GROUP,
            json!({
                "track_id": track_id,
                "group_id": PRESET_PIANO_TRANSPARENT,
            }),
        ))
        .map_err(|err| format!("挂载透明多泛音钢琴预设失败：{err}"))?;

    Ok(())
}

/// 启动与桌面端共享同一 `RuntimeSession` 的本机鉴权 IPC 服务；受限沙箱无法写会话文件时优雅降级。
fn start_local_ipc(session: &Arc<Mutex<RuntimeSession>>) -> (Option<ServerHandle>, Option<String>) {
    let ipc_session = Arc::clone(session);
    match start_server(move |request| {
        let mut guard = ipc_session
            .lock()
            .map_err(|_| CommandError::InternalError("桌面运行时会话互斥锁异常中断".to_owned()))?;
        guard.execute(request)
    }) {
        Ok(handle) => {
            let path = handle.session_file().to_string_lossy().into_owned();
            (Some(handle), Some(path))
        },
        Err(_) => (None, None),
    }
}

fn detect_active_sample_rate(session: &RuntimeSession) -> SampleRate {
    session.active_sample_rate()
}
