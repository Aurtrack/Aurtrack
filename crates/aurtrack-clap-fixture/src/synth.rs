use std::f64::consts::TAU;
use std::ffi::CStr;
use std::fmt::{self, Write as _};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};

use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::note_ports::{
    NoteDialect, NoteDialects, NotePortInfo, NotePortInfoWriter, PluginNotePorts,
    PluginNotePortsImpl,
};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfo, ParamInfoFlags, ParamInfoWriter, PluginAudioProcessorParams,
    PluginMainThreadParams, PluginParams,
};
use clack_extensions::state::{PluginState, PluginStateImpl};
use clack_plugin::events::Match;
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::plugin::features;
use clack_plugin::prelude::*;
use clack_plugin::stream::{InputStream, OutputStream};
use clack_plugin::utils::Cookie;

pub(crate) const SYNTH_PLUGIN_ID: &str = "dev.aurtrack.fixture.synth";
pub(crate) const AMP_PARAM_ID: u32 = 0;

const MIN_AMP: f64 = 0.0;
const MAX_AMP: f64 = 1.0;
const DEFAULT_AMP: f64 = 0.5;
const MAX_VOICES: usize = 16;

const STATE_MAGIC: [u8; 4] = *b"ATFS";
const STATE_VERSION: u32 = 1;
const STATE_BYTES: usize = 16;

pub(crate) fn descriptor() -> PluginDescriptor {
    PluginDescriptor::new(SYNTH_PLUGIN_ID, "Aurtrack Fixture Synth")
        .with_vendor("Aurtrack")
        .with_version("1.0.0")
        .with_description("立体声正弦波测试乐器（支持采样精确 NoteOn/NoteOff/NoteChoke）")
        .with_features([
            features::INSTRUMENT,
            features::SYNTHESIZER,
            features::STEREO,
        ])
}

#[inline]
fn clamp_amp(value: f64) -> f64 {
    if !value.is_finite() {
        return DEFAULT_AMP;
    }
    value.clamp(MIN_AMP, MAX_AMP)
}

#[inline]
fn midi_key_to_hz(key: u16) -> f64 {
    440.0 * 2.0_f64.powf((f64::from(key) - 69.0) / 12.0)
}

pub(crate) struct SynthPlugin;

impl Plugin for SynthPlugin {
    type AudioProcessor<'a> = SynthAudioProcessor<'a>;
    type Shared<'a> = SynthShared;
    type MainThread<'a> = SynthMainThread<'a>;

    fn declare_extensions(
        builder: &mut PluginExtensions<Self>,
        _shared: Option<&Self::Shared<'_>>,
    ) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginNotePorts>()
            .register::<PluginParams>()
            .register::<PluginState>();
    }
}

pub(crate) struct SynthShared {
    amp_bits: AtomicU64,
}

impl SynthShared {
    pub(crate) fn new() -> Self {
        Self {
            amp_bits: AtomicU64::new(DEFAULT_AMP.to_bits()),
        }
    }

    pub(crate) fn amplitude(&self) -> f64 {
        f64::from_bits(self.amp_bits.load(Ordering::Acquire))
    }

    pub(crate) fn set_amplitude(&self, value: f64) {
        let clamped = clamp_amp(value);
        self.amp_bits.store(clamped.to_bits(), Ordering::Release);
    }

    fn apply_param_events(&self, events: &InputEvents<'_>) {
        for event in events {
            if let Some(CoreEventSpace::ParamValue(param)) = event.as_core_event()
                && param.param_id() == Some(ClapId::new(AMP_PARAM_ID))
            {
                self.set_amplitude(param.value());
            }
        }
    }
}

impl PluginShared<'_> for SynthShared {}

pub(crate) struct SynthMainThread<'a> {
    shared: &'a SynthShared,
}

impl<'a> SynthMainThread<'a> {
    pub(crate) fn new(shared: &'a SynthShared) -> Self {
        Self { shared }
    }
}

impl<'a> PluginMainThread<'a, SynthShared> for SynthMainThread<'a> {}

impl PluginAudioPortsImpl for SynthMainThread<'_> {
    fn count(&self, is_input: bool) -> u32 {
        u32::from(!is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if !is_input && index == 0 {
            writer.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: b"Stereo Out",
                channel_count: 2,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::STEREO),
                in_place_pair: None,
            });
        }
    }
}

