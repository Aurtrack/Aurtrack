use std::path::Path;

use aurtrack_core::{
    AssetId, BusId, Frame, Gain, MidiPitch, NodeId, Pan, ParameterDescriptor, SampleRate, Tempo,
    TempoMap, Tick, TimeSignature, TrackId, Velocity,
};
use aurtrack_doc::{DeviceSlot, MASTER_BUS_ID, Project, TrackKind};
use aurtrack_engine::create_engine_pair;
use aurtrack_host::{
    ClapGuiHandle, ClapGuiRegistry, inspect_plugin_in_process, scan_plugin_isolated_with_config,
};
use aurtrack_io::{MidiMessage, OutputDeviceInfo, list_output_devices};

use crate::engine_sync::build_output_config;
use crate::media;
use crate::plugin::extract_group_parameters;
use crate::{RuntimeError, RuntimeEvent, RuntimeSession, WaveformTile};

impl RuntimeSession {
    /// 返回与当前工程及生效输出采样率同步缓存的 [`TempoMap`] 只读引用（零分配，适用于 60Hz 遥测）。
    pub fn tempo_map(&self) -> &TempoMap {
        &self.cached_tempo_map
    }

    /// 基于缓存的 [`TempoMap`] 计算指定采样帧处的 `(tick, current_bpm, current_time_sig)`。
    pub fn live_tempo_at_frame(&self, frame: Frame) -> (Tick, Tempo, TimeSignature) {
        let tick = self.cached_tempo_map.frame_to_tick(frame);
        let bpm = self.cached_tempo_map.bpm_at_frame(frame);
        let sig = self.cached_tempo_map.time_signature_at_tick(tick);
        (tick, bpm, sig)
    }

    /// 桌面实时交互：拖拽轨道混音推子/声像/静音/独奏时直接下发无锁实时命令，不写入撤销栈。
    pub fn preview_track_mixer(
        &mut self,
        track_id: &TrackId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    ) -> Result<(), RuntimeError> {
        let project = self.require_project()?;
        if project.find_track(track_id).is_none() {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        }
        self.with_engine_control(|control| {
            control.set_track_mixer(track_id, gain, pan, muted, solo)
        })
    }

    /// 桌面实时交互：拖拽总线混音参数时直接下发无锁实时命令（支持 `"bus-master"`）。
    pub fn preview_bus_mixer(
        &mut self,
        bus_id: &BusId,
        gain: Gain,
        pan: Pan,
        muted: bool,
        solo: bool,
    ) -> Result<(), RuntimeError> {
        if bus_id.as_str() == MASTER_BUS_ID {
            return self.preview_master_mixer(gain, pan, muted);
        }
        let project = self.require_project()?;
        if project.find_bus(bus_id).is_none() {
            return Err(RuntimeError::NotFound(format!("总线 `{bus_id}` 不存在")));
        }
        self.with_engine_control(|control| control.set_bus_mixer(bus_id, gain, pan, muted, solo))
    }

    /// 桌面实时交互：实时预览主总线增益、声像与静音状态。
    pub fn preview_master_mixer(
        &mut self,
        gain: Gain,
        pan: Pan,
        muted: bool,
    ) -> Result<(), RuntimeError> {
        self.with_engine_control(|control| control.set_master_mixer(gain, pan, muted))
    }

    /// 桌面实时交互：旋钮拖拽期间直接向音频线程推送设备参数事件，避免高频重建会话。
    pub fn preview_device_param(
        &mut self,
        node_id: &NodeId,
        param_id: u32,
        value: f64,
    ) -> Result<(), RuntimeError> {
        let project = self.require_project()?;
        if find_device_slot(project, node_id).is_none() {
            return Err(RuntimeError::NotFound(format!("设备槽 `{node_id}` 不存在")));
        }
        self.with_engine_control(|control| control.set_device_param(node_id, param_id, value))
    }

    /// 返回运行时会话关联的活跃 CLAP 插件 GUI 句柄注册表。
    pub fn clap_gui_registry(&self) -> ClapGuiRegistry {
        self.gui_registry.clone()
    }

    /// 按设备槽位 ID 在当前工程的轨道、总线与主总线中查找 `DeviceSlot::ClapPlugin` 并解析其活跃 GUI 句柄。
    pub fn resolve_clap_gui(&self, slot_id: &NodeId) -> Option<ClapGuiHandle> {
        let project = self.doc.project()?;
        let DeviceSlot::ClapPlugin {
            plugin_path,
            plugin_id,
            ..
        } = find_device_slot(project, slot_id)?
        else {
            return None;
        };
        self.gui_registry.resolve(slot_id, plugin_path, plugin_id)
    }

