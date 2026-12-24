use std::path::PathBuf;

use aurtrack_command::{CommandError, DocumentSession, cmd_ids};
use aurtrack_core::{Frame, SampleRate, Tempo, TempoMap, TempoPoint, TimeSigPoint, TimeSignature};
use aurtrack_doc::{Project, validate_project};
use aurtrack_engine::{
    EngineError, LoadedMediaBank, PluginFactory, PreparedSession, TelemetryFrame,
};
use aurtrack_io::{AudioOutputHandle, OutputConfig};

use crate::media;
use crate::{RuntimeError, RuntimeEvent, RuntimeSession};

impl RuntimeSession {
    /// 文档发生变更后同步内存媒体仓库与波形缓存（新建清空、打开重载、采样率变化重采样）。
    pub(crate) fn sync_media_after_doc_change(&mut self, cmd_id: &str) -> Result<(), CommandError> {
        match cmd_id {
            cmd_ids::PROJECT_CREATE => {
                if let Some(project) = self.doc.project() {
                    self.media_bank = LoadedMediaBank::new(project.sample_rate);
                }
                self.waveform_cache.clear();
                self.pending_media_bytes.clear();
                self.refresh_tempo_map();
                self.reset_transport_to_origin();
            },
            cmd_ids::PROJECT_OPEN | cmd_ids::PROJECT_IMPORT_ARCHIVE => {
                if let (Some(project), Some(dir)) = (self.doc.project(), self.doc.project_dir()) {
                    let (reloaded_bank, reloaded_peaks) = media::reload_project_media(project, dir)
                        .map_err(RuntimeError::into_command_error)?;
                    self.media_bank = reloaded_bank;
                    self.waveform_cache = reloaded_peaks;
                    self.pending_media_bytes.clear();
                }
                self.refresh_tempo_map();
                self.reset_transport_to_origin();
            },
            _ => {
                if let Some(project) = self.doc.project().cloned()
                    && project.sample_rate != self.media_bank.sample_rate()
                {
                    self.media_bank = media::resample_media_bank_for_rate(
                        &project,
                        &self.media_bank,
                        project.sample_rate,
                    )
                    .map_err(RuntimeError::into_command_error)?;
                }
            },
        }
        Ok(())
    }

    /// 对纯混音/单参数/循环边界变更走无锁实时控制通道，避免每次微调重建整份 DSP 与插件会话。
    /// 返回 `Ok(true)` 表示已通过快速通道完成同步，无需全量 `PreparedSession::compile`。
    pub(crate) fn try_fast_sync_engine(
        &mut self,
        cmd_id: &str,
        raw_args: &serde_json::Value,
    ) -> Result<bool, CommandError> {
        match cmd_id {
            cmd_ids::TRACK_UPDATE => self.fast_sync_track_update(raw_args),
            cmd_ids::BUS_UPDATE => self.fast_sync_bus_update(raw_args),
            cmd_ids::DEVICE_SET_PARAM => self.fast_sync_device_param(raw_args),
            cmd_ids::PROJECT_UPDATE => self.fast_sync_project_update(raw_args),
            _ => Ok(false),
        }
    }

    fn fast_sync_track_update(
        &mut self,
        raw_args: &serde_json::Value,
    ) -> Result<bool, CommandError> {
        if raw_args.get("output_bus").is_some_and(|val| !val.is_null()) {
            return Ok(false);
        }
        let Some(project) = self.doc.project() else {
            return Ok(false);
        };
        let Some(track_id) = raw_args.get("track_id").and_then(serde_json::Value::as_str) else {
            return Ok(false);
        };
        let Some(track) = project.tracks.iter().find(|t| t.id.as_str() == track_id) else {
            return Ok(false);
        };
        self.with_engine_control(|control| {
            control.set_track_mixer(
                &track.id,
                track.mixer.gain,
                track.mixer.pan,
                track.mixer.muted,
                track.mixer.solo,
            )
        })
        .map_err(RuntimeError::into_command_error)?;
        Ok(true)
    }

