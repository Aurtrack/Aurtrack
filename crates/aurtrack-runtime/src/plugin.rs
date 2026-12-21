use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{
    BlockProcessor, CoreError, DEFAULT_BLOCK_SIZE, EventBuffer, Frame, NodeId, ParamEvent,
    ParameterDescriptor, ProcessContext, SampleRate, StereoBlock, Tempo, safe_clamp_f64,
};
use aurtrack_doc::{DeviceSlot, Project};
use aurtrack_engine::PluginFactory;
use aurtrack_graph::{NodeGroup, SocketType};
use aurtrack_host::{
    ClapGuiRegistry, ClapPluginConfig, ClapPluginProcessor, MainThreadDispatcher, decode_state,
};

use crate::RuntimeError;

/// 单次推送给 CLAP 实例的参数事件分块上限，低于 `ClapPluginProcessor` 内部容量以防截断。
const STATE_CAPTURE_PARAM_CHUNK: usize = 256;

/// 将 `aurtrack-host` 注入 `aurtrack-engine` 的真实 CLAP 插件工厂（组合根）。
#[derive(Debug, Default, Clone)]
pub struct ClapPluginFactory {
    gui_registry: ClapGuiRegistry,
    dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
}

impl ClapPluginFactory {
    /// 使用指定的活跃 GUI 注册表与可选宿主 OS 主线程派发器构造 CLAP 插件工厂。
    pub fn new(
        gui_registry: ClapGuiRegistry,
        dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
    ) -> Self {
        Self {
            gui_registry,
            dispatcher,
        }
    }

    /// 返回工厂关联的活跃 CLAP 插件 GUI 注册表。
    pub fn gui_registry(&self) -> ClapGuiRegistry {
        self.gui_registry.clone()
    }

