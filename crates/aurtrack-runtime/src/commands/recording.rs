use aurtrack_command::args::{EmptyArgs, RecordStartArgs, TransportMetronomeSetArgs};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_doc::TrackKind;
use serde_json::json;

use super::{parse_args, to_json};
use crate::recording::{RecordingPhase, RecordingStatus};
use crate::recording_commit::empty_stop_result;
use crate::{RuntimeError, RuntimeSession};

impl RuntimeSession {
    pub(crate) fn execute_transport_metronome_set(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: TransportMetronomeSetArgs = parse_args(request.args)?;
        let (enabled, gain) = if request.dry_run {
            self.preview_metronome(args.enabled, args.gain)
        } else {
            self.set_metronome(args.enabled, args.gain)
                .map_err(RuntimeError::into_command_error)?
        };
        let data = json!({
            "enabled": enabled,
            "gain": gain,
        });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    pub(crate) fn execute_record_start(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: RecordStartArgs = parse_args(request.args)?;
        let count_in_bars = args.count_in_bars.unwrap_or(0);
        if request.dry_run {
            let (track_kind, _tempo, time_sig) = self
                .validate_start_recording(&args.track_id, count_in_bars)
                .map_err(RuntimeError::into_command_error)?;
            let current = self.recording_status();
            let remaining_beats = if count_in_bars > 0 {
                count_in_bars.saturating_mul(u32::from(time_sig.numerator.max(1)))
            } else {
                0
            };
            let armed_track_id = if track_kind == TrackKind::Midi {
                Some(args.track_id.clone())
            } else {
                current.armed_track_id
            };
            let preview = RecordingStatus {
                phase: if count_in_bars > 0 {
                    RecordingPhase::CountingIn
                } else {
                    RecordingPhase::Recording
                },
                track_id: Some(args.track_id),
                count_in_remaining_beats: remaining_beats,
                elapsed_frames: 0,
                metronome_enabled: current.metronome_enabled,
                metronome_gain: current.metronome_gain,
                selected_input_device: current.selected_input_device,
                selected_midi_port: current.selected_midi_port,
                armed_track_id,
                input_peak_left: 0.0,
                input_peak_right: 0.0,
            };
            return Ok(CommandResponse::ok(
                to_json(&preview)?,
                self.doc.revision(),
                true,
            ));
        }

        let status = self
            .start_recording(args.track_id, count_in_bars, args.input_device)
            .map_err(RuntimeError::into_command_error)?;
        Ok(CommandResponse::ok(
            to_json(&status)?,
            self.doc.revision(),
            false,
        ))
    }

    pub(crate) fn execute_record_stop(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: EmptyArgs = parse_args(request.args)?;
        if request.dry_run {
            let data = empty_stop_result(self.recording.target_track_id.as_ref(), 0);
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }
        let outcome = self
            .stop_recording_detailed()
            .map_err(RuntimeError::into_command_error)?;
        Ok(
            CommandResponse::ok(outcome.data, self.doc.revision(), false)
                .with_undo_token(outcome.undo_token)
                .with_warnings(outcome.warnings),
        )
    }

    pub(crate) fn execute_record_state(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: EmptyArgs = parse_args(request.args)?;
        if !request.dry_run {
            self.tick_recording();
        }
        let status = self.recording_status();
        Ok(CommandResponse::ok(
            to_json(&status)?,
            self.doc.revision(),
            request.dry_run,
        ))
    }
}
