use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, ThreadId};

use aurtrack_command::{CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{DEFAULT_BLOCK_SIZE, NodeId, StereoBlock};
use aurtrack_doc::DeviceSlot;
use aurtrack_graph::PRESET_SYNTH_BASIC;
use aurtrack_host::{MainThreadDispatcher, ParamFeedbackKind};
use serde_json::{Value, json};

use crate::plugin_feedback::FeedbackRecord;
use crate::realtime::find_device_slot;
use crate::{RuntimeConfig, RuntimeEvent, RuntimeSession};

const CLAP_GAIN_ID: &str = "dev.aurtrack.fixture.gain";

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn must_some<T>(option: Option<T>, ctx: &str) -> T {
    option.unwrap_or_else(|| panic!("{ctx}"))
}

fn exec_ok(session: &mut RuntimeSession, cmd: &str, args: Value) -> CommandResponse {
    let result = session.execute(CommandRequest::new(cmd, args));
    must_ok(result, &format!("执行命令 {cmd} 失败"))
}

fn node_id(raw: &str) -> NodeId {
    must_ok(NodeId::new(raw), &format!("构造槽位 ID `{raw}` 失败"))
}

fn drain_events(rx: &mpsc::Receiver<RuntimeEvent>) -> Vec<RuntimeEvent> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

fn read_clap_param(session: &RuntimeSession, slot_id: &NodeId, param_id: u32) -> Option<f64> {
    let project = must_some(session.project(), "当前会话缺少工程");
    match find_device_slot(project, slot_id) {
        Some(DeviceSlot::ClapPlugin { params, .. }) => params.get(&param_id).copied(),
        other => panic!("槽位 `{slot_id}` 不是 CLAP 插件：{other:?}"),
    }
}

fn rec(param_id: u32, kind: ParamFeedbackKind, value: Option<f64>) -> FeedbackRecord {
    FeedbackRecord {
        param_id,
        value,
        kind,
    }
}

#[derive(Debug)]
struct CountingInlineDispatcher {
    main_id: ThreadId,
    checks: AtomicUsize,
}

impl CountingInlineDispatcher {
    fn current_thread() -> Arc<Self> {
        Arc::new(Self {
            main_id: thread::current().id(),
            checks: AtomicUsize::new(0),
        })
    }

    fn check_count(&self) -> usize {
        self.checks.load(Ordering::Acquire)
    }
}

impl MainThreadDispatcher for CountingInlineDispatcher {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) {
        assert_eq!(thread::current().id(), self.main_id, "应在主线程执行任务");
        task();
    }

    fn is_main_thread(&self) -> bool {
        self.checks.fetch_add(1, Ordering::AcqRel);
        thread::current().id() == self.main_id
    }
}

fn locate_compiled_fixture_lib() -> PathBuf {
    if let Some(explicit) = std::env::var_os("AURTRACK_CLAP_FIXTURE_PATH") {
        let path = PathBuf::from(explicit);
        assert!(path.is_file(), "CLAP 夹具路径不存在：{}", path.display());
        return path;
    }
    let file_name = if cfg!(target_os = "windows") {
        "aurtrack_clap_fixture.dll"
    } else if cfg!(target_os = "macos") {
        "libaurtrack_clap_fixture.dylib"
    } else {
        "libaurtrack_clap_fixture.so"
    };
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(3) {
            dirs.push(ancestor.to_path_buf());
            dirs.push(ancestor.join("deps"));
        }
    }
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            dirs.push(base.join(profile));
            dirs.push(base.join(profile).join("deps"));
        }
    }
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
    {
        dirs.push(root.join("target").join("debug"));
    }
    let found = dirs
        .iter()
        .map(|dir| dir.join(file_name))
        .find(|candidate| candidate.is_file());
    must_some(
        found,
        &format!("未找到 `{file_name}`，请先运行 `cargo build -p aurtrack-clap-fixture`"),
    )
}

fn setup_audio_track(session: &mut RuntimeSession, project_name: &str) {
    exec_ok(
        session,
        cmd_ids::PROJECT_CREATE,
        json!({ "name": project_name }),
    );
    exec_ok(
        session,
        cmd_ids::TRACK_CREATE,
        json!({ "id": "trk-1", "name": "Audio", "kind": "audio" }),
    );
}

fn add_track_clap(
    session: &mut RuntimeSession,
    id: &str,
    path: &str,
    params: &Value,
) -> CommandResponse {
    exec_ok(
        session,
        cmd_ids::DEVICE_ADD_CLAP,
        json!({
            "id": id,
            "track_id": "trk-1",
            "plugin_id": CLAP_GAIN_ID,
            "plugin_path": path,
            "name": "Fixture Gain",
            "params": params,
        }),
    )
}

