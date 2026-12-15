use std::ffi::CStr;
use std::fmt::{self, Write as _};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};

use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::gui::PluginGui;
use clack_extensions::latency::{PluginLatency, PluginLatencyImpl};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfo, ParamInfoFlags, ParamInfoWriter, PluginAudioProcessorParams,
    PluginMainThreadParams, PluginParams,
};
use clack_extensions::state::{PluginState, PluginStateImpl};
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::plugin::features;
use clack_plugin::prelude::*;
use clack_plugin::stream::{InputStream, OutputStream};
use clack_plugin::utils::Cookie;

use crate::gain_gui::GainGui;

pub(crate) const GAIN_PLUGIN_ID: &str = "dev.aurtrack.fixture.gain";
pub(crate) const GAIN_PARAM_ID: u32 = 0;
pub(crate) const GAIN_LATENCY_FRAMES: u32 = 4;

const MIN_GAIN: f64 = 0.0;
const MAX_GAIN: f64 = 2.0;
const DEFAULT_GAIN: f64 = 1.0;

const STATE_MAGIC: [u8; 4] = *b"ATFG";
const STATE_VERSION: u32 = 1;
const STATE_BYTES: usize = 16;

pub(crate) fn descriptor() -> PluginDescriptor {
    PluginDescriptor::new(GAIN_PLUGIN_ID, "Aurtrack Fixture Gain")
        .with_vendor("Aurtrack")
        .with_version("1.0.0")
        .with_description("立体声测试增益效果器（固定 4 帧延迟，支持参数自动化与状态存取）")
        .with_features([features::AUDIO_EFFECT, features::UTILITY, features::STEREO])
}

#[inline]
fn clamp_gain(value: f64) -> f64 {
    if !value.is_finite() {
        return DEFAULT_GAIN;
    }
    value.clamp(MIN_GAIN, MAX_GAIN)
}

pub(crate) struct GainPlugin;

impl Plugin for GainPlugin {
    type AudioProcessor<'a> = GainAudioProcessor<'a>;
    type Shared<'a> = GainShared;
    type MainThread<'a> = GainMainThread<'a>;

    fn declare_extensions(
        builder: &mut PluginExtensions<Self>,
        _shared: Option<&Self::Shared<'_>>,
    ) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<PluginLatency>()
            .register::<PluginGui>();
    }
}

/// 跨线程共享的增益参数状态，使用原子位编码保证主线程与音频线程无锁同步。
pub(crate) struct GainShared {
    gain_bits: AtomicU64,
}

impl GainShared {
    pub(crate) fn new() -> Self {
        Self {
            gain_bits: AtomicU64::new(DEFAULT_GAIN.to_bits()),
        }
    }

    pub(crate) fn gain(&self) -> f64 {
        f64::from_bits(self.gain_bits.load(Ordering::Acquire))
    }

    pub(crate) fn set_gain(&self, value: f64) {
        let clamped = clamp_gain(value);
        self.gain_bits.store(clamped.to_bits(), Ordering::Release);
    }

    fn apply_param_events(&self, events: &InputEvents<'_>) {
        for event in events {
            if let Some(CoreEventSpace::ParamValue(param)) = event.as_core_event()
                && param.param_id() == Some(ClapId::new(GAIN_PARAM_ID))
            {
                self.set_gain(param.value());
            }
        }
    }
}

impl PluginShared<'_> for GainShared {}

pub(crate) struct GainMainThread<'a> {
    shared: &'a GainShared,
    pub(crate) gui: GainGui,
}

impl<'a> GainMainThread<'a> {
    pub(crate) fn new(shared: &'a GainShared) -> Self {
        Self {
            shared,
            gui: GainGui::new(),
        }
    }
}

impl<'a> PluginMainThread<'a, GainShared> for GainMainThread<'a> {}

impl PluginAudioPortsImpl for GainMainThread<'_> {
    fn count(&self, _is_input: bool) -> u32 {
        1
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if index == 0 {
            writer.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: if is_input {
                    b"Stereo In"
                } else {
                    b"Stereo Out"
                },
                channel_count: 2,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::STEREO),
                in_place_pair: None,
            });
        }
    }
}

impl PluginLatencyImpl for GainMainThread<'_> {
    fn get(&self) -> u32 {
        GAIN_LATENCY_FRAMES
    }
}

impl PluginMainThreadParams for GainMainThread<'_> {
    fn count(&self) -> u32 {
        1
    }

    fn get_info(&self, param_index: u32, info: &mut ParamInfoWriter) {
        if param_index == 0 {
            info.set(&ParamInfo {
                id: ClapId::new(GAIN_PARAM_ID),
                flags: ParamInfoFlags::IS_AUTOMATABLE,
                cookie: Cookie::empty(),
                name: b"Gain",
                module: b"",
                min_value: MIN_GAIN,
                max_value: MAX_GAIN,
                default_value: DEFAULT_GAIN,
            });
        }
    }

    fn get_value(&self, param_id: ClapId) -> Option<f64> {
        if param_id == GAIN_PARAM_ID {
            Some(self.shared.gain())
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
        if param_id == GAIN_PARAM_ID {
            write!(writer, "{value:.3}")
        } else {
            Err(fmt::Error)
        }
    }

    fn text_to_value(&self, param_id: ClapId, text: &CStr) -> Option<f64> {
        if param_id != GAIN_PARAM_ID {
            return None;
        }
        text.to_str()
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()
            .map(clamp_gain)
    }

    fn flush(
        &self,
        input_parameter_changes: &InputEvents,
        _output_parameter_changes: &mut OutputEvents,
    ) {
        self.shared.apply_param_events(input_parameter_changes);
    }
}

