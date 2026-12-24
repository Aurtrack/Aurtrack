mod automation_tests;
mod fades_freeze_tests;
mod m6_routing_tests;
mod m7_doc_tests;
mod m8_doc_tests;
mod m9_doc_tests;
mod marker_tests;
mod preset_security_tests;
mod preset_tests;
mod store_tests;
mod ui_layout_tests;
mod validate_tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_core::{
    AssetId, BusId, ClipId, Gain, GroupId, MidiPitch, NodeId, NoteId, Pan, SampleRate,
    TICKS_PER_QUARTER, Tick, TrackId, Velocity,
};
use aurtrack_graph::{PRESET_FX_DELAY, PRESET_FX_LOWPASS, PRESET_SYNTH_BASIC, builtin_groups};

use crate::{
    Bus, BusIdExt, BusSend, Clip, DEFAULT_PROJECT_BARS, DeviceSlot, MASTER_BUS_ID, MediaAsset,
    MixerChannel, Note, PROJECT_FORMAT_VERSION, Project, Track, TrackKind, master_bus_id,
    project_json_schema, project_schema_json, validate_project,
};

pub(super) type BoxError = Box<dyn std::error::Error>;
pub(super) type TestResult = Result<(), BoxError>;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

/// 测试专用临时目录守卫：离开作用域自动清理，避免引入外部测试依赖。
pub(super) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(super) fn new(label: &str) -> Result<Self, BoxError> {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("aurtrack-doc-test-{label}-{pid}-{seq}"));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 构造包含总线、MIDI 轨、音频轨、CLAP 槽与透明节点组槽的完整合法示例工程。
pub(super) fn build_rich_project() -> Result<Project, BoxError> {
    let reverb_bus_id = BusId::new("bus-reverb")?;
    let reverb_fx_id = NodeId::new("nde-bus-delay")?;
    let synth_node_id = NodeId::new("nde-lead-synth")?;
    let lpf_node_id = NodeId::new("nde-lead-lpf")?;
    let clap_node_id = NodeId::new("nde-audio-clap")?;
    let asset_id = AssetId::new("ast-kick")?;

    let delay_group = GroupId::new(PRESET_FX_DELAY)?;
    let synth_group = GroupId::new(PRESET_SYNTH_BASIC)?;
    let lpf_group = GroupId::new(PRESET_FX_LOWPASS)?;

    let reverb_bus = Bus::new(reverb_bus_id.clone(), "混响总线")
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.75)))
        .with_device(DeviceSlot::node_group(reverb_fx_id, delay_group).with_node_param("mix", 0.4));

    let note = Note::new(
        NoteId::new("nte-c4")?,
        MidiPitch::C4,
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER),
    )
    .with_velocity(Velocity::new(0.9));

    let midi_clip = Clip::new_midi(
        ClipId::new("clp-lead-1")?,
        "主旋律",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        vec![note],
    );

    let midi_track = Track::new(TrackId::new("trk-lead")?, "合成主音", TrackKind::Midi)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.85))
                .with_pan(Pan::new(-0.15)),
        )
        .with_send(BusSend::new(reverb_bus_id, Gain::new(0.35)).with_pre_fader(false))
        .with_device(
            DeviceSlot::node_group(synth_node_id, synth_group)
                .with_node_param("cutoff", 1800.0)
                .with_polyphony(8),
        )
        .with_device(
            DeviceSlot::node_group(lpf_node_id, lpf_group)
                .with_node_param("cutoff", 6000.0)
                .with_bypassed(true),
        )
        .with_clip(midi_clip);

    let asset = MediaAsset::new(
        asset_id.clone(),
        "底鼓采样",
        "media/deadbeef.wav",
        "deadbeef",
        SampleRate::DEFAULT,
        48_000,
        2,
    );

    let audio_clip = Clip::new_audio(
        ClipId::new("clp-kick-1")?,
        "底鼓",
        Tick::ZERO,
        Tick(TICKS_PER_QUARTER * 4),
        asset_id,
    );

    let audio_track = Track::new(TrackId::new("trk-drums")?, "鼓组", TrackKind::Audio)
        .with_device(
            DeviceSlot::clap_plugin(
                clap_node_id,
                "org.aurtrack.fixture.gain",
                "plugins/fixture.clap",
                "示例增益插件",
            )
            .with_clap_param(0, 0.8)
            .with_state_base64("AAAA"),
        )
        .with_clip(audio_clip);

    Ok(Project::new("演示工程")
        .with_bus(reverb_bus)
        .with_track(midi_track)
        .with_track(audio_track)
        .with_asset(asset))
}

#[test]
fn new_project_defaults_and_master_bus_conventions() -> TestResult {
    let project = Project::new("新作品");
    assert_eq!(project.format_version, PROJECT_FORMAT_VERSION);
    assert_eq!(project.length_bars, DEFAULT_PROJECT_BARS);
    assert!(!project.loop_enabled);
    assert_eq!(project.loop_start, Tick::ZERO);
    assert_eq!(project.loop_end, Tick(TICKS_PER_QUARTER * 4 * 4));
    assert_eq!(project.total_ticks(), project.loop_end);
    assert_eq!(project.groups, builtin_groups());
    assert_eq!(master_bus_id().as_str(), MASTER_BUS_ID);
    assert_eq!(BusId::master(), master_bus_id());
    assert_eq!(Bus::master_id(), master_bus_id());

    let track = Track::new(TrackId::generate(), "默认轨", TrackKind::Midi);
    assert_eq!(track.output_bus, BusId::master());

    validate_project(&project)?;
    Ok(())
}

#[test]
fn project_json_schema_contains_core_properties() -> TestResult {
    let schema = project_json_schema();
    assert_eq!(
        schema
            .schema
            .metadata
            .as_ref()
            .and_then(|meta| meta.title.as_deref()),
        Some("Project")
    );

    let raw_json = project_schema_json()?;
    let value: serde_json::Value = serde_json::from_str(&raw_json)?;
    let Some(properties) = value
        .get("properties")
        .and_then(serde_json::Value::as_object)
    else {
        panic!("生成的 Project JSON Schema 缺少顶层 properties 字段");
    };
    for key in [
        "format_version",
        "name",
        "sample_rate",
        "tempo",
        "time_signature",
        "length_bars",
        "loop_enabled",
        "loop_start",
        "loop_end",
        "master",
        "buses",
        "tracks",
        "groups",
        "assets",
        "automation",
    ] {
        assert!(
            properties.contains_key(key),
            "Project JSON Schema 缺少字段定义：{key}"
        );
    }
    Ok(())
}
