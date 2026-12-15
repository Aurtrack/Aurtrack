use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use clack_host::prelude::*;

use crate::clap_handlers::{ClapHost, lock_unpoisoned};
use crate::config::ClapPluginConfig;
use crate::error::HostError;
use crate::gui_host::destroy_plugin_gui;
use crate::main_thread_ops::{
    LoadedSnapshot, initialize_instance, insert_external_instance, remove_external_instance,
    with_external_instance,
};

static NEXT_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

/// 宿主 OS UI 主线程派发器（桌面端接入 Tauri `run_on_main_thread`，确保 CLAP `[main-thread]` 与原生 GUI 严格同线程运行）。
pub trait MainThreadDispatcher: Send + Sync + std::fmt::Debug {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>);
    fn is_main_thread(&self) -> bool;
}

type MainTask = Box<dyn FnOnce(&mut PluginInstance<ClapHost>) + Send>;

enum MainCommand {
    Run(MainTask),
    Shutdown {
        stopped: Option<StoppedPluginAudioProcessor<ClapHost>>,
        reply: Sender<()>,
    },
}

enum MainThreadBackend {
    Fallback {
        sender: Mutex<Sender<MainCommand>>,
    },
    External {
        dispatcher: Arc<dyn MainThreadDispatcher>,
    },
}

struct MainThreadInner {
    instance_id: u64,
    backend: MainThreadBackend,
    shutdown_started: AtomicBool,
    gui_open: AtomicBool,
    pending_shutdown_closed: AtomicBool,
}

impl std::fmt::Debug for MainThreadInner {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = match &self.backend {
            MainThreadBackend::Fallback { .. } => "FallbackThread",
            MainThreadBackend::External { .. } => "ExternalMainThread",
        };
        formatter
            .debug_struct("MainThreadInner")
            .field("instance_id", &self.instance_id)
            .field("backend", &mode)
            .field("shut_down", &self.shutdown_started.load(Ordering::Acquire))
            .field("gui_open", &self.gui_open.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

/// 可克隆的主线程实例访问句柄，供 `ClapPluginProcessor` 与 `ClapGuiHandle` 共享同一插件实例。
#[derive(Clone, Debug)]
pub(crate) struct MainThreadHandle {
    inner: Arc<MainThreadInner>,
}

impl MainThreadHandle {
    pub(crate) fn instance_id(&self) -> u64 {
        self.inner.instance_id
    }

    pub(crate) fn is_shut_down(&self) -> bool {
        self.inner.shutdown_started.load(Ordering::Acquire)
    }

    pub(crate) fn is_gui_open(&self) -> bool {
        self.inner.gui_open.load(Ordering::Acquire)
    }

    pub(crate) fn set_gui_open(&self, open: bool) {
        self.inner.gui_open.store(open, Ordering::Release);
    }

    pub(crate) fn take_gui_open(&self) -> bool {
        self.inner.gui_open.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn clear_pending_shutdown_closed(&self) {
        self.inner
            .pending_shutdown_closed
            .store(false, Ordering::Release);
    }

    pub(crate) fn take_pending_shutdown_closed(&self) -> bool {
        self.inner
            .pending_shutdown_closed
            .swap(false, Ordering::AcqRel)
    }

    /// 在插件所属主线程同步执行闭包并返回结果（若已在外部 OS 主线程则直接内联执行以避免死锁）。
    pub(crate) fn exec<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut PluginInstance<ClapHost>) -> R + Send + 'static,
    ) -> Result<R, HostError> {
        if self.is_shut_down() {
            return Err(HostError::MainThreadClosed);
        }
        match &self.inner.backend {
            MainThreadBackend::Fallback { sender } => {
                let (reply, answer) = mpsc::channel();
                let task: MainTask = Box::new(move |instance| {
                    let _ = reply.send(f(instance));
                });
                let send_res = lock_unpoisoned(sender).send(MainCommand::Run(task));
                if send_res.is_err() {
                    return Err(HostError::MainThreadClosed);
                }
                answer.recv().map_err(|_| HostError::MainThreadClosed)
            },
            MainThreadBackend::External { dispatcher } => {
                if dispatcher.is_main_thread() {
                    return with_external_instance(
                        self.inner.instance_id,
                        &self.inner.shutdown_started,
                        f,
                    );
                }
                let inner = Arc::clone(&self.inner);
                let (reply, answer) = mpsc::channel();
                dispatcher.dispatch(Box::new(move || {
                    let outcome =
                        with_external_instance(inner.instance_id, &inner.shutdown_started, f);
                    let _ = reply.send(outcome);
                }));
                answer.recv().map_err(|_| HostError::MainThreadClosed)?
            },
        }
    }

    /// 仅在 `ExternalMainThread` 且当前位于 OS 主线程时内联访问实例，支持借用 `!Send` 的 `WindowHandle<'_>`。
    pub(crate) fn with_instance_inline<R>(
        &self,
        f: impl FnOnce(&mut PluginInstance<ClapHost>) -> R,
    ) -> Result<R, HostError> {
        if self.is_shut_down() {
            return Err(HostError::MainThreadClosed);
        }
        match &self.inner.backend {
            MainThreadBackend::Fallback { .. } => Err(HostError::Gui(
                "嵌入原生插件 GUI 必须通过 ClapPluginConfig::with_main_thread_dispatcher 绑定宿主 OS 主线程"
                    .to_string(),
            )),
            MainThreadBackend::External { dispatcher } => {
                if !dispatcher.is_main_thread() {
                    return Err(HostError::Gui(
                        "嵌入式插件 GUI 操作必须在宿主 OS 主线程上调用".to_string(),
                    ));
                }
                with_external_instance(self.inner.instance_id, &self.inner.shutdown_started, f)
            },
        }
    }
}

/// 严格驻留于固定主线程的 CLAP `PluginInstance` 控制器（支持独立后台主线程与外部 OS 主线程两种后端）。
pub(crate) struct MainThreadController {
    handle: MainThreadHandle,
    thread: Option<JoinHandle<()>>,
}

impl MainThreadController {
    pub(crate) fn spawn(config: &ClapPluginConfig) -> Result<(Self, LoadedSnapshot), HostError> {
        let instance_id = NEXT_INSTANCE_ID.fetch_add(1, Ordering::Relaxed);
        if let Some(dispatcher) = config.main_thread_dispatcher.clone() {
            spawn_external(instance_id, config, dispatcher)
        } else {
            spawn_fallback(instance_id, config)
        }
    }

