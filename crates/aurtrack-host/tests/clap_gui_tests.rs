//! `aurtrack-host` CLAP 原生 GUI 生命周期、外部主线程派发器与 `ClapGuiRegistry` 集成测试。

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle, ThreadId};

use aurtrack_core::NodeId;
use aurtrack_host::{
    ClapGuiRegistry, ClapPluginConfig, ClapPluginProcessor, GuiEvent, HostError,
    MainThreadDispatcher, inspect_plugin_in_process, scan_plugin_in_process,
};

const GAIN_ID: &str = "dev.aurtrack.fixture.gain";
const SYNTH_ID: &str = "dev.aurtrack.fixture.synth";

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
    result.unwrap_or_else(|error| panic!("{context}：{error}"))
}

fn locate_compiled_fixture_lib() -> PathBuf {
    if let Some(explicit) = std::env::var_os("AURTRACK_CLAP_FIXTURE_PATH") {
        let path = PathBuf::from(explicit);
        assert!(path.is_file(), "夹具路径不存在：{}", path.display());
        return path;
    }
    let name = if cfg!(target_os = "windows") {
        "aurtrack_clap_fixture.dll"
    } else if cfg!(target_os = "macos") {
        "libaurtrack_clap_fixture.dylib"
    } else {
        "libaurtrack_clap_fixture.so"
    };
    let mut dirs = Vec::new();
    if let Some(dir) = PathBuf::from(env!("CARGO_BIN_EXE_aurtrack-plugin-scanner")).parent() {
        dirs.push(dir.to_path_buf());
        dirs.push(dir.join("deps"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.to_path_buf());
        if let Some(parent) = dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    for dir in &dirs {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("未找到 `aurtrack-clap-fixture` 动态库 `{name}`（已查找：{dirs:?}）");
}

#[derive(Debug)]
struct InlineMainDispatcher(ThreadId);

impl MainThreadDispatcher for InlineMainDispatcher {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) {
        assert_eq!(thread::current().id(), self.0, "内联派发器不应跨线程调用");
        task();
    }

    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.0
    }
}

type BoxedTask = Box<dyn FnOnce() + Send>;

struct DedicatedDispatcher {
    main_id: ThreadId,
    sender: Mutex<Option<mpsc::Sender<BoxedTask>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for DedicatedDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DedicatedDispatcher")
            .field("main_id", &self.main_id)
            .finish_non_exhaustive()
    }
}

impl DedicatedDispatcher {
    fn start() -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let (id_tx, id_rx) = mpsc::channel();
        let handle = must_ok(
            thread::Builder::new()
                .name("mock-os-main".to_string())
                .spawn(move || {
                    let _ = id_tx.send(thread::current().id());
                    while let Ok(task) = rx.recv() {
                        task();
                    }
                }),
            "启动模拟 OS 主线程失败",
        );
        Arc::new(Self {
            main_id: must_ok(id_rx.recv(), "读取模拟 OS 主线程 ID 失败"),
            sender: Mutex::new(Some(tx)),
            thread: Mutex::new(Some(handle)),
        })
    }

    fn stop(&self) {
        if let Ok(mut guard) = self.sender.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

impl MainThreadDispatcher for DedicatedDispatcher {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) {
        if let Ok(guard) = self.sender.lock()
            && let Some(sender) = guard.as_ref()
        {
            let _ = sender.send(task);
        }
    }

    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_id
    }
}

fn assert_headless_gui_lifecycle(config: ClapPluginConfig) {
    let processor = must_ok(ClapPluginProcessor::load(config), "加载增益夹具失败");
    assert!(processor.has_gui());
    let handle = processor.gui_handle();
    assert!(handle.has_gui());
    assert!(!handle.is_open());
    assert_eq!(handle.drain_param_feedback(), Vec::new());

    let Some(probed) = must_ok(handle.probe_gui(), "探测 GUI 能力失败") else {
        panic!("增益夹具应返回有效的 GUI 探测信息");
    };
    assert_ne!(probed.api_name, "");
    assert!(!handle.is_open());

    assert!(matches!(
        handle.open_unparented(0.0),
        Err(HostError::Gui(_))
    ));
    assert!(matches!(
        handle.open_unparented(f64::NAN),
        Err(HostError::Gui(_))
    ));

    let info = must_ok(handle.open_unparented(1.5), "无头打开 GUI 失败");
    assert_eq!((info.width, info.height, info.can_resize), (420, 260, true));
    assert!(handle.is_open());
    assert!(matches!(
        handle.open_unparented(1.0),
        Err(HostError::Gui(_))
    ));

    assert_eq!(must_ok(handle.resize(800, 600), "调整尺寸失败"), (800, 600));
    assert_eq!(must_ok(handle.resize(50, 50), "钳制尺寸失败"), (200, 120));
    assert!(matches!(handle.resize(0, 100), Err(HostError::Gui(_))));
    assert_eq!(handle.pump(), Vec::new());

    handle.close();
    assert!(!handle.is_open());
    handle.close();
    assert!(!handle.is_open());
    assert!(matches!(handle.resize(400, 300), Err(HostError::Gui(_))));
}

