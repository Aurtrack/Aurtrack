use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};

use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, DocumentSession, ErrorResponse,
    HistoryStatus, cmd_ids, find_command,
};
use aurtrack_core::{
    AssetId, Frame, NodeId, ParameterDescriptor, SampleRate, StereoSliceMut, Tempo, TempoMap,
    TimeSignature,
};
use aurtrack_doc::Project;
use aurtrack_engine::{
    DspBackendFactory, EngineControl, EngineError, EngineRenderer, LiveMeterSnapshot,
    LoadedMediaBank, PluginFactory, TelemetryFrame, create_engine_pair,
};
use aurtrack_host::{ClapGuiRegistry, PluginCapabilities, PluginInfo};
use aurtrack_io::AudioOutputHandle;
use aurtrack_media::WaveformPeaks;
use serde_json::{Value, json};

use crate::RuntimeError;
use crate::audition::AuditionScheduler;
use crate::config::{EventBus, RuntimeConfig, RuntimeEvent};
use crate::dsp_backend::CraneliftDspBackendFactory;
use crate::engine_sync::{build_output_config, compile_empty_session};
use crate::plugin::ClapPluginFactory;
use crate::plugin_feedback::ParamFeedbackTracker;
use crate::recording_io::RecordingController;

/// Aurtrack v1 统一运行时会话：将纯数据文档、音频引擎、媒体仓库、CLAP 宿主与实时硬件输出装配为一体。
///
/// 对外同时提供：
/// - 统一命令面（`execute` / `dispatch_to_json`），供 CLI、IPC、MCP 与桌面端复用；
/// - 桌面实时交互与数据面（`preview_*`、`audition_note`、`poll_telemetry`、`waveform_peaks`、`device_parameters`、`select_audio_device`）。
pub struct RuntimeSession {
    pub(crate) config: RuntimeConfig,
    pub(crate) doc: DocumentSession,
    pub(crate) revision_offset: u64,
    pub(crate) media_bank: LoadedMediaBank,
    pub(crate) waveform_cache: BTreeMap<AssetId, WaveformPeaks>,
    pub(crate) pending_media_bytes: BTreeMap<String, Vec<u8>>,
    pub(crate) gui_registry: ClapGuiRegistry,
    pub(crate) param_feedback: ParamFeedbackTracker,
    pub(crate) plugin_factory: Box<dyn PluginFactory>,
    pub(crate) dsp_backend_factory: Arc<dyn DspBackendFactory>,
    pub(crate) plugin_catalog: BTreeMap<(String, String), PluginInfo>,
    pub(crate) clap_capabilities_cache: BTreeMap<(String, String), PluginCapabilities>,
    pub(crate) device_params_cache: BTreeMap<NodeId, Vec<ParameterDescriptor>>,
    pub(crate) engine_control: Arc<Mutex<EngineControl>>,
    pub(crate) audio_output: Option<AudioOutputHandle>,
    pub(crate) headless_renderer: Option<EngineRenderer>,
    pub(crate) audio_error: Option<String>,
    pub(crate) audition_scheduler: AuditionScheduler,
    pub(crate) cached_telemetry: TelemetryFrame,
    pub(crate) cached_frame: Frame,
    pub(crate) cached_is_playing: bool,
    pub(crate) cached_tempo_map: TempoMap,
    pub(crate) pending_seek: Option<(i64, i64)>,
    pub(crate) recording: RecordingController,
    pub(crate) events: EventBus,
}

impl fmt::Debug for RuntimeSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RuntimeSession")
            .field("revision", &self.revision())
            .field("has_project", &self.doc.project().is_some())
            .field("project_dir", &self.doc.project_dir())
            .field("audio_output_active", &self.is_audio_output_active())
            .field("active_audio_device", &self.active_audio_device())
            .field("audio_error", &self.audio_error)
            .field("media_assets_loaded", &self.media_bank.len())
            .finish_non_exhaustive()
    }
}