    fn fast_sync_bus_update(&mut self, raw_args: &serde_json::Value) -> Result<bool, CommandError> {
        if raw_args.get("output_bus").is_some_and(|val| !val.is_null()) {
            return Ok(false);
        }
        let Some(project) = self.doc.project() else {
            return Ok(false);
        };
        let Some(bus_id) = raw_args.get("bus_id").and_then(serde_json::Value::as_str) else {
            return Ok(false);
        };
        if bus_id == aurtrack_doc::MASTER_BUS_ID {
            self.with_engine_control(|control| {
                control.set_master_mixer(
                    project.master.gain,
                    project.master.pan,
                    project.master.muted,
                )
            })
            .map_err(RuntimeError::into_command_error)?;
            return Ok(true);
        }
        let Some(bus) = project.buses.iter().find(|b| b.id.as_str() == bus_id) else {
            return Ok(false);
        };
        self.with_engine_control(|control| {
            control.set_bus_mixer(
                &bus.id,
                bus.mixer.gain,
                bus.mixer.pan,
                bus.mixer.muted,
                bus.mixer.solo,
            )
        })
        .map_err(RuntimeError::into_command_error)?;
        Ok(true)
    }

    fn fast_sync_device_param(
        &mut self,
        raw_args: &serde_json::Value,
    ) -> Result<bool, CommandError> {
        let Some(device_id_str) = raw_args
            .get("device_id")
            .and_then(serde_json::Value::as_str)
        else {
            return Ok(false);
        };
        let Some(param_key) = raw_args.get("param").and_then(serde_json::Value::as_str) else {
            return Ok(false);
        };
        let Some(value) = raw_args.get("value").and_then(serde_json::Value::as_f64) else {
            return Ok(false);
        };
        let Ok(device_id) = aurtrack_core::NodeId::new(device_id_str) else {
            return Ok(false);
        };
        let param_id = if let Ok(numeric) = param_key.parse::<u32>() {
            Some(numeric)
        } else {
            self.device_params_cache.get(&device_id).and_then(|list| {
                list.iter()
                    .find(|desc| desc.key == param_key)
                    .map(|desc| desc.id)
            })
        };
        let Some(param_id) = param_id else {
            return Ok(false);
        };
        self.with_engine_control(|control| control.set_device_param(&device_id, param_id, value))
            .map_err(RuntimeError::into_command_error)?;
        Ok(true)
    }

    fn fast_sync_project_update(
        &mut self,
        raw_args: &serde_json::Value,
    ) -> Result<bool, CommandError> {
        let changes_clock = raw_args
            .get("sample_rate")
            .is_some_and(|val| !val.is_null())
            || raw_args.get("tempo").is_some_and(|val| !val.is_null())
            || raw_args
                .get("time_signature")
                .is_some_and(|val| !val.is_null())
            || raw_args
                .get("auto_crossfade")
                .is_some_and(|val| !val.is_null());
        if changes_clock {
            return Ok(false);
        }
        let Some(project) = self.doc.project() else {
            return Ok(false);
        };
        let loop_start = self.cached_tempo_map.tick_to_frame(project.loop_start);
        let loop_end = self.cached_tempo_map.tick_to_frame(project.loop_end);
        self.with_engine_control(|control| {
            control.set_loop(project.loop_enabled, loop_start, loop_end)?;
            control.set_master_mixer(
                project.master.gain,
                project.master.pan,
                project.master.muted,
            )
        })
        .map_err(RuntimeError::into_command_error)?;
        Ok(true)
    }

    /// 按当前工程与生效输出采样率重新编译并缓存 [`TempoMap`]，避免 60Hz 遥测与走带查询重复编译。
    pub(crate) fn refresh_tempo_map(&mut self) {
        let active_sr = self.active_sample_rate();
        self.cached_tempo_map = match self.doc.project() {
            Some(project) => compile_tempo_map_for_rate(project, active_sr),
            None => TempoMap::constant(Tempo::DEFAULT, TimeSignature::default(), active_sr),
        };
    }

    /// 重新编译实时音频会话并热替换；若仅因外部插件或素材缺失失败则保活旧会话并返回中文警告。
    pub(crate) fn sync_engine_session_soft(&mut self) -> Result<Vec<String>, CommandError> {
        self.refresh_tempo_map();
        let Some(project) = self.doc.project().cloned() else {
            return Ok(Vec::new());
        };
        let target_sr = self
            .audio_output
            .as_ref()
            .map_or(project.sample_rate, AudioOutputHandle::sample_rate);

        match self.compile_project_for_rate(&project, target_sr) {
            Ok(session) => {
                self.refresh_device_param_cache(&project, &session);
                self.with_engine_control(|control| control.swap_session(session))
                    .map_err(RuntimeError::into_command_error)?;
                Ok(Vec::new())
            },
            Err(RuntimeError::Engine(
                err @ (EngineError::PluginLoad { .. } | EngineError::MissingAsset(_)),
            )) => Ok(vec![format!(
                "文档已更新，但实时音频会话同步受阻（保留原播放会话）：{err}"
            )]),
            Err(err) => Err(err.into_command_error()),
        }
    }