#[test]
fn capability_probe_and_scan_report_has_gui_accurately() {
    let fixture = locate_compiled_fixture_lib();
    let gain_caps = must_ok(
        inspect_plugin_in_process(&fixture, GAIN_ID),
        "内省 gain 失败",
    );
    let synth_caps = must_ok(
        inspect_plugin_in_process(&fixture, SYNTH_ID),
        "内省 synth 失败",
    );
    assert!(gain_caps.has_gui);
    assert!(!synth_caps.has_gui);

    let scanned = must_ok(scan_plugin_in_process(&fixture), "进程内扫描夹具失败");
    assert!(
        scanned
            .iter()
            .any(|item| item.id == GAIN_ID && item.has_gui)
    );
    assert!(
        scanned
            .iter()
            .any(|item| item.id == SYNTH_ID && !item.has_gui)
    );
}

#[test]
fn headless_gui_lifecycle_works_on_fallback_and_external_dispatchers() {
    let fixture = locate_compiled_fixture_lib();
    assert_headless_gui_lifecycle(ClapPluginConfig::new(&fixture, GAIN_ID));

    let inline: Arc<dyn MainThreadDispatcher> =
        Arc::new(InlineMainDispatcher(thread::current().id()));
    assert_headless_gui_lifecycle(
        ClapPluginConfig::new(&fixture, GAIN_ID).with_main_thread_dispatcher(inline),
    );

    let dedicated = DedicatedDispatcher::start();
    let dispatcher = Arc::clone(&dedicated) as Arc<dyn MainThreadDispatcher>;
    assert_headless_gui_lifecycle(
        ClapPluginConfig::new(&fixture, GAIN_ID).with_main_thread_dispatcher(dispatcher),
    );
    dedicated.stop();
}

#[test]
fn synth_without_gui_returns_clean_error_on_open() {
    let fixture = locate_compiled_fixture_lib();
    let processor = must_ok(
        ClapPluginProcessor::load(ClapPluginConfig::new(&fixture, SYNTH_ID)),
        "加载合成器夹具失败",
    );
    let handle = processor.gui_handle();
    assert!(!handle.has_gui());
    assert_eq!(must_ok(handle.probe_gui(), "探测 synth GUI 失败"), None);
    assert!(matches!(
        handle.open_unparented(1.0),
        Err(HostError::Gui(_))
    ));
}

#[test]
fn registry_prefers_open_or_oldest_instance_and_prunes_on_drop() {
    let fixture = locate_compiled_fixture_lib();
    let path_str = fixture.display().to_string();
    let slot_id = must_ok(NodeId::new("slot-gain-1"), "构造槽位 ID 失败");
    let registry = ClapGuiRegistry::new();
    let inline: Arc<dyn MainThreadDispatcher> =
        Arc::new(InlineMainDispatcher(thread::current().id()));

    let load = || {
        must_ok(
            ClapPluginProcessor::load(
                ClapPluginConfig::new(&fixture, GAIN_ID)
                    .with_main_thread_dispatcher(Arc::clone(&inline)),
            ),
            "加载增益实例失败",
        )
    };
    let (proc_a, proc_b) = (load(), load());
    let (handle_a, handle_b) = (proc_a.gui_handle(), proc_b.gui_handle());
    assert!(handle_a.instance_id() < handle_b.instance_id());
    registry.register(slot_id.clone(), &path_str, GAIN_ID, &handle_a);
    registry.register(slot_id.clone(), &path_str, GAIN_ID, &handle_b);

    let resolve_id = || {
        registry
            .resolve(&slot_id, &path_str, GAIN_ID)
            .map(|h| h.instance_id())
    };
    assert_eq!(resolve_id(), Some(handle_a.instance_id()));

    must_ok(handle_b.open_unparented(1.0), "打开实例 B GUI 失败");
    assert_eq!(resolve_id(), Some(handle_b.instance_id()));
    registry.close_all();
    assert!(!handle_b.is_open());

    must_ok(handle_a.open_unparented(1.0), "打开实例 A GUI 失败");
    drop(proc_b);
    assert_eq!(resolve_id(), Some(handle_a.instance_id()));
    assert_eq!(registry.active_slots().len(), 1);

    // GUI 仍打开时直接析构处理器，应先销毁 GUI 再反激活，绝不 panic。
    drop(proc_a);
    assert!(!handle_a.is_open());
    assert_eq!(
        handle_a.pump(),
        vec![GuiEvent::Closed {
            was_destroyed: true
        }]
    );
    assert_eq!(handle_a.pump(), Vec::new());
    assert_eq!(resolve_id(), None);
    assert!(registry.active_slots().is_empty());
}