#[test]
fn clap_slot_gui_registry_open_close_and_dispatcher() {
    let fixture = locate_compiled_fixture_lib().to_string_lossy().into_owned();
    let dispatcher = CountingInlineDispatcher::current_thread();
    let config = RuntimeConfig::headless()
        .with_main_thread_dispatcher(Arc::clone(&dispatcher) as Arc<dyn MainThreadDispatcher>);
    let mut session = must_ok(RuntimeSession::new(config), "创建运行时会话失败");
    let (tx, rx) = mpsc::channel();
    session.subscribe_events(tx);

    let (track_slot, bus_slot) = (node_id("nde-gain"), node_id("nde-bus-gain"));
    assert_eq!(session.clap_slot_gui_state(&track_slot), (false, false));

    setup_audio_track(&mut session, "Gui");
    exec_ok(
        &mut session,
        cmd_ids::BUS_CREATE,
        json!({ "id": "bus-fx", "name": "FX" }),
    );
    exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_GROUP,
        json!({ "id": "nde-synth", "track_id": "trk-1", "group_id": PRESET_SYNTH_BASIC }),
    );
    assert_eq!(
        add_track_clap(&mut session, "nde-gain", &fixture, &json!({})).warnings,
        Vec::<String>::new(),
    );
    let bus_resp = exec_ok(
        &mut session,
        cmd_ids::DEVICE_ADD_CLAP,
        json!({
            "id": "nde-bus-gain",
            "bus_id": "bus-fx",
            "plugin_id": CLAP_GAIN_ID,
            "plugin_path": fixture,
            "name": "Bus Gain",
        }),
    );
    assert_eq!(bus_resp.warnings, Vec::<String>::new());
    assert!(
        dispatcher.check_count() > 0,
        "应注入 main_thread_dispatcher"
    );
    assert_eq!(
        session.clap_slot_gui_state(&node_id("nde-synth")),
        (false, false)
    );
    assert_eq!(
        session.clap_slot_gui_state(&node_id("nde-missing")),
        (false, false)
    );

    let track_handle = must_some(session.resolve_clap_gui(&track_slot), "缺少轨道 GUI 句柄");
    let bus_handle = must_some(session.resolve_clap_gui(&bus_slot), "缺少总线 GUI 句柄");
    assert_eq!(session.clap_slot_gui_state(&track_slot), (true, false));
    assert_eq!(session.clap_slot_gui_state(&bus_slot), (true, false));
    assert_eq!(session.clap_gui_registry().active_slots().len(), 2);

    let _ = must_ok(track_handle.open_unparented(1.0), "打开轨道 GUI 失败");
    let _ = must_ok(bus_handle.open_unparented(1.0), "打开总线 GUI 失败");
    assert_eq!(session.clap_slot_gui_state(&track_slot), (true, true));
    assert_eq!(session.clap_slot_gui_state(&bus_slot), (true, true));

    let _ = drain_events(&rx);
    let _ = session.poll_telemetry();
    assert!(drain_events(&rx).is_empty(), "无反馈时不应广播事件");

    session.close_all_plugin_guis();
    assert_eq!(session.clap_slot_gui_state(&track_slot), (true, false));
    assert_eq!(session.clap_slot_gui_state(&bus_slot), (true, false));
}

#[test]
fn clap_slot_gui_closes_on_project_switch_and_drop() {
    let fixture = locate_compiled_fixture_lib().to_string_lossy().into_owned();
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头会话失败",
    );
    let slot = node_id("nde-gain");

    setup_audio_track(&mut session, "First");
    let _ = add_track_clap(&mut session, "nde-gain", &fixture, &json!({}));
    let first_handle = must_some(session.resolve_clap_gui(&slot), "缺少首个 GUI 句柄");
    let _ = must_ok(first_handle.open_unparented(1.0), "打开首个 GUI 失败");
    assert!(first_handle.is_open());

    setup_audio_track(&mut session, "Second");
    assert!(!first_handle.is_open(), "切换工程时应关闭旧工程 GUI");
    assert_eq!(session.clap_slot_gui_state(&slot), (false, false));
    let mut block = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    for _ in 0..4 {
        must_ok(
            session.process_headless_block(block.as_slice_mut()),
            "无头块渲染回收旧会话失败",
        );
    }
    let _ = session.poll_telemetry();
    assert_eq!(session.clap_gui_registry().active_slots().len(), 0);

    let _ = add_track_clap(&mut session, "nde-gain", &fixture, &json!({}));
    let second_handle = must_some(session.resolve_clap_gui(&slot), "缺少新 GUI 句柄");
    assert_ne!(second_handle.instance_id(), first_handle.instance_id());
    let _ = must_ok(second_handle.open_unparented(1.0), "打开新 GUI 失败");
    assert!(second_handle.is_open());
    drop(session);
    assert!(!second_handle.is_open(), "Drop 时应关闭已打开的 GUI");
}