    /// 查询指定 CLAP 设备槽位的 `(has_gui, is_open)` 状态；槽位不存在或尚未加载时返回 `(false, false)`。
    pub fn clap_slot_gui_state(&self, slot_id: &NodeId) -> (bool, bool) {
        self.resolve_clap_gui(slot_id)
            .map_or((false, false), |handle| {
                (handle.has_gui(), handle.is_open())
            })
    }

    /// 幂等关闭注册表中全部仍存活且已打开的 CLAP 插件原生 GUI（供桌面端 `RunEvent::Exit` 于主线程调用）。
    pub fn close_all_plugin_guis(&self) {
        self.gui_registry.close_all();
    }

    /// 桌面实时交互：钢琴窗点按或键盘弹奏时即时触发/释放单个试听音符。
    pub fn audition_note(
        &mut self,
        track_id: &TrackId,
        pitch: MidiPitch,
        velocity: Velocity,
        on: bool,
    ) -> Result<(), RuntimeError> {
        let project = self.require_project()?;
        let Some(track) = project.find_track(track_id) else {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        if track.kind != TrackKind::Midi {
            return Err(RuntimeError::InvalidArgs(format!(
                "轨道 `{track_id}` 不是 MIDI 轨道，不支持音符试听"
            )));
        }
        self.with_engine_control(|control| control.audition_note(track_id, pitch, velocity, on))?;
        self.capture_audition_note_if_recording(track_id, pitch, velocity, on);
        Ok(())
    }

    /// 桌面实时交互：向指定 MIDI 轨道发送实时 CC 控制变更（正在录制该轨时同步写入录制缓冲）。
    pub fn audition_midi_cc(
        &mut self,
        track_id: &TrackId,
        controller: u8,
        value: f32,
    ) -> Result<(), RuntimeError> {
        self.ensure_midi_track_for_audition(track_id)?;
        let ctrl = controller & 0x7F;
        let clean = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.with_engine_control(|control| control.audition_midi_cc(track_id, ctrl, clean))?;
        self.capture_audition_midi_message_if_recording(
            track_id,
            MidiMessage::ControlChange {
                channel: 0,
                controller: ctrl,
                value: clean,
            },
        );
        Ok(())
    }

    /// 桌面实时交互：向指定 MIDI 轨道发送实时弯音轮事件（正在录制该轨时同步写入录制缓冲）。
    pub fn audition_pitch_bend(
        &mut self,
        track_id: &TrackId,
        value: f32,
    ) -> Result<(), RuntimeError> {
        self.ensure_midi_track_for_audition(track_id)?;
        let clean = if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.with_engine_control(|control| control.audition_pitch_bend(track_id, clean))?;
        self.capture_audition_midi_message_if_recording(
            track_id,
            MidiMessage::PitchBend {
                channel: 0,
                value: clean,
            },
        );
        Ok(())
    }

    fn ensure_midi_track_for_audition(&self, track_id: &TrackId) -> Result<(), RuntimeError> {
        let project = self.require_project()?;
        let Some(track) = project.find_track(track_id) else {
            return Err(RuntimeError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        if track.kind != TrackKind::Midi {
            return Err(RuntimeError::InvalidArgs(format!(
                "轨道 `{track_id}` 不是 MIDI 轨道，不支持 MIDI 实时试听"
            )));
        }
        Ok(())
    }

    /// 枚举当前主机可用立体声音频输出设备列表。
    #[allow(clippy::unused_self)]
    pub fn list_audio_devices(&self) -> Result<Vec<OutputDeviceInfo>, RuntimeError> {
        Ok(list_output_devices()?)
    }

    /// 切换或启用实时硬件音频输出设备；新设备打开失败时保持既有状态不受影响。
    pub fn select_audio_device(
        &mut self,
        device_name: Option<&str>,
    ) -> Result<String, RuntimeError> {
        let target_sr = predict_device_sample_rate(device_name, self.active_sample_rate());
        let prepared = self.compile_session_for_rate(target_sr)?;
        let (mut new_control, mut new_renderer) = create_engine_pair(prepared, target_sr);

        let _ = new_control.set_metronome(
            self.recording.metronome_enabled,
            self.recording.metronome_gain,
        );
        if self.cached_frame != Frame::ZERO {
            let _ = new_control.seek(self.cached_frame);
        }
        if self.cached_is_playing {
            let _ = new_control.play();
        }

        let output_cfg = build_output_config(device_name);
        let handle = aurtrack_io::spawn_stereo_output(output_cfg, move |slice| {
            new_renderer.process_block(slice);
        })?;

        let actual_sr = handle.sample_rate();
        let active_name = handle.device_name().to_owned();
        if actual_sr != target_sr
            && let Ok(recompiled) = self.compile_session_for_rate(actual_sr)
        {
            new_control.set_meter_sample_rate(actual_sr);
            let _ = new_control.swap_session(recompiled);
        }

        // 先切换控制通道再释放旧音频句柄，保证并发试听调度器始终持有有效控制句柄。
        if let Ok(mut guard) = self.engine_control.lock() {
            *guard = new_control;
        }
        self.audio_output = Some(handle);
        self.headless_renderer = None;
        self.refresh_tempo_map();
        self.pending_seek = (self.cached_frame.as_i64() != 0)
            .then_some((0, self.cached_frame.max(Frame::ZERO).as_i64()));
        self.audio_error = None;
        self.config.audio_output_enabled = true;
        self.config.preferred_device = device_name.map(ToOwned::to_owned);

        self.events.emit(&RuntimeEvent::AudioDeviceChanged {
            device_name: Some(active_name.clone()),
            active: true,
        });
        Ok(active_name)
    }

    /// 查询指定设备槽（透明节点组或 CLAP 插件）的统一参数元数据目录。
    pub fn device_parameters(
        &mut self,
        node_id: &NodeId,
    ) -> Result<Vec<ParameterDescriptor>, RuntimeError> {
        let slot = {
            let project = self.require_project()?;
            find_device_slot(project, node_id)
                .cloned()
                .ok_or_else(|| RuntimeError::NotFound(format!("设备槽 `{node_id}` 不存在")))?
        };

        if let Some(cached) = self.device_params_cache.get(node_id) {
            return Ok(cached.clone());
        }

        let params = match slot {
            DeviceSlot::NodeGroup { group_id, .. } => {
                let project = self.require_project()?;
                let group = project
                    .groups
                    .get(&group_id)
                    .ok_or_else(|| RuntimeError::NotFound(format!("节点组 `{group_id}` 不存在")))?;
                extract_group_parameters(group)
            },
            DeviceSlot::ClapPlugin {
                plugin_id,
                plugin_path,
                ..
            } => self.resolve_clap_parameters(&plugin_path, &plugin_id)?,
            _ => {
                return Err(RuntimeError::InvalidState(
                    "检测到尚未支持的设备槽位类型".to_owned(),
                ));
            },
        };

        self.device_params_cache
            .insert(node_id.clone(), params.clone());
        Ok(params)
    }

    /// 按层级与桶区间切片查询指定媒体素材的立体声波形峰值瓦片。
    pub fn waveform_peaks(
        &mut self,
        asset_id: &AssetId,
        level_index: usize,
        start_bin: usize,
        count: usize,
    ) -> Result<WaveformTile, RuntimeError> {
        media::resolve_waveform_tile(
            asset_id,
            level_index,
            start_bin,
            count,
            self.doc.project(),
            self.doc.project_dir(),
            &self.media_bank,
            &mut self.waveform_cache,
        )
    }

    fn resolve_clap_parameters(
        &mut self,
        plugin_path: &str,
        plugin_id: &str,
    ) -> Result<Vec<ParameterDescriptor>, RuntimeError> {
        let key = (plugin_path.to_owned(), plugin_id.to_owned());
        if let Some(caps) = self.clap_capabilities_cache.get(&key) {
            return Ok(caps.parameters.clone());
        }

        let path = Path::new(plugin_path);
        if let Ok(scanned) = scan_plugin_isolated_with_config(path, &self.config.scanner_config) {
            for info in scanned {
                self.plugin_catalog
                    .insert((info.path.clone(), info.id.clone()), info);
            }
        }
        let caps = inspect_plugin_in_process(path, plugin_id)?;
        let params = caps.parameters.clone();
        self.clap_capabilities_cache.insert(key, caps);
        Ok(params)
    }
}

fn predict_device_sample_rate(device_name: Option<&str>, fallback: SampleRate) -> SampleRate {
    let Ok(devices) = list_output_devices() else {
        return fallback;
    };
    let chosen = match device_name {
        Some(wanted) => devices.iter().find(|dev| dev.name == wanted),
        None => devices.iter().find(|dev| dev.is_default),
    };
    chosen
        .and_then(|dev| SampleRate::new(dev.default_sample_rate).ok())
        .unwrap_or(fallback)
}

pub(crate) fn find_device_slot<'a>(
    project: &'a Project,
    node_id: &NodeId,
) -> Option<&'a DeviceSlot> {
    project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .find(|slot| slot.id() == node_id)
}
