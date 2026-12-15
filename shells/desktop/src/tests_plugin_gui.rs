use aurtrack_core::{NodeId, TrackId};
use aurtrack_doc::{DeviceSlot, Project, Track, TrackKind};
use tauri::PhysicalSize;

use crate::plugin_gui::PluginGuiManager;
use crate::plugin_gui_helpers::{physical_to_plugin_size, resolve_initial_size, sanitize_label};
use crate::snapshot::project_to_dto_with_gui_state;

#[test]
fn plugin_gui_manager_traits_and_label_sanitization() {
    fn assert_traits<T: Clone + Default + Send + Sync + std::fmt::Debug>() {}
    assert_traits::<PluginGuiManager>();

    assert_eq!(sanitize_label("dev-clap_01"), "dev-clap_01");
    assert_eq!(sanitize_label("a/b:c-d_e"), "a/b:c-d_e");

    let dot = sanitize_label("slot.a");
    let space = sanitize_label("slot a");
    let empty = sanitize_label("");
    assert_ne!(dot, space);
    for label in [&dot, &space, &empty] {
        assert_ne!(label, "");
        assert!(
            label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b':')),
            "非法窗口标签：{label}"
        );
    }

    let slot_id = match NodeId::new("dev-synth") {
        Ok(id) => id,
        Err(err) => panic!("构造 NodeId 失败：{err}"),
    };
    assert_eq!(
        PluginGuiManager::window_label(&slot_id),
        "clap-gui-dev-synth"
    );
}

#[test]
fn plugin_gui_size_helpers_and_snapshot_gui_state_mapping() {
    assert_eq!(resolve_initial_size(None), (640, 480, true, false));
    assert_eq!(
        physical_to_plugin_size(PhysicalSize::new(1200, 900), true, 1.5),
        (800, 600)
    );
    assert_eq!(
        physical_to_plugin_size(PhysicalSize::new(1200, 900), false, 1.5),
        (1200, 900)
    );
    assert_eq!(
        physical_to_plugin_size(PhysicalSize::new(100, 100), true, f64::NAN),
        (100, 100)
    );

    let track_id = match TrackId::new("trk-1") {
        Ok(id) => id,
        Err(err) => panic!("构造 TrackId 失败：{err}"),
    };
    let clap_id = match NodeId::new("dev-clap") {
        Ok(id) => id,
        Err(err) => panic!("构造 CLAP NodeId 失败：{err}"),
    };
    let mut project = Project::new("GUI 测试");
    let mut track = Track::new(track_id, "合成器", TrackKind::Midi);
    track.devices.push(DeviceSlot::clap_plugin(
        clap_id.clone(),
        "org.demo.synth",
        "demo.clap",
        "Demo Synth",
    ));
    project.tracks.push(track);

    let dto = project_to_dto_with_gui_state(&project, "proj-gui", &|id| {
        if id == &clap_id {
            (true, true)
        } else {
            (false, false)
        }
    });
    let slot = &dto.tracks[0].devices[0];
    assert_eq!(slot.kind, "clap_plugin");
    assert!(slot.has_gui);
    assert!(slot.gui_open);
}