    fn load_processor(
        &self,
        path: &str,
        plugin_id: &str,
        state_base64: Option<&str>,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<ClapPluginProcessor, CoreError> {
        let mut config = ClapPluginConfig::new(path, plugin_id)
            .with_sample_rate(sample_rate)
            .with_max_block_frames(max_block_frames);
        if let Some(dispatcher) = self.dispatcher.as_ref() {
            config = config.with_main_thread_dispatcher(Arc::clone(dispatcher));
        }
        if let Some(encoded) = state_base64
            && !encoded.trim().is_empty()
        {
            let initial_bytes = decode_state(encoded).map_err(CoreError::from)?;
            config = config.with_initial_state(initial_bytes);
        }

        ClapPluginProcessor::load(config).map_err(CoreError::from)
    }
}

impl PluginFactory for ClapPluginFactory {
    fn load_clap(
        &self,
        path: &str,
        plugin_id: &str,
        state_base64: Option<&str>,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError> {
        let processor =
            self.load_processor(path, plugin_id, state_base64, sample_rate, max_block_frames)?;
        Ok(Box::new(processor))
    }

    fn load_clap_for_slot(
        &self,
        slot_id: &NodeId,
        path: &str,
        plugin_id: &str,
        state_base64: Option<&str>,
        sample_rate: SampleRate,
        max_block_frames: usize,
    ) -> Result<Box<dyn BlockProcessor>, CoreError> {
        let processor =
            self.load_processor(path, plugin_id, state_base64, sample_rate, max_block_frames)?;
        self.gui_registry
            .register(slot_id.clone(), path, plugin_id, &processor.gui_handle());
        Ok(Box::new(processor))
    }
}

/// 临时实例化 CLAP 插件、载入已有状态并应用最新参数覆盖后提取规范 Base64 状态。
///
/// 供 `project.save` 与 `project.export_archive` 在持久化前捕获取证状态，
/// 避免直接修改内存工程或污染撤销历史栈。
pub fn capture_clap_state(
    path: &str,
    plugin_id: &str,
    existing_state_base64: Option<&str>,
    params: &BTreeMap<u32, f64>,
    sample_rate: SampleRate,
) -> Result<Option<String>, RuntimeError> {
    let mut config = ClapPluginConfig::new(path, plugin_id)
        .with_sample_rate(sample_rate)
        .with_max_block_frames(DEFAULT_BLOCK_SIZE);
    if let Some(encoded) = existing_state_base64
        && !encoded.trim().is_empty()
    {
        let initial_bytes = decode_state(encoded)?;
        config = config.with_initial_state(initial_bytes);
    }

    let mut processor = ClapPluginProcessor::load(config)?;
    if !processor.has_state() {
        return Ok(None);
    }

    if !params.is_empty() {
        apply_params_via_silent_process(&mut processor, params, sample_rate)?;
    }

    let captured = processor.save_state_base64()?;
    Ok(captured)
}

/// 判断工程中是否存在任意第三方 CLAP 插件槽位。
pub(crate) fn project_has_clap_plugins(project: &Project) -> bool {
    project
        .tracks
        .iter()
        .flat_map(|track| track.devices.iter())
        .chain(project.buses.iter().flat_map(|bus| bus.devices.iter()))
        .chain(project.master_devices.iter())
        .any(|slot| matches!(slot, DeviceSlot::ClapPlugin { .. }))
}

/// 复制工程文档并刷新全部 CLAP 槽位的规范 Base64 状态，不修改原工程也不污染撤销栈。
pub(crate) fn capture_project_clap_states(project: &Project) -> Result<Project, RuntimeError> {
    let mut enriched = project.clone();
    let sample_rate = enriched.sample_rate;

    for track in &mut enriched.tracks {
        capture_chain_clap_states(&mut track.devices, sample_rate)?;
    }
    for bus in &mut enriched.buses {
        capture_chain_clap_states(&mut bus.devices, sample_rate)?;
    }
    capture_chain_clap_states(&mut enriched.master_devices, sample_rate)?;
    Ok(enriched)
}

/// 直接按与 `aurtrack-dsp` 编译器一致的顺序与规则从 `NodeGroup` 接口提取参数描述符。
///
/// 相比编译整张图，本方法即使采样器尚未绑定素材也可安全返回完整参数元数据。
pub(crate) fn extract_group_parameters(group: &NodeGroup) -> Vec<ParameterDescriptor> {
    let mut parameters = Vec::new();
    for socket in &group.interface.inputs {
        if !matches!(socket.socket_type, SocketType::Control | SocketType::Int) {
            continue;
        }
        let param_id = parameters.len() as u32;
        let min = socket.min.unwrap_or(-1_000_000.0);
        let max = socket.max.unwrap_or(1_000_000.0);
        let default = socket
            .default_value
            .unwrap_or_else(|| safe_clamp_f64(0.0, min, max));
        parameters.push(ParameterDescriptor::new(
            param_id,
            socket.id.clone(),
            socket.name.clone(),
            min,
            max,
            default,
            socket.unit,
        ));
    }
    parameters
}

fn capture_chain_clap_states(
    devices: &mut [DeviceSlot],
    sample_rate: SampleRate,
) -> Result<(), RuntimeError> {
    for slot in devices {
        if let DeviceSlot::ClapPlugin {
            plugin_id,
            plugin_path,
            params,
            state_base64,
            ..
        } = slot
            && let Some(captured) = capture_clap_state(
                plugin_path,
                plugin_id,
                state_base64.as_deref(),
                params,
                sample_rate,
            )?
        {
            *state_base64 = Some(captured);
        }
    }
    Ok(())
}

fn apply_params_via_silent_process(
    processor: &mut ClapPluginProcessor,
    params: &BTreeMap<u32, f64>,
    sample_rate: SampleRate,
) -> Result<(), RuntimeError> {
    let input = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut output = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut events = EventBuffer::with_capacity(0, STATE_CAPTURE_PARAM_CHUNK);
    let context = ProcessContext::new(
        sample_rate,
        DEFAULT_BLOCK_SIZE,
        Frame::ZERO,
        Tempo::DEFAULT,
        false,
    );

    let pairs: Vec<(u32, f64)> = params
        .iter()
        .filter(|(_, value)| value.is_finite())
        .map(|(&id, &value)| (id, value))
        .collect();

    for chunk in pairs.chunks(STATE_CAPTURE_PARAM_CHUNK) {
        events.clear();
        for &(param_id, value) in chunk {
            let _ = events.push_param(ParamEvent::new(0, param_id, value));
        }
        processor.process(&context, input.as_slice(), output.as_slice_mut(), &events)?;
    }
    Ok(())
}