impl PluginStateImpl for GainMainThread<'_> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        let mut payload = [0_u8; STATE_BYTES];
        payload[0..4].copy_from_slice(&STATE_MAGIC);
        payload[4..8].copy_from_slice(&STATE_VERSION.to_le_bytes());
        payload[8..16].copy_from_slice(&self.shared.gain().to_le_bytes());
        output
            .write_all(&payload)
            .map_err(|_| PluginError::Message("写入增益夹具状态失败"))
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        let mut payload = [0_u8; STATE_BYTES];
        input
            .read_exact(&mut payload)
            .map_err(|_| PluginError::Message("读取增益夹具状态长度不足"))?;
        if payload[0..4] != STATE_MAGIC {
            return Err(PluginError::Message("增益夹具状态魔数不匹配"));
        }
        let version = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
        if version != STATE_VERSION {
            return Err(PluginError::Message("增益夹具状态版本不受支持"));
        }
        let gain = f64::from_le_bytes([
            payload[8],
            payload[9],
            payload[10],
            payload[11],
            payload[12],
            payload[13],
            payload[14],
            payload[15],
        ]);
        if !gain.is_finite() || !(MIN_GAIN..=MAX_GAIN).contains(&gain) {
            return Err(PluginError::Message("增益夹具状态值超出合法范围"));
        }
        self.shared.set_gain(gain);
        Ok(())
    }
}

pub(crate) struct GainAudioProcessor<'a> {
    shared: &'a GainShared,
    // 固定 4 帧立体声延迟环缓冲，使声明的 `latency = 4` 与真实物理冲激响应一致。
    delays: [[f32; GAIN_LATENCY_FRAMES as usize]; 2],
    delay_pos: [usize; 2],
}

impl<'a> PluginAudioProcessor<'a, GainShared, GainMainThread<'a>> for GainAudioProcessor<'a> {
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &GainMainThread<'a>,
        shared: &'a GainShared,
        _audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        Ok(Self {
            shared,
            delays: [[0.0; GAIN_LATENCY_FRAMES as usize]; 2],
            delay_pos: [0; 2],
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
                if let Some(CoreEventSpace::ParamValue(param)) = event.as_core_event()
                    && param.param_id() == Some(ClapId::new(GAIN_PARAM_ID))
                {
                    self.shared.set_gain(param.value());
                }
            }

            let start = batch.first_sample().min(frames);
            let end = batch
                .next_batch_first_sample()
                .map_or(frames, |next| next.min(frames));
            if start >= end {
                continue;
            }

            let gain = self.shared.gain() as f32;
            self.process_range(&mut audio, start, end, gain)?;
        }
        Ok(ProcessStatus::Continue)
    }

    fn reset(&mut self) {
        self.delays = [[0.0; GAIN_LATENCY_FRAMES as usize]; 2];
        self.delay_pos = [0; 2];
    }
}

impl GainAudioProcessor<'_> {
    fn process_range(
        &mut self,
        audio: &mut Audio<'_>,
        start: usize,
        end: usize,
        gain: f32,
    ) -> Result<(), PluginError> {
        let Some(mut port) = audio.port_pair(0) else {
            return Ok(());
        };
        let Some(mut channel_pairs) = port
            .channels()
            .map_err(|_| PluginError::Message("无效音频通道缓冲"))?
            .into_f32()
        else {
            return Ok(());
        };

        let delay_len = GAIN_LATENCY_FRAMES as usize;
        for (ch_index, channel) in channel_pairs.iter_mut().enumerate().take(2) {
            match channel {
                ChannelPair::InputOutput(input, output) => {
                    for index in start..end {
                        let pos = self.delay_pos[ch_index];
                        let delayed = self.delays[ch_index][pos];
                        self.delays[ch_index][pos] = input[index];
                        self.delay_pos[ch_index] = (pos + 1) % delay_len;
                        output[index] = delayed * gain;
                    }
                },
                ChannelPair::InPlace(buffer) => {
                    for sample in &mut buffer[start..end] {
                        let pos = self.delay_pos[ch_index];
                        let delayed = self.delays[ch_index][pos];
                        self.delays[ch_index][pos] = *sample;
                        self.delay_pos[ch_index] = (pos + 1) % delay_len;
                        *sample = delayed * gain;
                    }
                },
                ChannelPair::OutputOnly(output) => {
                    output[start..end].fill(0.0);
                },
                ChannelPair::InputOnly(_) => {},
            }
        }
        Ok(())
    }
}

impl PluginAudioProcessorParams for GainAudioProcessor<'_> {
    fn flush(
        &mut self,
        input_parameter_changes: &InputEvents,
        _output_parameter_changes: &mut OutputEvents,
    ) {
        self.shared.apply_param_events(input_parameter_changes);
    }
}
