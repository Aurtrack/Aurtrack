use crate::{MidiPitch, Velocity};

/// 音频块内的采样精确音符事件。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEvent {
    NoteOn {
        sample_offset: u32,
        note_id: u32,
        pitch: MidiPitch,
        velocity: Velocity,
    },
    NoteOff {
        sample_offset: u32,
        note_id: u32,
        pitch: MidiPitch,
    },
    AllNotesOff {
        sample_offset: u32,
    },
    /// 标准 MIDI 控制变更（CC 0..=127，`value` 归一化为 `0.0..=1.0`）。
    ControlChange {
        sample_offset: u32,
        controller: u8,
        value: f32,
    },
    /// 标准 MIDI 弯音轮（`value` 归一化为 `-1.0..=1.0`，`0.0` 为中心无偏）。
    PitchBend {
        sample_offset: u32,
        value: f32,
    },
}

impl NoteEvent {
    pub const fn sample_offset(&self) -> u32 {
        match *self {
            Self::NoteOn { sample_offset, .. }
            | Self::NoteOff { sample_offset, .. }
            | Self::AllNotesOff { sample_offset }
            | Self::ControlChange { sample_offset, .. }
            | Self::PitchBend { sample_offset, .. } => sample_offset,
        }
    }
}

/// 音频块内的采样精确参数变更事件。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamEvent {
    pub sample_offset: u32,
    pub param_id: u32,
    pub value: f64,
}

impl ParamEvent {
    pub const fn new(sample_offset: u32, param_id: u32, value: f64) -> Self {
        Self {
            sample_offset,
            param_id,
            value,
        }
    }
}

/// 预分配的事件缓冲，供引擎向内置 DSP 与 CLAP 宿主零分配传递音符和参数。
#[derive(Debug, Clone, Default)]
pub struct EventBuffer {
    notes: Vec<NoteEvent>,
    params: Vec<ParamEvent>,
}

impl EventBuffer {
    pub fn with_capacity(note_capacity: usize, param_capacity: usize) -> Self {
        Self {
            notes: Vec::with_capacity(note_capacity),
            params: Vec::with_capacity(param_capacity),
        }
    }

    pub fn clear(&mut self) {
        self.notes.clear();
        self.params.clear();
    }

    /// 音频线程只向预分配容量内写入，超限时静默丢弃以避免触发堆扩容。
    pub fn push_note(&mut self, event: NoteEvent) -> bool {
        if self.notes.len() >= self.notes.capacity() {
            return false;
        }
        self.notes.push(event);
        true
    }

    /// 音频线程只向预分配容量内写入参数事件，不触发堆分配。
    pub fn push_param(&mut self, event: ParamEvent) -> bool {
        if self.params.len() >= self.params.capacity() {
            return false;
        }
        self.params.push(event);
        true
    }

    pub fn notes(&self) -> &[NoteEvent] {
        &self.notes
    }

    pub fn params(&self) -> &[ParamEvent] {
        &self.params
    }

    pub fn sort_by_offset(&mut self) {
        self.notes.sort_unstable_by_key(NoteEvent::sample_offset);
        self.params
            .sort_unstable_by_key(|event| event.sample_offset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_buffer_respects_preallocated_capacity() {
        let mut buffer = EventBuffer::with_capacity(2, 1);
        assert!(buffer.push_note(NoteEvent::AllNotesOff { sample_offset: 12 }));
        assert!(buffer.push_note(NoteEvent::AllNotesOff { sample_offset: 4 }));
        assert!(!buffer.push_note(NoteEvent::AllNotesOff { sample_offset: 0 }));
        buffer.sort_by_offset();
        assert_eq!(buffer.notes()[0].sample_offset(), 4);
        assert_eq!(buffer.notes()[1].sample_offset(), 12);
    }

    #[test]
    fn event_buffer_sorts_note_cc_and_pitch_bend_by_offset() {
        let mut buffer = EventBuffer::with_capacity(4, 0);
        let pitch_bend = NoteEvent::PitchBend {
            sample_offset: 48,
            value: -0.5,
        };
        let note_on = NoteEvent::NoteOn {
            sample_offset: 8,
            note_id: 7,
            pitch: MidiPitch::C4,
            velocity: Velocity::new(0.8),
        };
        let cc = NoteEvent::ControlChange {
            sample_offset: 24,
            controller: 64,
            value: 1.0,
        };

        assert!(buffer.push_note(pitch_bend));
        assert!(buffer.push_note(note_on));
        assert!(buffer.push_note(cc));

        buffer.sort_by_offset();

        assert_eq!(buffer.notes().len(), 3);
        assert_eq!(buffer.notes()[0], note_on);
        assert_eq!(buffer.notes()[1], cc);
        assert_eq!(buffer.notes()[2], pitch_bend);
        assert_eq!(buffer.notes()[0].sample_offset(), 8);
        assert_eq!(buffer.notes()[1].sample_offset(), 24);
        assert_eq!(buffer.notes()[2].sample_offset(), 48);
    }
}
