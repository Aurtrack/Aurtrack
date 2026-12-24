use std::mem;

use aurtrack_core::{Frame, NoteEvent, safe_clamp_f32};
use aurtrack_doc::MASTER_BUS_ID;

use crate::control::{InlineId, RealtimeCommand, RetiredResource};
use crate::session::{BusTarget, CompiledBus, CompiledDevice, PreparedSession};

use super::EngineRenderer;

impl EngineRenderer {
    /// 消费无锁命令队列中的全部挂起控制消息（严格零堆分配、零堆释放）。
    pub(super) fn drain_commands(&mut self) {
        while let Ok(command) = self.channels.command_rx.pop() {
            self.apply_command(command);
        }
    }

    fn apply_command(&mut self, command: RealtimeCommand) {
        match command {
            RealtimeCommand::Play => {
                self.is_playing = true;
            },
            RealtimeCommand::Stop => {
                if self.is_playing {
                    self.is_playing = false;
                    self.schedule_all_notes_off();
                }
                self.metronome.reset_cursor();
                self.sync_transport_frame_atomic();
            },
            RealtimeCommand::Seek(target) => {
                self.transport_frame = target.max(Frame::ZERO);
                self.metronome.reset_cursor();
                self.sync_transport_frame_atomic();
                if self.is_playing {
                    self.schedule_all_notes_off();
                }
            },
            RealtimeCommand::SetLoop {
                enabled,
                start,
                end,
            } => {
                let safe_start = start.max(Frame::ZERO);
                if !enabled || end > safe_start {
                    self.loop_enabled = enabled;
                    self.loop_start = safe_start;
                    self.loop_end = end;
                }
            },
            RealtimeCommand::SetTrackMixer {
                track_id,
                gain,
                pan,
                muted,
                solo,
            } => self.apply_track_mixer(track_id, gain, pan, muted, solo),
            RealtimeCommand::SetBusMixer {
                bus_id,
                gain,
                pan,
                muted,
                solo,
            } => self.apply_bus_mixer(bus_id, gain, pan, muted, solo),
            RealtimeCommand::SetMasterGain(gain) => {
                let pan = self.session.master_mixer.pan;
                let muted = self.session.master_mixer.muted;
                self.session
                    .master_mixer
                    .update(gain, pan, muted, false, !muted);
            },
            RealtimeCommand::SetMasterMixer { gain, pan, muted } => {
                self.session
                    .master_mixer
                    .update(gain, pan, muted, false, !muted);
            },
            RealtimeCommand::SetDeviceParam {
                node_id,
                param_id,
                value,
            } => self.apply_device_param(node_id, param_id, value),
            RealtimeCommand::AuditionNote {
                track_id,
                pitch,
                velocity,
                on,
            } => self.apply_audition_note(track_id, pitch, velocity, on),
            RealtimeCommand::AuditionMidiCc {
                track_id,
                controller,
                value,
            } => self.apply_audition_event(
                track_id,
                NoteEvent::ControlChange {
                    sample_offset: 0,
                    controller: controller & 0x7F,
                    value: safe_clamp_f32(value, 0.0, 1.0),
                },
            ),
            RealtimeCommand::AuditionPitchBend { track_id, value } => self.apply_audition_event(
                track_id,
                NoteEvent::PitchBend {
                    sample_offset: 0,
                    value: safe_clamp_f32(value, -1.0, 1.0),
                },
            ),
            RealtimeCommand::SetMetronome { enabled, gain } => {
                self.metronome.set_config(enabled, gain);
            },
            RealtimeCommand::TriggerMetronomeClick { accent } => {
                self.metronome.trigger_click(accent);
            },
            RealtimeCommand::SwapSession(new_session) => self.apply_swap_session(new_session),
        }
    }

    pub(super) fn schedule_all_notes_off(&mut self) {
        for track in &mut self.session.tracks {
            if !track.is_frozen {
                track.pending_all_notes_off = true;
            }
        }
    }

    fn apply_track_mixer(
        &mut self,
        track_id: InlineId,
        gain: aurtrack_core::Gain,
        pan: aurtrack_core::Pan,
        muted: bool,
        solo: bool,
    ) {
        let target_id = track_id.as_str();
        let Some(track) = self
            .session
            .tracks
            .iter_mut()
            .find(|track| track.id.as_str() == target_id)
        else {
            return;
        };
        track.mixer.update(gain, pan, muted, solo, !muted);
        // 统一刷新全部轨道可听性，以正确反映 Solo 状态变化。
        self.session.refresh_track_solo_state();
    }

    fn apply_bus_mixer(
        &mut self,
        bus_id: InlineId,
        gain: aurtrack_core::Gain,
        pan: aurtrack_core::Pan,
        muted: bool,
        solo: bool,
    ) {
        let target_id = bus_id.as_str();
        let Some(bus) = self
            .session
            .buses
            .iter_mut()
            .find(|bus| bus.id.as_str() == target_id)
        else {
            return;
        };
        bus.mixer.update(gain, pan, muted, solo, !muted);
        self.session.refresh_bus_solo_state();
    }