    pub(crate) fn handle(&self) -> MainThreadHandle {
        self.handle.clone()
    }

    pub(crate) fn exec<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut PluginInstance<ClapHost>) -> R + Send + 'static,
    ) -> Result<R, HostError> {
        self.handle.exec(f)
    }

    /// 在主线程依次销毁仍打开的 GUI、反激活音频处理器并析构 `PluginInstance`。
    pub(crate) fn shutdown(&mut self, stopped: Option<StoppedPluginAudioProcessor<ClapHost>>) {
        if self
            .handle
            .inner
            .shutdown_started
            .swap(true, Ordering::AcqRel)
        {
            return;
        }
        match &self.handle.inner.backend {
            MainThreadBackend::Fallback { sender } => {
                let (reply, done) = mpsc::channel();
                let sent = lock_unpoisoned(sender)
                    .send(MainCommand::Shutdown { stopped, reply })
                    .is_ok();
                if sent {
                    let _ = done.recv();
                }
                if let Some(handle) = self.thread.take() {
                    let _ = handle.join();
                }
            },
            MainThreadBackend::External { dispatcher } => {
                let inner = Arc::clone(&self.handle.inner);
                let run = move || shutdown_external_instance(&inner, stopped);
                if dispatcher.is_main_thread() {
                    run();
                } else {
                    let (reply, done) = mpsc::channel();
                    dispatcher.dispatch(Box::new(move || {
                        run();
                        let _ = reply.send(());
                    }));
                    let _ = done.recv();
                }
            },
        }
    }
}