impl PluginNotePortsImpl for SynthMainThread<'_> {
    fn count(&self, is_input: bool) -> u32 {
        u32::from(is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if is_input && index == 0 {
            writer.set(&NotePortInfo {
                id: ClapId::new(0),
                name: b"Notes In",
                supported_dialects: NoteDialects::CLAP,
                preferred_dialect: Some(NoteDialect::Clap),
            });
        }
    }
}

impl PluginMainThreadParams for SynthMainThread<'_> {
    fn count(&self) -> u32 {
        1
    }

    fn get_info(&self, param_index: u32, info: &mut ParamInfoWriter) {
        if param_index == 0 {
            info.set(&ParamInfo {
                id: ClapId::new(AMP_PARAM_ID),
                flags: ParamInfoFlags::IS_AUTOMATABLE,
                cookie: Cookie::empty(),
                name: b"Amplitude",
                module: b"",
                min_value: MIN_AMP,
                max_value: MAX_AMP,
                default_value: DEFAULT_AMP,
            });
        }
    }

    fn get_value(&self, param_id: ClapId) -> Option<f64> {
        if param_id == AMP_PARAM_ID {
            Some(self.shared.amplitude())
        } else {
            None
        }
    }

    fn value_to_text(
        &self,
        param_id: ClapId,
        value: f64,
        writer: &mut ParamDisplayWriter,
    ) -> fmt::Result {
        if param_id == AMP_PARAM_ID {
            write!(writer, "{value:.3}")
        } else {
            Err(fmt::Error)
        }
    }

    fn text_to_value(&self, param_id: ClapId, text: &CStr) -> Option<f64> {
        if param_id != AMP_PARAM_ID {
            return None;
        }
        text.to_str()
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .map(clamp_amp)
    }

    fn flush(
        &self,
        input_parameter_changes: &InputEvents,
        _output_parameter_changes: &mut OutputEvents,
    ) {
        self.shared.apply_param_events(input_parameter_changes);
    }
}

impl PluginStateImpl for SynthMainThread<'_> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        let mut payload = [0_u8; STATE_BYTES];
        payload[0..4].copy_from_slice(&STATE_MAGIC);
        payload[4..8].copy_from_slice(&STATE_VERSION.to_le_bytes());
        payload[8..16].copy_from_slice(&self.shared.amplitude().to_le_bytes());
        output
            .write_all(&payload)
            .map_err(|_| PluginError::Message("写入合成器夹具状态失败"))
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        let mut payload = [0_u8; STATE_BYTES];
        input
            .read_exact(&mut payload)
            .map_err(|_| PluginError::Message("读取合成器夹具状态长度不足"))?;
        if payload[0..4] != STATE_MAGIC {
            return Err(PluginError::Message("合成器夹具状态魔数不匹配"));
        }
        let version = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
        if version != STATE_VERSION {
            return Err(PluginError::Message("合成器夹具状态版本不受支持"));
        }
        let amp = f64::from_le_bytes(
            payload[8..16]
                .try_into()
                .map_err(|_| PluginError::Message("合成器夹具状态字节切片无效"))?,
        );
        if !amp.is_finite() || !(MIN_AMP..=MAX_AMP).contains(&amp) {
            return Err(PluginError::Message("合成器夹具状态值超出合法范围"));
        }
        self.shared.set_amplitude(amp);
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    active: bool,
    port_index: u16,
    channel: u16,
    key: u16,
    note_id: Option<u32>,
    velocity: f32,
    phase: f64,
    phase_inc: f64,
}

impl Voice {
    fn pckn(&self) -> Pckn {
        Pckn {
            port_index: Match::Specific(self.port_index),
            channel: Match::Specific(self.channel),
            key: Match::Specific(self.key),
            note_id: self.note_id.map_or(Match::All, Match::Specific),
        }
    }
}

pub(crate) struct SynthAudioProcessor<'a> {
    shared: &'a SynthShared,
    sample_rate: f64,
    voices: [Voice; MAX_VOICES],
    steal_cursor: usize,
}