    fn apply_device_param(&mut self, node_id: InlineId, param_id: u32, value: f64) {
        let target_id = node_id.as_str();
        for track in &mut self.session.tracks {
            if let Some(device) = track
                .devices
                .iter_mut()
                .find(|dev| dev.id.as_str() == target_id)
            {
                device.enqueue_param_rt(param_id, value);
                return;
            }
        }
        for bus in &mut self.session.buses {
            if let Some(device) = bus
                .devices
                .iter_mut()
                .find(|dev| dev.id.as_str() == target_id)
            {
                device.enqueue_param_rt(param_id, value);
                return;
            }
        }
        if let Some(device) = self
            .session
            .master_devices
            .iter_mut()
            .find(|dev| dev.id.as_str() == target_id)
        {
            device.enqueue_param_rt(param_id, value);
        }
    }

    fn apply_audition_note(
        &mut self,
        track_id: InlineId,
        pitch: aurtrack_core::MidiPitch,
        velocity: aurtrack_core::Velocity,
        on: bool,
    ) {
        let target_id = track_id.as_str();
        if let Some(track) = self
            .session
            .tracks
            .iter_mut()
            .find(|track| track.id.as_str() == target_id)
            && !track.is_frozen
        {
            track.enqueue_audition_rt(pitch, velocity, on);
        }
    }

    fn apply_audition_event(&mut self, track_id: InlineId, event: NoteEvent) {
        let target_id = track_id.as_str();
        if let Some(track) = self
            .session
            .tracks
            .iter_mut()
            .find(|track| track.id.as_str() == target_id)
            && !track.is_frozen
        {
            track.enqueue_audition_event_rt(event);
        }
    }

    /// 热替换播放会话：按稳定 `NodeId` 与结构指纹迁走活跃处理器并保留平滑器/PDC 状态，
    /// 随后将整份旧会话推回控制线程释放，音频线程全程零分配、零释放、不断音。
    fn apply_swap_session(&mut self, mut new_session: Box<PreparedSession>) {
        migrate_session_state(&mut self.session, &mut new_session);

        // 同步走带元信息，但保持当前 `transport_frame` 与 `is_playing` 不间断。
        self.loop_enabled = new_session.loop_enabled;
        self.loop_start = new_session.loop_start;
        self.loop_end = new_session.loop_end;
        self.sample_rate = new_session.sample_rate;
        self.metronome.set_sample_rate(new_session.sample_rate);

        let retired_old = mem::replace(&mut self.session, new_session);
        // 将旧会话（含未迁移的旧处理器与换出的空白新处理器）退回控制线程释放。
        let _ = self
            .channels
            .retired_tx
            .push(RetiredResource::Session(retired_old));
    }
}

fn migrate_session_state(old: &mut PreparedSession, new: &mut PreparedSession) {
    new.master_mixer.inherit_from(&old.master_mixer);

    for new_track in &mut new.tracks {
        if let Some(old_track) = old.tracks.iter_mut().find(|t| t.id == new_track.id) {
            new_track.mixer.inherit_from(&old_track.mixer);
            if old_track.output_pdc.delay_frames() == new_track.output_pdc.delay_frames() {
                mem::swap(&mut old_track.output_pdc, &mut new_track.output_pdc);
            }
            for new_send in &mut new_track.sends {
                let new_target = bus_target_id(&new.buses, new_send.target);
                if let Some(old_send) = old_track.sends.iter_mut().find(|send| {
                    bus_target_id(&old.buses, send.target) == new_target
                        && send.pre_fader == new_send.pre_fader
                        && send.pdc.delay_frames() == new_send.pdc.delay_frames()
                }) {
                    mem::swap(&mut old_send.pdc, &mut new_send.pdc);
                }
            }
            // 仅在轨道保持未冻结时保留挂起试听队列与 `AllNotesOff`；
            // 冻结/解冻切换时清零音符队列，旧会话中的活体设备随 `retired_old` 退回控制线程释放。
            if !old_track.is_frozen && !new_track.is_frozen {
                new_track.audition_queue = old_track.audition_queue;
                new_track.audition_len = old_track.audition_len;
                new_track.pending_all_notes_off = old_track.pending_all_notes_off;
            }
        }
        for new_dev in &mut new_track.devices {
            try_migrate_device(old, new_dev);
        }
    }

    migrate_buses_state(old, new);

    for new_dev in &mut new.master_devices {
        try_migrate_device(old, new_dev);
    }
}

