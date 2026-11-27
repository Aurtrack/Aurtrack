use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, SampleRate, StereoBlock, StereoSliceMut};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};

use crate::error::IoError;
use crate::format::{OutputDeviceInfo, write_interleaved_stereo};

/// 音频输出流打开配置。
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct OutputConfig {
    /// `None` 表示系统默认输出设备。
    pub device_name: Option<String>,
    /// 期望块大小（帧），默认使用 `DEFAULT_BLOCK_SIZE`。
    pub block_frames: Option<usize>,
}

impl OutputConfig {
    pub fn default_device() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_device_name(mut self, name: impl Into<String>) -> Self {
        self.device_name = Some(name.into());
        self
    }

    #[must_use]
    pub const fn with_block_frames(mut self, frames: usize) -> Self {
        self.block_frames = Some(frames);
        self
    }
}

/// 枚举当前主机所有可用音频输出设备。
pub fn list_output_devices() -> Result<Vec<OutputDeviceInfo>, IoError> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|device| device.name().ok());
    let devices = host
        .output_devices()
        .map_err(|err| IoError::Enumerate(err.to_string()))?;

    let mut result = Vec::new();
    for device in devices {
        let Ok(name) = device.name() else {
            continue;
        };
        let Ok(config) = device.default_output_config() else {
            continue;
        };
        let is_default = default_name.as_deref() == Some(name.as_str());
        result.push(OutputDeviceInfo::new(
            name,
            is_default,
            config.sample_rate().0,
            config.channels(),
        ));
    }
    result.sort_by(|left, right| {
        right
            .is_default
            .cmp(&left.is_default)
            .then(left.name.cmp(&right.name))
    });
    Ok(result)
}

/// 保持立体声音频输出线程存活的可 `Send` 句柄；丢弃时优雅关闭流并回收线程。
pub struct AudioOutputHandle {
    sample_rate: SampleRate,
    channels: u16,
    device_name: String,
    healthy: Arc<AtomicBool>,
    callbacks: Arc<AtomicU64>,
    stop_tx: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for AudioOutputHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioOutputHandle")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("device_name", &self.device_name)
            .field("healthy", &self.is_healthy())
            .field("callbacks", &self.callback_count())
            .finish_non_exhaustive()
    }
}

