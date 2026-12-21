use std::time::Duration;

use aurtrack_command::args::{
    TransportAuditionArgs, TransportPlayArgs, TransportSeekArgs, TransportStateArgs,
    TransportStopArgs,
};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_core::{Frame, MidiPitch, Tick, Velocity};
use aurtrack_doc::TrackKind;
use serde_json::json;

use super::parse_args;
use crate::{RecordingPhase, RuntimeError, RuntimeEvent, RuntimeSession};

/// 试听自动释音时长的安全边界（秒），防止极端参数造成过短瞬断或长久悬挂。
const MIN_AUDITION_SECS: f64 = 0.005;
const MAX_AUDITION_SECS: f64 = 30.0;

impl RuntimeSession {
    pub(crate) fn execute_transport_play(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TransportPlayArgs = parse_args(request.args)?;

        let (target_frame, target_tick) = if let Some(from_tick) = args.from_tick {
            if from_tick < Tick::ZERO {
                return Err(CommandError::ValidationFailed(format!(
                    "起播音乐刻不能为负数：{}",
                    from_tick.as_i64()
                )));
            }
            (self.cached_tempo_map.tick_to_frame(from_tick), from_tick)
        } else {
            let frame = self.cached_frame;
            (frame, self.cached_tempo_map.frame_to_tick(frame))
        };

        if !request.dry_run {
            let mut before_frame = None;
            self.with_engine_control(|control| {
                if args.from_tick.is_some() {
                    before_frame = Some(control.current_frame_relaxed().as_i64());
                    control.seek(target_frame)?;
                }
                control.play()
            })
            .map_err(RuntimeError::into_command_error)?;
            if let Some(before) = before_frame {
                let target_i64 = target_frame.max(Frame::ZERO).as_i64();
                self.pending_seek = (before != target_i64).then_some((before, target_i64));
            }
            self.cached_frame = target_frame;
            self.cached_is_playing = true;
            self.cached_telemetry.transport_frame = target_frame;
            self.cached_telemetry.is_playing = true;
            self.events.emit(&RuntimeEvent::TransportChanged {
                is_playing: true,
                frame: target_frame,
                tick: target_tick,
            });
        }

        let data = json!({
            "is_playing": true,
            "frame": target_frame,
            "tick": target_tick,
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    pub(crate) fn execute_transport_stop(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TransportStopArgs = parse_args(request.args)?;

        let was_recording = self.recording.phase == RecordingPhase::Recording;
        if !request.dry_run && self.recording.phase != RecordingPhase::Idle {
            let _ = self
                .stop_recording()
                .map_err(RuntimeError::into_command_error)?;
        }

        let target_frame = if args.rewind {
            self.doc
                .project()
                .filter(|project| project.loop_enabled)
                .map_or(Frame::ZERO, |project| {
                    self.cached_tempo_map.tick_to_frame(project.loop_start)
                })
        } else {
            self.cached_frame
        };
        let target_tick = self.cached_tempo_map.frame_to_tick(target_frame);

        if !request.dry_run && (!was_recording || args.rewind) {
            self.audition_scheduler.cancel_all();
            let mut before_frame = None;
            self.with_engine_control(|control| {
                control.stop()?;
                if args.rewind {
                    before_frame = Some(control.current_frame_relaxed().as_i64());
                    control.seek(target_frame)?;
                }
                Ok(())
            })
            .map_err(RuntimeError::into_command_error)?;
            if let Some(before) = before_frame {
                let target_i64 = target_frame.max(Frame::ZERO).as_i64();
                self.pending_seek = (before != target_i64).then_some((before, target_i64));
            }
            self.cached_is_playing = false;
            self.cached_frame = target_frame;
            self.cached_telemetry.is_playing = false;
            self.cached_telemetry.transport_frame = target_frame;
            self.events.emit(&RuntimeEvent::TransportChanged {
                is_playing: false,
                frame: target_frame,
                tick: target_tick,
            });
        }

        let data = json!({
            "is_playing": false,
            "frame": target_frame,
            "tick": target_tick,
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    pub(crate) fn execute_transport_seek(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TransportSeekArgs = parse_args(request.args)?;
        if args.tick < Tick::ZERO {
            return Err(CommandError::ValidationFailed(format!(
                "目标定位音乐刻不能为负数：{}",
                args.tick.as_i64()
            )));
        }

        let frame = self.cached_tempo_map.tick_to_frame(args.tick);

        if !request.dry_run {
            let mut before_frame = 0_i64;
            self.with_engine_control(|control| {
                before_frame = control.current_frame_relaxed().as_i64();
                control.seek(frame)
            })
            .map_err(RuntimeError::into_command_error)?;
            let target_i64 = frame.max(Frame::ZERO).as_i64();
            self.pending_seek = (before_frame != target_i64).then_some((before_frame, target_i64));
            self.cached_frame = frame;
            self.cached_telemetry.transport_frame = frame;
            self.events.emit(&RuntimeEvent::TransportChanged {
                is_playing: self.cached_is_playing,
                frame,
                tick: args.tick,
            });
        }

        let data = json!({
            "frame": frame,
            "tick": args.tick,
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    pub(crate) fn execute_transport_state(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: TransportStateArgs = parse_args(request.args)?;
        let telemetry = self.poll_telemetry();
        let sr = self.active_sample_rate();
        let (loop_enabled, loop_start_tick, loop_end_tick) = self
            .doc
            .project()
            .map_or((false, Tick::ZERO, Tick::ZERO), |project| {
                (project.loop_enabled, project.loop_start, project.loop_end)
            });
        let (tick, tempo, time_sig) = self.live_tempo_at_frame(telemetry.transport_frame);
        let track_peaks: Vec<[f32; 2]> = (0..telemetry.track_count)
            .filter_map(|idx| telemetry.track_peak(idx).map(|(l, r)| [l, r]))
            .collect();
        let bus_peaks: Vec<[f32; 2]> = (0..telemetry.bus_count)
            .filter_map(|idx| telemetry.bus_peak(idx).map(|(l, r)| [l, r]))
            .collect();

        let data = json!({
            "is_playing": telemetry.is_playing,
            "frame": telemetry.transport_frame,
            "tick": tick,
            "sample_rate": sr,
            "tempo_bpm": tempo.as_f64(),
            "time_sig_num": time_sig.numerator,
            "time_sig_den": time_sig.denominator,
            "loop_enabled": loop_enabled,
            "loop_start_tick": loop_start_tick,
            "loop_end_tick": loop_end_tick,
            "master_peak": [telemetry.master_peak.0, telemetry.master_peak.1],
            "track_peaks": track_peaks,
            "bus_peaks": bus_peaks,
            "audio_output_active": self.is_audio_output_active(),
            "audio_device": self.active_audio_device(),
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    pub(crate) fn execute_transport_audition(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TransportAuditionArgs = parse_args(request.args)?;
        let project = self.require_project_cmd()?;
        let Some(track) = project.find_track(&args.track_id) else {
            return Err(CommandError::NotFound(format!(
                "轨道 `{}` 不存在",
                args.track_id
            )));
        };
        if track.kind != TrackKind::Midi {
            return Err(CommandError::ValidationFailed(format!(
                "轨道 `{}` 不是 MIDI 轨道，不支持音符试听",
                args.track_id
            )));
        }

        let pitch = MidiPitch::new(args.pitch.as_u8())?;
        let velocity = validate_audition_velocity(args.velocity)?;
        let duration_ticks = args.duration_ticks.unwrap_or(Tick(480));
        if duration_ticks < Tick::ZERO {
            return Err(CommandError::ValidationFailed(format!(
                "试听音符持续音乐刻不能为负数：{}",
                duration_ticks.as_i64()
            )));
        }

        let sr = self.active_sample_rate();
        if !request.dry_run {
            self.with_engine_control(|control| {
                control.audition_note(&args.track_id, pitch, velocity, true)
            })
            .map_err(RuntimeError::into_command_error)?;

            if duration_ticks > Tick::ZERO && self.is_audio_output_active() {
                let current_frame = self.current_transport_frame();
                let current_tick = self.cached_tempo_map.frame_to_tick(current_frame);
                let end_frame = self
                    .cached_tempo_map
                    .tick_to_frame(current_tick.saturating_add(duration_ticks));
                let span_frames = end_frame.as_i64().saturating_sub(current_frame.as_i64());
                let secs = Frame(span_frames.max(0))
                    .to_seconds(sr)
                    .clamp(MIN_AUDITION_SECS, MAX_AUDITION_SECS);
                self.audition_scheduler.schedule_note_off(
                    args.track_id.clone(),
                    pitch,
                    Duration::from_secs_f64(secs),
                );
            }
        }

        let data = json!({
            "track_id": args.track_id,
            "pitch": pitch,
            "velocity": velocity,
            "duration_ticks": duration_ticks,
            "triggered": !request.dry_run,
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }
}

fn validate_audition_velocity(velocity: Option<Velocity>) -> Result<Velocity, CommandError> {
    let Some(vel) = velocity else {
        return Ok(Velocity::default());
    };
    let raw = vel.as_f32();
    if !raw.is_finite() || !(0.0..=1.0).contains(&raw) {
        return Err(CommandError::ValidationFailed(format!(
            "试听音符力度非法：{raw}（须落在 [0.0, 1.0] 之间）"
        )));
    }
    Ok(Velocity::new(raw))
}