impl RuntimeSession {
    /// 按指定配置创建运行时会话。
    ///
    /// 若 `config.audio_output_enabled = true` 但无头环境或硬件设备打开失败，
    /// 会记录 `audio_error` 并优雅回退到无头 `EngineRenderer`，保证会话仍可正常启动。
    pub fn new(config: RuntimeConfig) -> Result<Self, RuntimeError> {
        let gui_registry = ClapGuiRegistry::new();
        let plugin_factory: Box<dyn PluginFactory> = Box::new(ClapPluginFactory::new(
            gui_registry.clone(),
            config.main_thread_dispatcher.clone(),
        ));
        let dsp_backend_factory = config
            .dsp_backend_factory
            .clone()
            .unwrap_or_else(|| Arc::new(CraneliftDspBackendFactory));
        let initial_sr = config.default_sample_rate;
        let doc = DocumentSession::new().with_max_history(config.max_history);
        let media_bank = LoadedMediaBank::new(initial_sr);

        let initial_session = compile_empty_session(initial_sr, plugin_factory.as_ref())?;
        let (mut engine_control, mut engine_renderer) =
            create_engine_pair(initial_session, initial_sr);

        let mut audio_output = None;
        let mut headless_renderer = None;
        let mut audio_error = None;

        if config.audio_output_enabled {
            let output_cfg = build_output_config(config.preferred_device.as_deref());
            match aurtrack_io::spawn_stereo_output(output_cfg, move |slice| {
                engine_renderer.process_block(slice);
            }) {
                Ok(handle) => {
                    if handle.sample_rate() != initial_sr {
                        let aligned =
                            compile_empty_session(handle.sample_rate(), plugin_factory.as_ref())?;
                        engine_control.set_meter_sample_rate(handle.sample_rate());
                        let _ = engine_control.swap_session(aligned);
                    }
                    audio_output = Some(handle);
                },
                Err(io_err) => {
                    audio_error = Some(io_err.to_string());
                    let fallback = compile_empty_session(initial_sr, plugin_factory.as_ref())?;
                    let (fb_control, fb_renderer) = create_engine_pair(fallback, initial_sr);
                    engine_control = fb_control;
                    headless_renderer = Some(fb_renderer);
                },
            }
        } else {
            headless_renderer = Some(engine_renderer);
        }

        let active_sr = audio_output
            .as_ref()
            .map_or(initial_sr, AudioOutputHandle::sample_rate);
        let cached_tempo_map =
            TempoMap::constant(Tempo::DEFAULT, TimeSignature::default(), active_sr);
        let shared_control = Arc::new(Mutex::new(engine_control));
        let audition_scheduler = AuditionScheduler::new(Arc::clone(&shared_control));

        Ok(Self {
            config,
            doc,
            revision_offset: 0,
            media_bank,
            waveform_cache: BTreeMap::new(),
            pending_media_bytes: BTreeMap::new(),
            gui_registry,
            param_feedback: ParamFeedbackTracker::default(),
            plugin_factory,
            dsp_backend_factory,
            plugin_catalog: BTreeMap::new(),
            clap_capabilities_cache: BTreeMap::new(),
            device_params_cache: BTreeMap::new(),
            engine_control: shared_control,
            audio_output,
            headless_renderer,
            audio_error,
            audition_scheduler,
            cached_telemetry: TelemetryFrame::empty(),
            cached_frame: Frame::ZERO,
            cached_is_playing: false,
            cached_tempo_map,
            pending_seek: None,
            recording: RecordingController::default(),
            events: EventBus::default(),
        })
    }

    pub fn project(&self) -> Option<&Project> {
        self.doc.project()
    }

    pub fn project_dir(&self) -> Option<&Path> {
        self.doc.project_dir()
    }

    pub fn revision(&self) -> u64 {
        self.revision_offset.saturating_add(self.doc.revision())
    }

    pub fn is_audio_output_active(&self) -> bool {
        self.audio_output
            .as_ref()
            .is_some_and(AudioOutputHandle::is_healthy)
    }

    pub fn active_audio_device(&self) -> Option<&str> {
        self.audio_output
            .as_ref()
            .map(AudioOutputHandle::device_name)
    }

    pub fn last_audio_error(&self) -> Option<&str> {
        self.audio_error.as_deref()
    }

    pub fn history_status(&self) -> HistoryStatus {
        self.doc.history_status()
    }

    pub fn media_bank(&self) -> &LoadedMediaBank {
        &self.media_bank
    }

    pub fn plugin_factory(&self) -> &dyn PluginFactory {
        self.plugin_factory.as_ref()
    }

    pub fn dsp_backend_factory(&self) -> &dyn DspBackendFactory {
        self.dsp_backend_factory.as_ref()
    }

    /// 订阅运行时事件流（接收端关闭后在下次广播时自动清理）。
    pub fn subscribe_events(&mut self, sender: mpsc::Sender<RuntimeEvent>) {
        self.events.subscribe(sender);
    }