    /// 按目标输出采样率编译当前工程会话（无工程时编译空工程会话）。
    pub(crate) fn compile_session_for_rate(
        &self,
        target_sr: SampleRate,
    ) -> Result<PreparedSession, RuntimeError> {
        if let Some(project) = self.doc.project() {
            self.compile_project_for_rate(project, target_sr)
        } else {
            compile_empty_session(target_sr, self.plugin_factory.as_ref())
        }
    }

    /// 将经过校验的新工程或恢复工程安装为当前会话文档，清空撤销历史、同步媒体与实时引擎并广播变更事件。
    pub(crate) fn install_fresh_project(
        &mut self,
        project: Project,
        origin_dir: Option<PathBuf>,
        reason: &str,
    ) -> Result<Vec<String>, RuntimeError> {
        validate_project(&project)?;
        let sample_rate = project.sample_rate;
        let has_assets = !project.assets.is_empty();
        let reload_dir = origin_dir.clone().filter(|dir| has_assets && dir.is_dir());

        self.revision_offset = self.revision();
        let mut next_doc =
            DocumentSession::with_project(project).with_max_history(self.config.max_history);
        next_doc.set_project_dir(origin_dir);
        self.doc = next_doc;

        if let (Some(proj), Some(dir)) = (self.doc.project(), reload_dir.as_deref()) {
            if let Ok((bank, peaks)) = media::reload_project_media(proj, dir) {
                self.media_bank = bank;
                self.waveform_cache = peaks;
            } else {
                self.media_bank = LoadedMediaBank::new(sample_rate);
                self.waveform_cache.clear();
            }
        } else {
            self.media_bank = LoadedMediaBank::new(sample_rate);
            self.waveform_cache.clear();
        }
        self.pending_media_bytes.clear();
        self.reset_transport_to_origin();

        let warnings = self
            .sync_engine_session_soft()
            .map_err(|err| RuntimeError::InvalidState(err.to_string()))?;
        let revision = self.revision();
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision,
            reason: reason.to_owned(),
        });
        Ok(warnings)
    }

    /// 加载崩溃自动保存恢复快照中的工程文档与关联目录（供桌面端恢复流程调用）。
    pub fn load_recovered_project(
        &mut self,
        project: Project,
        origin_dir: Option<PathBuf>,
    ) -> Result<Vec<String>, RuntimeError> {
        self.install_fresh_project(project, origin_dir, "project.recover_autosave")
    }

    pub(crate) fn reset_transport_to_origin(&mut self) {
        self.gui_registry.close_all();
        self.param_feedback.clear();
        self.cancel_recording_and_disarm();
        self.audition_scheduler.cancel_all();
        let mut before_frame = 0_i64;
        let _ = self.with_engine_control(|control| {
            before_frame = control.current_frame_relaxed().as_i64();
            control.stop()?;
            control.seek(Frame::ZERO)
        });
        self.pending_seek = (before_frame != 0).then_some((before_frame, 0));
        self.cached_is_playing = false;
        self.cached_frame = Frame::ZERO;
        self.cached_telemetry = TelemetryFrame::empty();
        self.reset_loudness_meter();
    }

    fn compile_project_for_rate(
        &self,
        project: &Project,
        target_sr: SampleRate,
    ) -> Result<PreparedSession, RuntimeError> {
        if project.sample_rate == target_sr && self.media_bank.sample_rate() == target_sr {
            return Ok(PreparedSession::compile_with_dsp_backend(
                project,
                &self.media_bank,
                self.plugin_factory.as_ref(),
                self.dsp_backend_factory.as_ref(),
            )?);
        }
        let mut adapted = project.clone();
        adapted.sample_rate = target_sr;
        let aligned_bank =
            media::resample_media_bank_for_rate(&adapted, &self.media_bank, target_sr)?;
        Ok(PreparedSession::compile_with_dsp_backend(
            &adapted,
            &aligned_bank,
            self.plugin_factory.as_ref(),
            self.dsp_backend_factory.as_ref(),
        )?)
    }

    fn refresh_device_param_cache(&mut self, project: &Project, session: &PreparedSession) {
        self.device_params_cache.clear();
        for slot in project
            .tracks
            .iter()
            .flat_map(|track| track.devices.iter())
            .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
            .chain(project.master_devices.iter())
        {
            if let Some(params) = session.device_parameters(slot.id()) {
                self.device_params_cache
                    .insert(slot.id().clone(), params.to_vec());
            }
        }
    }
}

