use std::path::PathBuf;
use std::sync::Arc;

use aurtrack_core::{DEFAULT_BLOCK_SIZE, SampleRate};

use crate::main_thread::MainThreadDispatcher;

/// CLAP 插件加载配置。
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct ClapPluginConfig {
    pub path: PathBuf,
    pub plugin_id: String,
    pub sample_rate: SampleRate,
    pub max_block_frames: usize,
    pub initial_state: Option<Vec<u8>>,
    pub main_thread_dispatcher: Option<Arc<dyn MainThreadDispatcher>>,
}

impl ClapPluginConfig {
    pub fn new(path: impl Into<PathBuf>, plugin_id: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            plugin_id: plugin_id.into(),
            sample_rate: SampleRate::DEFAULT,
            max_block_frames: DEFAULT_BLOCK_SIZE,
            initial_state: None,
            main_thread_dispatcher: None,
        }
    }

    #[must_use]
    pub const fn with_sample_rate(mut self, sample_rate: SampleRate) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    #[must_use]
    pub const fn with_max_block_frames(mut self, max_block_frames: usize) -> Self {
        self.max_block_frames = max_block_frames;
        self
    }

    #[must_use]
    pub fn with_initial_state(mut self, state: Vec<u8>) -> Self {
        self.initial_state = Some(state);
        self
    }

    #[must_use]
    pub fn with_main_thread_dispatcher(
        mut self,
        dispatcher: Arc<dyn MainThreadDispatcher>,
    ) -> Self {
        self.main_thread_dispatcher = Some(dispatcher);
        self
    }
}