fn spawn_fallback(
    instance_id: u64,
    config: &ClapPluginConfig,
) -> Result<(MainThreadController, LoadedSnapshot), HostError> {
    let (tx, rx) = mpsc::channel();
    let (init_tx, init_rx) = mpsc::channel();
    let inner = Arc::new(MainThreadInner {
        instance_id,
        backend: MainThreadBackend::Fallback {
            sender: Mutex::new(tx),
        },
        shutdown_started: AtomicBool::new(false),
        gui_open: AtomicBool::new(false),
        pending_shutdown_closed: AtomicBool::new(false),
    });
    let owned_config = config.clone();
    let loop_inner = Arc::clone(&inner);

    let thread = thread::Builder::new()
        .name("aurtrack-clap-main".to_string())
        .spawn(move || {
            fallback_thread_loop(&owned_config, &loop_inner, rx, &init_tx);
        })
        .map_err(HostError::Io)?;

    match init_rx.recv() {
        Ok(Ok(snapshot)) => Ok((
            MainThreadController {
                handle: MainThreadHandle { inner },
                thread: Some(thread),
            },
            snapshot,
        )),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        },
        Err(_) => {
            let _ = thread.join();
            Err(HostError::MainThreadClosed)
        },
    }
}

fn spawn_external(
    instance_id: u64,
    config: &ClapPluginConfig,
    dispatcher: Arc<dyn MainThreadDispatcher>,
) -> Result<(MainThreadController, LoadedSnapshot), HostError> {
    let snapshot = if dispatcher.is_main_thread() {
        let (instance, snapshot) = initialize_instance(config)?;
        if let Err((mut instance, error)) = insert_external_instance(instance_id, instance) {
            instance.deactivate(snapshot.processor);
            return Err(error);
        }
        snapshot
    } else {
        let owned_config = config.clone();
        let (init_tx, init_rx) = mpsc::channel();
        dispatcher.dispatch(Box::new(move || {
            let outcome = initialize_instance(&owned_config);
            match outcome {
                Ok((instance, snapshot)) => {
                    if let Err((mut instance, error)) =
                        insert_external_instance(instance_id, instance)
                    {
                        instance.deactivate(snapshot.processor);
                        let _ = init_tx.send(Err(error));
                        return;
                    }
                    if let Err(mpsc::SendError(Ok(returned))) = init_tx.send(Ok(snapshot))
                        && let Some(mut stored) = remove_external_instance(instance_id)
                    {
                        stored.deactivate(returned.processor);
                    }
                },
                Err(error) => {
                    let _ = init_tx.send(Err(error));
                },
            }
        }));
        init_rx.recv().map_err(|_| HostError::MainThreadClosed)??
    };

    let inner = Arc::new(MainThreadInner {
        instance_id,
        backend: MainThreadBackend::External { dispatcher },
        shutdown_started: AtomicBool::new(false),
        gui_open: AtomicBool::new(false),
        pending_shutdown_closed: AtomicBool::new(false),
    });
    Ok((
        MainThreadController {
            handle: MainThreadHandle { inner },
            thread: None,
        },
        snapshot,
    ))
}

fn fallback_thread_loop(
    config: &ClapPluginConfig,
    inner: &MainThreadInner,
    commands: Receiver<MainCommand>,
    init_reply: &Sender<Result<LoadedSnapshot, HostError>>,
) {
    let mut instance = match initialize_instance(config) {
        Ok((mut instance, snapshot)) => {
            if let Err(mpsc::SendError(Ok(returned))) = init_reply.send(Ok(snapshot)) {
                instance.deactivate(returned.processor);
                return;
            }
            instance
        },
        Err(error) => {
            let _ = init_reply.send(Err(error));
            return;
        },
    };

    for command in commands {
        match command {
            MainCommand::Run(task) => task(&mut instance),
            MainCommand::Shutdown { stopped, reply } => {
                finalize_instance(&mut instance, inner, stopped);
                let _ = reply.send(());
                break;
            },
        }
    }
}

fn shutdown_external_instance(
    inner: &MainThreadInner,
    stopped: Option<StoppedPluginAudioProcessor<ClapHost>>,
) {
    if let Some(mut instance) = remove_external_instance(inner.instance_id) {
        finalize_instance(&mut instance, inner, stopped);
    }
}

fn finalize_instance(
    instance: &mut PluginInstance<ClapHost>,
    inner: &MainThreadInner,
    stopped: Option<StoppedPluginAudioProcessor<ClapHost>>,
) {
    if inner.gui_open.swap(false, Ordering::AcqRel) {
        destroy_plugin_gui(instance);
        inner.pending_shutdown_closed.store(true, Ordering::Release);
    }
    if let Some(processor) = stopped {
        instance.deactivate(processor);
    }
}