fn migrate_buses_state(old: &mut PreparedSession, new: &mut PreparedSession) {
    for new_idx in 0..new.buses.len() {
        let Some(old_idx) = old.buses.iter().position(|b| b.id == new.buses[new_idx].id) else {
            continue;
        };
        let old_mixer = old.buses[old_idx].mixer;
        new.buses[new_idx].mixer.inherit_from(&old_mixer);
        if old.buses[old_idx].output_pdc.delay_frames()
            == new.buses[new_idx].output_pdc.delay_frames()
        {
            mem::swap(
                &mut old.buses[old_idx].output_pdc,
                &mut new.buses[new_idx].output_pdc,
            );
        }
        for send_idx in 0..new.buses[new_idx].sends.len() {
            let new_send_target = new.buses[new_idx].sends[send_idx].target;
            let new_pre_fader = new.buses[new_idx].sends[send_idx].pre_fader;
            let new_delay = new.buses[new_idx].sends[send_idx].pdc.delay_frames();
            let new_target_id = bus_target_id(&new.buses, new_send_target);
            let old_send_idx = old.buses[old_idx].sends.iter().position(|send| {
                bus_target_id(&old.buses, send.target) == new_target_id
                    && send.pre_fader == new_pre_fader
                    && send.pdc.delay_frames() == new_delay
            });
            if let Some(old_s) = old_send_idx {
                mem::swap(
                    &mut old.buses[old_idx].sends[old_s].pdc,
                    &mut new.buses[new_idx].sends[send_idx].pdc,
                );
            }
        }
    }

    for new_bus in &mut new.buses {
        for new_dev in &mut new_bus.devices {
            try_migrate_device(old, new_dev);
        }
    }
}

fn bus_target_id(buses: &[CompiledBus], target: BusTarget) -> Option<&str> {
    match target {
        BusTarget::Master => Some(MASTER_BUS_ID),
        BusTarget::Bus(idx) => buses.get(idx).map(|b| b.id.as_str()),
    }
}

/// 按稳定 `NodeId` 在旧会话中搜索匹配且结构指纹一致的设备槽；命中则无缝交换处理器所有权。
fn try_migrate_device(old: &mut PreparedSession, new_dev: &mut CompiledDevice) {
    let Some(old_dev) = find_device_mut(old, new_dev.id.as_str()) else {
        return;
    };
    if old_dev.signature != new_dev.signature {
        return;
    }

    // 交换处理器指针：旧会话存活的包络/声部/延迟尾音迁入新会话，新空白实例进入旧会话待回收。
    mem::swap(&mut old_dev.processor, &mut new_dev.processor);
    if old_dev.sidechain_pdc.delay_frames() == new_dev.sidechain_pdc.delay_frames() {
        mem::swap(&mut old_dev.sidechain_pdc, &mut new_dev.sidechain_pdc);
    }
    // 继承旧处理器尚未消费的实时手势参数，再按需把文档变更的参数差量同步入队。
    new_dev.pending_initial_params = false;
    new_dev.pending_param_events = old_dev.pending_param_events;
    new_dev.pending_param_len = old_dev.pending_param_len;

    for idx in 0..new_dev.target_params.len() {
        let (param_id, new_value) = new_dev.target_params[idx];
        let changed = old_dev
            .find_target_param(param_id)
            .is_none_or(|old_value| (old_value - new_value).abs() > 1.0e-12);
        // 若参数在旧会话受自动化驱动而新会话已移除/禁用其通道，须恢复文档静态目标值。
        let released_from_auto =
            old_dev.has_param_automation(param_id) && !new_dev.has_param_automation(param_id);
        if changed || released_from_auto {
            enqueue_param_only(new_dev, param_id, new_value);
        }
    }
}

fn enqueue_param_only(device: &mut CompiledDevice, param_id: u32, value: f64) {
    if !value.is_finite() {
        return;
    }
    for slot in &mut device.pending_param_events[..device.pending_param_len] {
        if slot.param_id == param_id {
            slot.value = value;
            return;
        }
    }
    if device.pending_param_len < device.pending_param_events.len() {
        device.pending_param_events[device.pending_param_len] =
            aurtrack_core::ParamEvent::new(0, param_id, value);
        device.pending_param_len += 1;
    }
}

fn find_device_mut<'a>(
    session: &'a mut PreparedSession,
    node_id: &str,
) -> Option<&'a mut CompiledDevice> {
    for track in &mut session.tracks {
        if let Some(dev) = track
            .devices
            .iter_mut()
            .find(|dev| dev.id.as_str() == node_id)
        {
            return Some(dev);
        }
    }
    for bus in &mut session.buses {
        if let Some(dev) = bus
            .devices
            .iter_mut()
            .find(|dev| dev.id.as_str() == node_id)
        {
            return Some(dev);
        }
    }
    session
        .master_devices
        .iter_mut()
        .find(|dev| dev.id.as_str() == node_id)
}