/// 按指定采样率编译工程的 [`TempoMap`]；采样率与工程一致时直接复用 `Project::compile_tempo_map()`。
pub(crate) fn compile_tempo_map_for_rate(project: &Project, sample_rate: SampleRate) -> TempoMap {
    if project.sample_rate == sample_rate {
        return project.compile_tempo_map();
    }
    let tempo_points: Vec<TempoPoint> = project
        .tempo_events
        .iter()
        .map(|ev| TempoPoint::new(ev.tick, ev.bpm, ev.curve))
        .collect();
    let time_sig_points: Vec<TimeSigPoint> = project
        .time_sig_events
        .iter()
        .map(|ev| TimeSigPoint::new(ev.tick, ev.signature))
        .collect();
    TempoMap::compile(
        project.tempo,
        project.time_signature,
        &tempo_points,
        &time_sig_points,
        sample_rate,
    )
}

pub(crate) fn build_output_config(device_name: Option<&str>) -> OutputConfig {
    match device_name {
        Some(name) => OutputConfig::default_device().with_device_name(name),
        None => OutputConfig::default_device(),
    }
}

pub(crate) fn compile_empty_session(
    sample_rate: SampleRate,
    plugins: &dyn PluginFactory,
) -> Result<PreparedSession, RuntimeError> {
    let empty_project = Project::new("Untitled").with_sample_rate(sample_rate);
    let empty_bank = LoadedMediaBank::new(sample_rate);
    Ok(PreparedSession::compile(
        &empty_project,
        &empty_bank,
        plugins,
    )?)
}

#[cfg(test)]
mod tests {
    use aurtrack_command::{CommandRequest, cmd_ids};
    use aurtrack_graph::PRESET_SYNTH_BASIC;
    use serde_json::json;

    use crate::{RuntimeConfig, RuntimeSession};

    fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
        match result {
            Ok(value) => value,
            Err(err) => panic!("{ctx}：{err}"),
        }
    }

    #[test]
    fn fast_sync_device_param_reads_device_id_key() {
        let mut session = must_ok(
            RuntimeSession::new(RuntimeConfig::headless()),
            "创建无头会话失败",
        );
        let _ = must_ok(
            session.execute(CommandRequest::new(
                cmd_ids::PROJECT_CREATE,
                json!({ "name": "FastSyncTest" }),
            )),
            "创建工程失败",
        );
        let _ = must_ok(
            session.execute(CommandRequest::new(
                cmd_ids::TRACK_CREATE,
                json!({ "id": "trk-1", "name": "Synth", "kind": "midi" }),
            )),
            "创建轨道失败",
        );
        let _ = must_ok(
            session.execute(CommandRequest::new(
                cmd_ids::DEVICE_ADD_GROUP,
                json!({
                    "id": "dev-1",
                    "track_id": "trk-1",
                    "group_id": PRESET_SYNTH_BASIC
                }),
            )),
            "挂载合成器失败",
        );

        let wrong_key = must_ok(
            session.try_fast_sync_engine(
                cmd_ids::DEVICE_SET_PARAM,
                &json!({ "node_id": "dev-1", "param": "cutoff", "value": 1200.0 }),
            ),
            "错误键不应报错",
        );
        assert!(
            !wrong_key,
            "旧键名 node_id 不应命中 device.set_param 快速通道"
        );

        let right_key = must_ok(
            session.try_fast_sync_engine(
                cmd_ids::DEVICE_SET_PARAM,
                &json!({ "device_id": "dev-1", "param": "cutoff", "value": 1200.0 }),
            ),
            "device_id 快速同步失败",
        );
        assert!(right_key, "device_id 应命中 device.set_param 无锁快速通道");

        let _ = must_ok(
            session.execute(CommandRequest::new(
                cmd_ids::DEVICE_SET_PARAM,
                json!({ "device_id": "dev-1", "param": "cutoff", "value": 1600.0 }),
            )),
            "执行 device.set_param 失败",
        );
    }
}