    /// 拉取最新音频遥测帧，并在控制线程集中回收音频线程退回的旧会话与旧处理器。
    pub fn poll_telemetry(&mut self) -> TelemetryFrame {
        let fresh = if let Ok(mut control) = self.engine_control.lock() {
            let _ = control.drain_retired();
            control.poll_telemetry()
        } else {
            None
        };

        if let Some(frame) = fresh {
            if let Some((before, _)) = self.pending_seek
                && frame.transport_frame.as_i64() != before
            {
                self.pending_seek = None;
            }
            self.cached_telemetry = frame;
            self.cached_frame = frame.transport_frame;
            self.cached_is_playing = frame.is_playing;
        } else {
            self.cached_telemetry.transport_frame = self.cached_frame;
            self.cached_telemetry.is_playing = self.cached_is_playing;
        }
        self.tick_recording();
        let _ = self.poll_plugin_param_feedback();
        self.cached_telemetry
    }

    /// 在非实时控制/遥测线程消费主总线采样分流，返回 24 段频谱、BS.1770 LUFS 与相位相关快照。
    pub fn poll_live_meter(&mut self) -> LiveMeterSnapshot {
        if let Ok(mut control) = self.engine_control.lock() {
            control.poll_meter_snapshot()
        } else {
            LiveMeterSnapshot::silent()
        }
    }

    /// 手动重置主总线综合响度（Integrated LUFS）与实时频谱保持状态。
    pub fn reset_loudness_meter(&mut self) {
        if let Ok(mut control) = self.engine_control.lock() {
            control.reset_loudness_meter();
        }
    }

    /// 在无头模式下手动驱动一次实时 `EngineRenderer` 块渲染（用于确定性测试与实时/离线对比）。
    pub fn process_headless_block(
        &mut self,
        output: StereoSliceMut<'_>,
    ) -> Result<(), RuntimeError> {
        let Some(renderer) = self.headless_renderer.as_mut() else {
            return Err(RuntimeError::InvalidState(
                "当前音频输出由实时硬件线程驱动，不可在控制线程直接调用无头块渲染".to_owned(),
            ));
        };
        renderer.process_block(output);
        self.pending_seek = None;
        Ok(())
    }

    /// 执行任意统一命令请求（同时覆盖文档路由与全部运行时路由命令）。
    pub fn execute(&mut self, request: CommandRequest) -> Result<CommandResponse, CommandError> {
        let Some(spec) = find_command(&request.cmd) else {
            return Err(CommandError::UnknownCommand(request.cmd));
        };

        let mut response = match spec.route {
            CommandRoute::Runtime => self.execute_runtime_command(spec.id, request)?,
            CommandRoute::Document => self.execute_document_command(spec.id, request)?,
            _ => {
                return Err(CommandError::InternalError(format!(
                    "遇到尚未支持的命令路由：{:?}",
                    spec.route
                )));
            },
        };
        response.revision = self.revision();
        Ok(response)
    }

    /// 执行命令并返回统一成功/失败 JSON 信封（供 CLI、IPC 与 MCP 桥接层直接转发）。
    pub fn dispatch_to_json(&mut self, request: CommandRequest) -> Value {
        match self.execute(request) {
            Ok(response) => serde_json::to_value(response).unwrap_or_else(|err| {
                json!({
                    "ok": false,
                    "error": {
                        "code": "internal_error",
                        "message": format!("序列化成功响应失败：{err}"),
                    }
                })
            }),
            Err(error) => {
                let err_resp = ErrorResponse::from_error(&error);
                serde_json::to_value(err_resp).unwrap_or_else(|_| {
                    json!({
                        "ok": false,
                        "error": {
                            "code": error.code(),
                            "message": error.message(),
                        }
                    })
                })
            },
        }
    }

