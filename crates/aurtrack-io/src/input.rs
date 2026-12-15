use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use aurtrack_core::SampleRate;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::error::IoError;
pub use crate::format::InputDeviceInfo;
use crate::format::{InputMeters, push_interleaved_to_stereo};

/// 默认输入环形缓冲容量（立体声帧数，48 kHz 下约 8 秒）。
const DEFAULT_RING_CAPACITY_FRAMES: usize = 48_000 * 8;

type StartedInput = (Stream, String, SampleRate, u16);

/// 音频输入采集流打开配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct InputConfig {
    /// `None` 表示系统默认输入设备。
    pub device_name: Option<String>,
    /// 环形缓冲容量（交错立体声帧数，最小 1 帧，默认 8 秒 @ 48 kHz）。
    pub ring_capacity_frames: usize,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            device_name: None,
            ring_capacity_frames: DEFAULT_RING_CAPACITY_FRAMES,
        }
    }
}

impl InputConfig {
    pub fn default_device() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_device_name(mut self, name: impl Into<String>) -> Self {
        self.device_name = Some(name.into());
        self
    }

    #[must_use]
    pub const fn with_ring_capacity_frames(mut self, frames: usize) -> Self {
        self.ring_capacity_frames = frames;
        self
    }
}

/// 保持音频输入采集线程存活的可 `Send` 句柄；停止或丢弃时优雅关闭流并回收线程。
pub struct AudioInputHandle {
    stop_tx: Sender<()>,
    thread: Option<JoinHandle<()>>,
    device_name: String,
    sample_rate: SampleRate,
    channels: u16,
    peak_left: Arc<AtomicU32>,
    peak_right: Arc<AtomicU32>,
    dropped_frames: Arc<AtomicU64>,
}

impl fmt::Debug for AudioInputHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioInputHandle")
            .field("device_name", &self.device_name)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("dropped_frames", &self.dropped_frames())
            .finish_non_exhaustive()
    }
}

impl AudioInputHandle {
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub const fn channels(&self) -> u16 {
        self.channels
    }

    /// 原子读取并清零自上次轮询以来的左右声道峰值幅度。
    pub fn take_peaks(&self) -> (f32, f32) {
        let left = f32::from_bits(self.peak_left.swap(0, Ordering::AcqRel));
        let right = f32::from_bits(self.peak_right.swap(0, Ordering::AcqRel));
        (left, right)
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    /// 主动停止采集流并等待持有线程退出。
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioInputHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 枚举当前主机所有可用音频输入设备，默认设备排在首位。
pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>, IoError> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let devices = host
        .input_devices()
        .map_err(|err| IoError::Enumerate(err.to_string()))?;

    let mut result: Vec<_> = devices
        .filter_map(|device| {
            let name = device.name().ok()?;
            let config = device.default_input_config().ok()?;
            let is_default = default_name.as_deref() == Some(name.as_str());
            Some(InputDeviceInfo::new(
                name,
                is_default,
                config.sample_rate().0,
                config.channels(),
            ))
        })
        .collect();
    result.sort_by(|l, r| {
        r.is_default
            .cmp(&l.is_default)
            .then_with(|| l.name.cmp(&r.name))
    });
    Ok(result)
}

/// 在专用线程中打开音频输入设备，将采集样本零分配归一为交错立体声写入 `rtrb`。
pub fn spawn_audio_input(
    config: InputConfig,
) -> Result<(AudioInputHandle, Consumer<f32>), IoError> {
    let ring_samples = config.ring_capacity_frames.max(1).saturating_mul(2);
    let (producer, consumer) = RingBuffer::<f32>::new(ring_samples);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let meters = InputMeters::default();
    let thread_meters = meters.clone();

    let thread = std::thread::Builder::new()
        .name("aurtrack-audio-in".to_string())
        .spawn(
            move || match open_input_stream(&config, producer, &thread_meters) {
                Ok((stream, name, rate, channels)) => {
                    if ready_tx.send(Ok((name, rate, channels))).is_ok() {
                        let _ = stop_rx.recv();
                    }
                    drop(stream);
                },
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                },
            },
        )
        .map_err(|err| IoError::BuildStream(err.to_string()))?;

    match ready_rx.recv() {
        Ok(Ok((device_name, sample_rate, channels))) => Ok((
            AudioInputHandle {
                stop_tx,
                thread: Some(thread),
                device_name,
                sample_rate,
                channels,
                peak_left: meters.peak_left,
                peak_right: meters.peak_right,
                dropped_frames: meters.dropped_frames,
            },
            consumer,
        )),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        },
        Err(_) => {
            let _ = thread.join();
            Err(IoError::BuildStream("音频输入线程提前退出".to_string()))
        },
    }
}

fn open_input_stream(
    options: &InputConfig,
    producer: Producer<f32>,
    meters: &InputMeters,
) -> Result<StartedInput, IoError> {
    let host = cpal::default_host();
    let device = select_input_device(&host, options.device_name.as_deref())?;
    let device_name = device.name().unwrap_or_else(|_| "unknown".to_string());
    let supported = device
        .default_input_config()
        .map_err(|err| IoError::Config(err.to_string()))?;
    let rate_hz = supported.sample_rate().0;
    let sample_rate = SampleRate::new(rate_hz).map_err(|_| IoError::InvalidSampleRate(rate_hz))?;
    let channels = supported.channels();
    if channels == 0 {
        return Err(IoError::Config("音频输入设备声道数为 0".to_string()));
    }
    let sample_format = supported.sample_format();
    let cfg = supported.config();

    let stream = match sample_format {
        SampleFormat::F32 => build_typed_input::<f32>(&device, &cfg, producer, meters)?,
        SampleFormat::I16 => build_typed_input::<i16>(&device, &cfg, producer, meters)?,
        SampleFormat::U16 => build_typed_input::<u16>(&device, &cfg, producer, meters)?,
        other => return Err(IoError::UnsupportedFormat(format!("{other:?}"))),
    };
    stream
        .play()
        .map_err(|err| IoError::PlayStream(err.to_string()))?;
    Ok((stream, device_name, sample_rate, channels))
}

fn select_input_device(
    host: &cpal::Host,
    requested: Option<&str>,
) -> Result<cpal::Device, IoError> {
    let Some(wanted) = requested else {
        return host.default_input_device().ok_or(IoError::NoInputDevice);
    };
    host.input_devices()
        .map_err(|err| IoError::Enumerate(err.to_string()))?
        .find(|device| device.name().ok().as_deref() == Some(wanted))
        .ok_or_else(|| IoError::InputDeviceNotFound(wanted.to_string()))
}

fn build_typed_input<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut producer: Producer<f32>,
    meters: &InputMeters,
) -> Result<Stream, IoError>
where
    T: SizedSample + 'static,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let cb_meters = meters.clone();
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                push_interleaved_to_stereo(data, channels, &mut producer, &cb_meters);
            },
            |_error| {},
            None,
        )
        .map_err(|err| IoError::BuildStream(err.to_string()))
}