#[test]
fn apply_param_feedback_batch_coalesces_gesture_into_single_undo_step() {
    let mut session = must_ok(
        RuntimeSession::new(RuntimeConfig::headless()),
        "创建无头会话失败",
    );
    let (tx, rx) = mpsc::channel();
    session.subscribe_events(tx);

    setup_audio_track(&mut session, "Feedback");
    let _ = add_track_clap(
        &mut session,
        "nde-gain",
        "nonexistent/fixture.clap",
        &json!({ "0": 1.0 }),
    );
    let _ = drain_events(&rx);

    let slot = node_id("nde-gain");
    let base_undo = session.history_status().undo_depth;
    let (begin, val, end) = (
        ParamFeedbackKind::GestureBegin,
        ParamFeedbackKind::Value,
        ParamFeedbackKind::GestureEnd,
    );

    // 单 tick 完整手势合并为 1 次提交与 1 步撤销。
    let batch = [
        rec(0, begin, None),
        rec(0, val, Some(0.25)),
        rec(0, val, Some(0.50)),
        rec(0, val, Some(0.75)),
        rec(0, end, None),
    ];
    assert_eq!(session.apply_param_feedback_batch(&slot, &batch), 1);
    assert_eq!(read_clap_param(&session, &slot, 0), Some(0.75));
    assert_eq!(session.history_status().undo_depth, base_undo + 1);
    let events = drain_events(&rx);
    assert!(matches!(
        events.as_slice(),
        [RuntimeEvent::ProjectChanged { reason, .. }] if reason == cmd_ids::DEVICE_SET_PARAM
    ));

    // 跨多个 tick 的手势折叠为同 1 步撤销。
    assert_eq!(
        session.apply_param_feedback_batch(
            &slot,
            &[
                rec(0, begin, None),
                rec(0, val, Some(0.6)),
                rec(0, val, Some(0.55))
            ],
        ),
        1
    );
    assert_eq!(
        session.apply_param_feedback_batch(&slot, &[rec(0, val, Some(0.45)), rec(0, end, None)]),
        1
    );
    assert_eq!(read_clap_param(&session, &slot, 0), Some(0.45));
    assert_eq!(session.history_status().undo_depth, base_undo + 2);
    let _ = drain_events(&rx);

    // 过滤 <= 1e-6 抖动、非有限数、缺失值与未知槽位。
    let noise = [
        rec(0, val, Some(0.45 + 5e-7)),
        rec(0, val, Some(f64::NAN)),
        rec(0, val, Some(f64::INFINITY)),
        rec(0, val, None),
    ];
    assert_eq!(session.apply_param_feedback_batch(&slot, &noise), 0);
    assert_eq!(
        session.apply_param_feedback_batch(&node_id("nde-unknown"), &[rec(0, val, Some(0.9))]),
        0
    );
    assert_eq!(drain_events(&rx), Vec::<RuntimeEvent>::new());

    // 缺失参数写入 0.0 也应提交；同批次两段手势分别计为 2 步撤销。
    assert_eq!(
        session.apply_param_feedback_batch(&slot, &[rec(1, val, Some(0.0))]),
        1
    );
    let two_gestures = [
        rec(1, begin, None),
        rec(1, val, Some(0.2)),
        rec(1, end, None),
        rec(1, begin, None),
        rec(1, val, Some(0.6)),
        rec(1, end, None),
    ];
    assert_eq!(session.apply_param_feedback_batch(&slot, &two_gestures), 2);
    assert_eq!(session.history_status().undo_depth, base_undo + 5);

    for (param_id, expected) in [
        (1, Some(0.2)),
        (1, Some(0.0)),
        (1, None),
        (0, Some(0.75)),
        (0, Some(1.0)),
    ] {
        exec_ok(&mut session, cmd_ids::HISTORY_UNDO, json!({}));
        assert_eq!(read_clap_param(&session, &slot, param_id), expected);
    }
}