    fn execute_runtime_command(
        &mut self,
        cmd_id: &str,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        match cmd_id {
            cmd_ids::TRANSPORT_PLAY => self.execute_transport_play(request),
            cmd_ids::TRANSPORT_STOP => self.execute_transport_stop(request),
            cmd_ids::TRANSPORT_SEEK => self.execute_transport_seek(request),
            cmd_ids::TRANSPORT_STATE => self.execute_transport_state(request),
            cmd_ids::TRANSPORT_AUDITION => self.execute_transport_audition(request),
            cmd_ids::TRANSPORT_METRONOME_SET => self.execute_transport_metronome_set(request),
            cmd_ids::RECORD_START => self.execute_record_start(request),
            cmd_ids::RECORD_STOP => self.execute_record_stop(request),
            cmd_ids::RECORD_STATE => self.execute_record_state(request),
            cmd_ids::TRACK_FREEZE => self.execute_track_freeze(request),
            cmd_ids::RENDER_WAV => self.execute_render_wav(request),
            cmd_ids::RENDER_STEMS => self.execute_render_stems(request),
            cmd_ids::MEDIA_IMPORT => self.execute_media_import(request),
            cmd_ids::MIDI_IMPORT => self.execute_midi_import(request),
            cmd_ids::MIDI_EXPORT => self.execute_midi_export(request),
            cmd_ids::PLUGIN_SCAN => self.execute_plugin_scan(request),
            cmd_ids::PLUGIN_INSPECT => self.execute_plugin_inspect(request),
            cmd_ids::PRESET_EXPORT => self.execute_preset_export(request),
            cmd_ids::PRESET_IMPORT => self.execute_preset_import(request),
            cmd_ids::EXTENSION_LIST => self.execute_extension_list(request),
            cmd_ids::EXTENSION_RUN => self.execute_extension_run(request),
            cmd_ids::CLIP_SLICE_TRANSIENTS => self.execute_clip_slice_transients(request),
            cmd_ids::CLIP_CONSOLIDATE => self.execute_clip_consolidate(request),
            cmd_ids::PROJECT_TEMPLATES => self.execute_project_templates(request),
            cmd_ids::PROJECT_CREATE_FROM_TEMPLATE => {
                self.execute_project_create_from_template(request)
            },
            other => Err(CommandError::UnknownCommand(other.to_owned())),
        }
    }

    fn execute_document_command(
        &mut self,
        cmd_id: &'static str,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        if !request.dry_run {
            if cmd_id == cmd_ids::PROJECT_SAVE {
                return self.execute_project_save_enriched(request);
            }
            if cmd_id == cmd_ids::PROJECT_EXPORT_ARCHIVE {
                return self.execute_project_export_archive_enriched(request);
            }
        }

        let prev_revision = self.revision();
        let raw_args = request.args.clone();
        let mut response = self.doc.execute(request)?;
        let new_revision = self.revision();
        if new_revision == prev_revision {
            return Ok(response);
        }

        self.sync_media_after_doc_change(cmd_id)?;
        let warnings = if self.try_fast_sync_engine(cmd_id, &raw_args)? {
            Vec::new()
        } else {
            self.sync_engine_session_soft()?
        };
        if !warnings.is_empty() {
            response.warnings.extend(warnings);
        }
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision: new_revision,
            reason: cmd_id.to_owned(),
        });
        Ok(response)
    }

    pub fn active_sample_rate(&self) -> SampleRate {
        if let Some(handle) = self.audio_output.as_ref() {
            return handle.sample_rate();
        }
        self.doc
            .project()
            .map_or(self.config.default_sample_rate, |project| {
                project.sample_rate
            })
    }

    pub(crate) fn require_project(&self) -> Result<&Project, RuntimeError> {
        self.doc.project().ok_or_else(|| {
            RuntimeError::NotFound(
                "当前尚未创建或打开工程，请先调用 project.create 或 project.open".to_owned(),
            )
        })
    }

    pub(crate) fn require_project_cmd(&self) -> Result<&Project, CommandError> {
        self.doc.project().ok_or_else(|| {
            CommandError::NotFound(
                "当前尚未创建或打开工程，请先调用 project.create 或 project.open".to_owned(),
            )
        })
    }

    pub(crate) fn current_transport_frame(&self) -> Frame {
        let atomic_frame = self
            .engine_control
            .lock()
            .map_or(self.cached_frame.as_i64(), |control| {
                control.current_frame_relaxed().as_i64()
            });
        if let Some((before, target)) = self.pending_seek
            && atomic_frame == before
        {
            return Frame(target);
        }
        Frame(atomic_frame)
    }

    pub(crate) fn with_engine_control<F>(&self, action: F) -> Result<(), RuntimeError>
    where
        F: FnOnce(&mut EngineControl) -> Result<(), EngineError>,
    {
        let mut guard = self
            .engine_control
            .lock()
            .map_err(|_| RuntimeError::InvalidState("引擎控制句柄互斥锁异常中断".to_owned()))?;
        action(&mut guard)?;
        Ok(())
    }
}

impl Drop for RuntimeSession {
    fn drop(&mut self) {
        self.gui_registry.close_all();
    }
}
