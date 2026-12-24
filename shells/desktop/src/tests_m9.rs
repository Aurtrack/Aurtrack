//! Milestone 9 桌面端 DTO 快照字段（片段静音/循环、轨/总线色标、自动交叉淡变）与 5 套新内置预设回归测试。

use aurtrack_core::{BusId, ClipId, GroupId, NodeId, Tick, TrackId};
use aurtrack_doc::{Bus, Clip, DeviceSlot, Project, Track, TrackKind};
use aurtrack_graph::{
    PRESET_FX_BITCRUSHER, PRESET_FX_GATE, PRESET_FX_LIMITER, PRESET_FX_PHASER, PRESET_SYNTH_PLUCK,
};
use serde_json::{Value, json};

use crate::commands_nodes::get_group_graph_blocking;
use crate::snapshot::project_to_dto;
use crate::state::DesktopState;

fn must_ok<T, E: std::fmt::Display>(result: Result<T, E>, ctx: &str) -> T {
    result.unwrap_or_else(|err| panic!("{ctx}：{err}"))
}

fn exec_json(state: &DesktopState, cmd: &str, args: &Value) -> Value {
    let raw = must_ok(
        state.execute_command_json(cmd.to_owned(), &args.to_string(), None, None),
        &format!("执行桌面命令 `{cmd}` 失败"),
    );
    let env: Value = must_ok(
        serde_json::from_str(&raw),
        &format!("解析桌面命令 `{cmd}` 响应失败"),
    );
    assert_eq!(env["ok"], json!(true), "桌面命令 `{cmd}` 返回失败：{env}");
    env
}

#[test]
fn snapshot_maps_clip_mute_loop_track_bus_colors_and_auto_crossfade() {
    let default_dto = project_to_dto(&Project::new("Default"), "proj-default");
    assert!(default_dto.auto_crossfade);

    let bus_colored = Bus::new(must_ok(BusId::new("bus-fx"), "bus id"), "FX").with_color("amber");
    let bus_plain = Bus::new(must_ok(BusId::new("bus-sub"), "bus id"), "Sub");

    let clip_looped = Clip::new_midi(
        must_ok(ClipId::new("clp-loop"), "clip id"),
        "Looped",
        Tick(0),
        Tick(3840),
        Vec::new(),
    )
    .with_muted(true)
    .with_loop(true, Some(Tick(1920)));
    let clip_plain = Clip::new_midi(
        must_ok(ClipId::new("clp-plain"), "clip id"),
        "Plain",
        Tick(3840),
        Tick(960),
        Vec::new(),
    );

    let gate_slot = DeviceSlot::node_group(
        must_ok(NodeId::new("slot-gate"), "node id"),
        must_ok(GroupId::new(PRESET_FX_GATE), "gate group id"),
    );
    let track = Track::new(
        must_ok(TrackId::new("trk-1"), "track id"),
        "Synth",
        TrackKind::Midi,
    )
    .with_color("teal")
    .with_device(gate_slot)
    .with_clip(clip_looped)
    .with_clip(clip_plain);

    let project = Project::new("M9Snapshot")
        .with_auto_crossfade(false)
        .with_bus(bus_colored)
        .with_bus(bus_plain)
        .with_track(track);

    let dto = project_to_dto(&project, "proj-m9");
    assert!(!dto.auto_crossfade);

    assert_eq!(dto.buses.len(), 2);
    assert_eq!(dto.buses[0].color.as_deref(), Some("amber"));
    assert!(dto.buses[1].color.is_none());

    assert_eq!(dto.tracks.len(), 1);
    let trk = &dto.tracks[0];
    assert_eq!(trk.color.as_deref(), Some("teal"));
    assert!(trk.devices[0].has_sidechain_input);

    assert_eq!(trk.clips.len(), 2);
    assert!(trk.clips[0].muted);
    assert!(trk.clips[0].loop_enabled);
    assert_eq!(trk.clips[0].loop_length_tick, Some(1920.0));
    assert!(!trk.clips[1].muted);
    assert!(!trk.clips[1].loop_enabled);
    assert!(trk.clips[1].loop_length_tick.is_none());
}

#[test]
fn bootstrap_exposes_all_five_m9_presets_and_command_roundtrip_updates_dto() {
    let state = must_ok(DesktopState::new_headless(), "初始化无头桌面状态失败");
    let boot = must_ok(state.bootstrap_dto(), "读取引导快照失败");
    assert_eq!(boot.built_in_presets.len(), 22);
    assert!(boot.project.auto_crossfade);

    let expected_new = [
        (PRESET_SYNTH_PLUCK, "instrument"),
        (PRESET_FX_LIMITER, "effect"),
        (PRESET_FX_GATE, "effect"),
        (PRESET_FX_BITCRUSHER, "effect"),
        (PRESET_FX_PHASER, "effect"),
    ];
    for (preset_id, expected_cat) in expected_new {
        let item = boot
            .built_in_presets
            .iter()
            .find(|p| p.group_id == preset_id)
            .unwrap_or_else(|| panic!("引导快照缺少新内置预设 `{preset_id}`"));
        assert_eq!(item.category, expected_cat);
        assert_ne!(item.name, "");
        assert_ne!(item.description, "");
        assert!(item.node_count > 0);

        let group = boot
            .project
            .groups
            .iter()
            .find(|g| g.id == preset_id)
            .unwrap_or_else(|| panic!("工程节点组列表缺少 `{preset_id}`"));
        assert!(group.is_builtin);
        assert_eq!(group.is_instrument, expected_cat == "instrument");

        let detail = must_ok(
            get_group_graph_blocking(&state.session_arc(), preset_id),
            &format!("读取节点组 `{preset_id}` 详情失败"),
        );
        assert!(detail.is_builtin);
        assert_ne!(detail.nodes.len(), 0);
    }

    let starter_track_id = boot.project.tracks[0].id.clone();
    exec_json(
        &state,
        "project.update",
        &json!({ "auto_crossfade": false }),
    );
    exec_json(
        &state,
        "track.update",
        &json!({ "track_id": starter_track_id, "color": "rose" }),
    );
    let bus_env = exec_json(&state, "bus.create", &json!({ "name": "ColorBus" }));
    let bus_id = bus_env["data"]["bus_id"]
        .as_str()
        .unwrap_or_else(|| panic!("bus.create 缺少 bus_id"))
        .to_owned();
    exec_json(
        &state,
        "bus.update",
        &json!({ "bus_id": bus_id, "color": "violet" }),
    );
    let clip_env = exec_json(
        &state,
        "clip.create",
        &json!({ "track_id": starter_track_id, "name": "LoopClip", "start": 0, "duration": 3840 }),
    );
    let clip_id = clip_env["data"]["clip_id"]
        .as_str()
        .unwrap_or_else(|| panic!("clip.create 缺少 clip_id"))
        .to_owned();
    exec_json(
        &state,
        "clip.update",
        &json!({
            "track_id": starter_track_id,
            "clip_id": clip_id,
            "muted": true,
            "loop_enabled": true,
            "loop_length": 960
        }),
    );

    let after = must_ok(state.bootstrap_dto(), "读取更新后引导快照失败");
    assert!(!after.project.auto_crossfade);
    assert_eq!(after.project.tracks[0].color.as_deref(), Some("rose"));
    assert_eq!(after.project.buses[0].color.as_deref(), Some("violet"));
    let clip_dto = &after.project.tracks[0].clips[0];
    assert!(clip_dto.muted);
    assert!(clip_dto.loop_enabled);
    assert_eq!(clip_dto.loop_length_tick, Some(960.0));
}