impl<'a> PluginAudioProcessor<'a, SynthShared, SynthMainThread<'a>> for SynthAudioProcessor<'a> {
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &SynthMainThread<'a>,
        shared: &'a SynthShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        let sample_rate = if audio_config.sample_rate.is_finite() && audio_config.sample_rate > 0.0
        {
            audio_config.sample_rate
        } else {
            48_000.0
        };
        Ok(Self {
            shared,
            sample_rate,
            voices: [Voice::default(); MAX_VOICES],
            steal_cursor: 0,
        })
    }

    fn process(
        &mut self,
        _process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        let frames = audio.frames_count() as usize;
        for batch in events.input.batch() {
            for event in batch.events() {
                self.handle_event(event);
            }

            let start = batch.first_sample().min(frames);
            let end = batch
                .next_batch_first_sample()
                .map_or(frames, |next| next.min(frames));
            if start >= end {
                continue;
            }
            self.render_range(&mut audio, start, end)?;
        }
        Ok(ProcessStatus::Continue)
    }

    fn reset(&mut self) {
        self.voices = [Voice::default(); MAX_VOICES];
        self.steal_cursor = 0;
    }
}

impl SynthAudioProcessor<'_> {
    fn handle_event(&mut self, event: &UnknownEvent) {
        let Some(core_event) = event.as_core_event() else {
            return;
        };
        match core_event {
            CoreEventSpace::NoteOn(note) => {
                let key = note.key().into_specific().unwrap_or(60);
                let velocity = if note.velocity().is_finite() {
                    note.velocity().clamp(0.0, 1.0) as f32
                } else {
                    0.8
                };
                let slot = self
                    .voices
                    .iter()
                    .position(|voice| !voice.active)
                    .unwrap_or_else(|| {
                        let index = self.steal_cursor % MAX_VOICES;
                        self.steal_cursor = self.steal_cursor.wrapping_add(1);
                        index
                    });
                self.voices[slot] = Voice {
                    active: true,
                    port_index: note.port_index().into_specific().unwrap_or(0),
                    channel: note.channel().into_specific().unwrap_or(0),
                    key,
                    note_id: note.note_id().into_specific(),
                    velocity,
                    phase: 0.0,
                    phase_inc: TAU * midi_key_to_hz(key) / self.sample_rate,
                };
            },
            CoreEventSpace::NoteOff(note) => self.stop_matching_voices(&note.pckn()),
            CoreEventSpace::NoteChoke(note) => self.stop_matching_voices(&note.pckn()),
            CoreEventSpace::ParamValue(param)
                if param.param_id() == Some(ClapId::new(AMP_PARAM_ID)) =>
            {
                self.shared.set_amplitude(param.value());
            },
            _ => {},
        }
    }

    fn stop_matching_voices(&mut self, target: &Pckn) {
        for voice in &mut self.voices {
            if voice.active && target.matches(&voice.pckn()) {
                voice.active = false;
            }
        }
    }

    fn render_range(
        &mut self,
        audio: &mut Audio<'_>,
        start: usize,
        end: usize,
    ) -> Result<(), PluginError> {
        let Some(mut port) = audio.output_port(0) else {
            return Ok(());
        };
        let Some(mut channels) = port
            .channels()
            .map_err(|_| PluginError::Message("无效音频输出通道缓冲"))?
            .into_f32()
        else {
            return Ok(());
        };

        let mut iter = channels.iter_mut();
        let (mut left, mut right) = (iter.next(), iter.next());
        let amp = self.shared.amplitude() as f32;

        for index in start..end {
            let mut sum = 0.0_f32;
            for voice in self.voices.iter_mut().filter(|voice| voice.active) {
                sum += (voice.phase.sin() as f32) * voice.velocity * amp;
                voice.phase = (voice.phase + voice.phase_inc) % TAU;
            }
            let sample = sum.clamp(-1.0, 1.0);
            if let Some(ch) = left.as_deref_mut() {
                ch[index] = sample;
            }
            if let Some(ch) = right.as_deref_mut() {
                ch[index] = sample;
            }
        }
        Ok(())
    }
}

impl PluginAudioProcessorParams for SynthAudioProcessor<'_> {
    fn flush(
        &mut self,
        input_parameter_changes: &InputEvents,
        _output_parameter_changes: &mut OutputEvents,
    ) {
        self.shared.apply_param_events(input_parameter_changes);
    }
}