impl AudioOutputHandle {
    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    pub const fn channels(&self) -> u16 {
        self.channels
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    pub fn callback_count(&self) -> u64 {
        self.callbacks.load(Ordering::Relaxed)
    }
}

impl Drop for AudioOutputHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 在专用线程中打开立体声音频输出设备，并按固定块大小调用渲染回调。
///
/// `cpal::Stream` 在部分平台不是 `Send`，将其封装在专用持有线程内，
/// 控制面只持有轻量的 `AudioOutputHandle`。
pub fn spawn_stereo_output<F>(
    config: OutputConfig,
    render_block: F,
) -> Result<AudioOutputHandle, IoError>
where
    F: FnMut(StereoSliceMut<'_>) + Send + 'static,
{
    let (ready_tx, ready_rx) = mpsc::channel();
    let (stop_tx, stop_rx) = mpsc::channel();
    let healthy = Arc::new(AtomicBool::new(true));
    let callbacks = Arc::new(AtomicU64::new(0));
    let thread_healthy = Arc::clone(&healthy);
    let thread_callbacks = Arc::clone(&callbacks);

    let thread = std::thread::Builder::new()
        .name("aurtrack-audio-io".to_string())
        .spawn(move || {
            match open_stream(&config, render_block, &thread_healthy, &thread_callbacks) {
                Ok(started) => {
                    let meta = (started.sample_rate, started.channels, started.device_name);
                    if ready_tx.send(Ok(meta)).is_err() {
                        return;
                    }
                    let _ = stop_rx.recv();
                    drop(started.stream);
                },
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                },
            }
        })
        .map_err(|err| IoError::BuildStream(err.to_string()))?;

    match ready_rx.recv() {
        Ok(Ok((sample_rate, channels, device_name))) => Ok(AudioOutputHandle {
            sample_rate,
            channels,
            device_name,
            healthy,
            callbacks,
            stop_tx,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        },
        Err(_) => {
            let _ = thread.join();
            Err(IoError::BuildStream("音频输出线程提前退出".to_string()))
        },
    }
}

struct StartedStream {
    stream: Stream,
    sample_rate: SampleRate,
    channels: u16,
    device_name: String,
}

fn open_stream<F>(
    options: &OutputConfig,
    render_block: F,
    healthy: &Arc<AtomicBool>,
    callbacks: &Arc<AtomicU64>,
) -> Result<StartedStream, IoError>
where
    F: FnMut(StereoSliceMut<'_>) + Send + 'static,
{
    let host = cpal::default_host();
    let device = select_device(&host, options.device_name.as_deref())?;
    let device_name = device.name().unwrap_or_else(|_| "unknown".to_string());
    let supported = device
        .default_output_config()
        .map_err(|err| IoError::Config(err.to_string()))?;
    let rate_hz = supported.sample_rate().0;
    let sample_rate = SampleRate::new(rate_hz).map_err(|_| IoError::InvalidSampleRate(rate_hz))?;
    let channels = supported.channels();
    let sample_format = supported.sample_format();
    let block_frames = options
        .block_frames
        .unwrap_or(DEFAULT_BLOCK_SIZE)
        .clamp(16, DEFAULT_BLOCK_SIZE);

    let stream_config = cpal::StreamConfig {
        channels,
        sample_rate: supported.sample_rate(),
        buffer_size: select_low_latency_buffer_size(supported.buffer_size()),
    };

    let stream = match sample_format {
        SampleFormat::F32 => build_typed_stream::<f32, F>(
            &device,
            &stream_config,
            block_frames,
            render_block,
            healthy,
            callbacks,
        )?,
        SampleFormat::I16 => build_typed_stream::<i16, F>(
            &device,
            &stream_config,
            block_frames,
            render_block,
            healthy,
            callbacks,
        )?,
        SampleFormat::U16 => build_typed_stream::<u16, F>(
            &device,
            &stream_config,
            block_frames,
            render_block,
            healthy,
            callbacks,
        )?,
        other => return Err(IoError::UnsupportedFormat(format!("{other:?}"))),
    };

    stream
        .play()
        .map_err(|err| IoError::PlayStream(err.to_string()))?;

    Ok(StartedStream {
        stream,
        sample_rate,
        channels,
        device_name,
    })
}

/// 面向交互式实时试听与键盘弹奏选择低延迟硬件缓冲（目标 256 帧，48 kHz 下约 5.3 ms）。
fn select_low_latency_buffer_size(supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match supported {
        cpal::SupportedBufferSize::Range { min, max } => {
            let target = 256_u32.clamp(*min, *max);
            cpal::BufferSize::Fixed(target)
        },
        cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Default,
    }
}

fn select_device(host: &cpal::Host, requested: Option<&str>) -> Result<cpal::Device, IoError> {
    let Some(wanted) = requested else {
        return host.default_output_device().ok_or(IoError::NoOutputDevice);
    };
    let devices = host
        .output_devices()
        .map_err(|err| IoError::Enumerate(err.to_string()))?;
    for device in devices {
        if device.name().ok().as_deref() == Some(wanted) {
            return Ok(device);
        }
    }
    Err(IoError::DeviceNotFound(wanted.to_string()))
}

fn build_typed_stream<T, F>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    block_frames: usize,
    mut render_block: F,
    healthy: &Arc<AtomicBool>,
    callbacks: &Arc<AtomicU64>,
) -> Result<Stream, IoError>
where
    T: SizedSample + FromSample<f32> + 'static,
    F: FnMut(StereoSliceMut<'_>) + Send + 'static,
{
    let channels = usize::from(config.channels).max(1);
    let mut scratch = StereoBlock::with_capacity(block_frames);
    let err_healthy = Arc::clone(healthy);
    let cb_count = Arc::clone(callbacks);

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                cb_count.fetch_add(1, Ordering::Relaxed);
                let total_frames = data.len() / channels;
                let mut offset = 0;
                while offset < total_frames {
                    let chunk = (total_frames - offset).min(block_frames);
                    if scratch.set_frames(chunk).is_err() {
                        break;
                    }
                    scratch.clear();
                    render_block(scratch.as_slice_mut());
                    let sample_start = offset * channels;
                    let sample_end = (offset + chunk) * channels;
                    write_interleaved_stereo(
                        scratch.as_slice(),
                        &mut data[sample_start..sample_end],
                        channels,
                    );
                    offset += chunk;
                }
            },
            move |_error| {
                err_healthy.store(false, Ordering::Release);
            },
            None,
        )
        .map_err(|err| IoError::BuildStream(err.to_string()))
}
