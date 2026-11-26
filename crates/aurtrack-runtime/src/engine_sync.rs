use aurtrack_command::{CommandError, cmd_ids};
use aurtrack_core::{Frame, SampleRate};
use aurtrack_doc::Project;
use aurtrack_engine::{
    EngineError, LoadedMediaBank, PluginFactory, PreparedSession, TelemetryFrame,
};
use aurtrack_io::{AudioOutputHandle, OutputConfig};

use crate::media;
use crate::{RuntimeError, RuntimeSession};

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

    /// 重新编译实时音频会话并热替换；若仅因外部插件或素材缺失失败则保活旧会话并返回中文警告。
    pub(crate) fn sync_engine_session_soft(&mut self) -> Result<Vec<String>, CommandError> {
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

    fn reset_transport_to_origin(&mut self) {
        self.audition_scheduler.cancel_all();
        let _ = self.with_engine_control(|control| {
            control.stop()?;
            control.seek(Frame::ZERO)
        });
        self.cached_is_playing = false;
        self.cached_frame = Frame::ZERO;
        self.cached_telemetry = TelemetryFrame::empty();
    }

    fn compile_project_for_rate(
        &self,
        project: &Project,
        target_sr: SampleRate,
    ) -> Result<PreparedSession, RuntimeError> {
        if project.sample_rate == target_sr && self.media_bank.sample_rate() == target_sr {
            return Ok(PreparedSession::compile(
                project,
                &self.media_bank,
                self.plugin_factory.as_ref(),
            )?);
        }
        let mut adapted = project.clone();
        adapted.sample_rate = target_sr;
        let aligned_bank =
            media::resample_media_bank_for_rate(&adapted, &self.media_bank, target_sr)?;
        Ok(PreparedSession::compile(
            &adapted,
            &aligned_bank,
            self.plugin_factory.as_ref(),
        )?)
    }

    fn refresh_device_param_cache(&mut self, project: &Project, session: &PreparedSession) {
        self.device_params_cache.clear();
        for slot in project
            .tracks
            .iter()
            .flat_map(|track| track.devices.iter())
            .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        {
            if let Some(params) = session.device_parameters(slot.id()) {
                self.device_params_cache
                    .insert(slot.id().clone(), params.to_vec());
            }
        }
    }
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
