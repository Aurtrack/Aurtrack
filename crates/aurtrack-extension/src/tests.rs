use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aurtrack_command::args::{
    BusCreateArgs, ClipCreateArgs, DeviceAddGroupArgs, NoteAddArgs, TrackCreateArgs,
};
use aurtrack_command::cmd_ids;
use aurtrack_core::BusId;
use serde_json::json;

use crate::{
    ACTION_APPLY_MASTERING_CHAIN, ACTION_CREATE_MIX_TEMPLATE, ACTION_GENERATE_CHORDS,
    DiscoveredExtension, EXT_CHORD_PROGRESSION, EXT_MASTERING_CHAIN, EXT_MIX_TEMPLATE,
    ExtensionAction, ExtensionActionKind, ExtensionContext, ExtensionError, ExtensionManifest,
    ExtensionParamKind, ExtensionParamSpec, ExtensionPermission, ExtensionSource,
    MacroCommandTemplate, builtin_extensions, check_command_allowed, discover_extensions,
    plan_extension_action, render_macro_commands, resolve_params, resolve_safe_program,
    validate_manifest,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> std::io::Result<Self> {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "aurtrack-ext-test-{prefix}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn find_builtin(id: &str) -> Result<DiscoveredExtension, Box<dyn std::error::Error>> {
    builtin_extensions()
        .into_iter()
        .find(|ext| ext.manifest.id == id)
        .ok_or_else(|| format!("缺少内置扩展 {id}").into())
}

fn sample_macro_manifest(permission: ExtensionPermission, cmd: &str) -> ExtensionManifest {
    let action = ExtensionAction::new(
        "run",
        "执行宏",
        ExtensionActionKind::Macro {
            commands: vec![MacroCommandTemplate::new(
                cmd,
                json!({ "name": "Track {{label}}", "gain": "{{gain}}", "muted": "{{muted}}" }),
            )],
        },
    )
    .with_params(vec![
        ExtensionParamSpec::new(
            "label",
            "名称",
            ExtensionParamKind::String {
                default: "Lead".to_owned(),
            },
        ),
        ExtensionParamSpec::new(
            "gain",
            "增益",
            ExtensionParamKind::Number {
                min: Some(0.0),
                max: Some(2.0),
                step: Some(0.1),
                default: 0.85,
            },
        ),
        ExtensionParamSpec::new(
            "muted",
            "静音",
            ExtensionParamKind::Boolean { default: false },
        ),
    ]);
    ExtensionManifest::new("user.sample", "示例宏", "1.0.0", permission, vec![action])
}

fn assert_invalid_manifest(manifest: &ExtensionManifest) {
    assert!(matches!(
        validate_manifest(manifest),
        Err(ExtensionError::InvalidManifest(_))
    ));
}

#[test]
fn manifest_validation_accepts_builtins_and_rejects_invalid_cases() -> TestResult {
    for ext in builtin_extensions() {
        validate_manifest(&ext.manifest)?;
        let summary = ext.to_summary();
        assert_eq!(summary.id, ext.manifest.id);
        assert_eq!(summary.actions.len(), ext.manifest.actions.len());
    }

    let mut bad_id =
        sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::TRACK_CREATE);
    bad_id.id = "bad id/with spaces".to_owned();
    assert_invalid_manifest(&bad_id);

    let mut empty = sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::TRACK_CREATE);
    empty.actions.clear();
    assert_invalid_manifest(&empty);

    let mut bad_default =
        sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::TRACK_CREATE);
    bad_default.actions[0].params[1].kind = ExtensionParamKind::Number {
        min: Some(0.0),
        max: Some(1.0),
        step: Some(0.1),
        default: 5.0,
    };
    assert_invalid_manifest(&bad_default);

    let traversal_proc = ExtensionManifest::new(
        "user.bad_proc",
        "穿越测试",
        "1.0.0",
        ExtensionPermission::ReadOnly,
        vec![ExtensionAction::new(
            "exec",
            "执行",
            ExtensionActionKind::Process {
                program: "../outside/run.py".to_owned(),
                args: Vec::new(),
                timeout_ms: None,
            },
        )],
    );
    assert_invalid_manifest(&traversal_proc);
    Ok(())
}

#[test]
fn path_traversal_and_escape_are_blocked() -> TestResult {
    let temp = TempDir::new("safe-prog")?;
    let scripts_dir = temp.path().join("scripts");
    fs::create_dir_all(&scripts_dir)?;
    let tool_path = scripts_dir.join("tool.py");
    fs::write(&tool_path, "# ok\n")?;

    assert_eq!(
        resolve_safe_program(temp.path(), "python3")?,
        PathBuf::from("python3")
    );
    assert_eq!(
        resolve_safe_program(temp.path(), "node")?,
        PathBuf::from("node")
    );
    assert_eq!(
        resolve_safe_program(temp.path(), "scripts/tool.py")?,
        fs::canonicalize(&tool_path)?
    );

    for bad in [
        "../outside.py",
        "scripts/../../outside.py",
        "..\\outside.exe",
        "/usr/bin/sh",
        "C:\\Windows\\System32\\cmd.exe",
    ] {
        assert!(matches!(
            resolve_safe_program(temp.path(), bad),
            Err(ExtensionError::PermissionDenied(_))
        ));
    }
    assert!(matches!(
        resolve_safe_program(temp.path(), "   "),
        Err(ExtensionError::InvalidManifest(_))
    ));
    Ok(())
}

#[test]
fn permission_matrix_enforces_least_privilege() {
    let ro_cmds = [
        cmd_ids::SYSTEM_DESCRIBE,
        cmd_ids::PROJECT_SUMMARY,
        cmd_ids::PROJECT_QUERY,
        cmd_ids::PROJECT_TEMPLATES,
        cmd_ids::HISTORY_STATUS,
        cmd_ids::TRANSPORT_STATE,
        cmd_ids::RECORD_STATE,
    ];
    for cmd in ro_cmds {
        assert!(check_command_allowed(ExtensionPermission::ReadOnly, cmd).is_ok());
        assert!(check_command_allowed(ExtensionPermission::EditDocument, cmd).is_ok());
        assert!(check_command_allowed(ExtensionPermission::RenderExport, cmd).is_ok());
    }

    let edit_cmds = [
        cmd_ids::PROJECT_UPDATE,
        cmd_ids::TRACK_CREATE,
        cmd_ids::TRACK_DUPLICATE,
        cmd_ids::TRACK_REORDER,
        cmd_ids::TRACK_FREEZE,
        cmd_ids::TRACK_UNFREEZE,
        cmd_ids::BUS_CREATE,
        "bus.send_set",
        cmd_ids::DEVICE_ADD_GROUP,
        cmd_ids::DEVICE_SET_SIDECHAIN,
        cmd_ids::GROUP_ADD_NODE,
        cmd_ids::CLIP_CREATE,
        cmd_ids::CLIP_DUPLICATE,
        cmd_ids::CLIP_CONSOLIDATE,
        cmd_ids::CLIP_SLICE_TRANSIENTS,
        cmd_ids::NOTE_ADD,
        cmd_ids::MIDI_CC_ADD,
        cmd_ids::MIDI_CC_UPDATE,
        cmd_ids::MIDI_CC_DELETE,
        cmd_ids::MARKER_CREATE,
        cmd_ids::AUTOMATION_LANE_CREATE,
        cmd_ids::TEMPO_CREATE,
        cmd_ids::TEMPO_UPDATE,
        cmd_ids::TEMPO_DELETE,
        cmd_ids::TIMESIG_SET,
    ];
    for cmd in edit_cmds {
        assert!(check_command_allowed(ExtensionPermission::ReadOnly, cmd).is_err());
        assert!(check_command_allowed(ExtensionPermission::EditDocument, cmd).is_ok());
        assert!(check_command_allowed(ExtensionPermission::RenderExport, cmd).is_ok());
    }

    for cmd in [cmd_ids::RENDER_WAV, "render.stems", cmd_ids::MIDI_EXPORT] {
        assert!(check_command_allowed(ExtensionPermission::ReadOnly, cmd).is_err());
        assert!(check_command_allowed(ExtensionPermission::EditDocument, cmd).is_err());
        assert!(check_command_allowed(ExtensionPermission::RenderExport, cmd).is_ok());
    }

    let denied_cmds = [
        cmd_ids::PROJECT_CREATE_FROM_TEMPLATE,
        cmd_ids::PROJECT_SAVE,
        cmd_ids::PROJECT_OPEN,
        cmd_ids::PROJECT_EXPORT_ARCHIVE,
        cmd_ids::PROJECT_IMPORT_ARCHIVE,
        cmd_ids::MEDIA_IMPORT,
        cmd_ids::MIDI_IMPORT,
        cmd_ids::PRESET_EXPORT,
        cmd_ids::PRESET_IMPORT,
        cmd_ids::PLUGIN_SCAN,
        cmd_ids::PLUGIN_INSPECT,
        cmd_ids::RECORD_START,
        cmd_ids::HISTORY_UNDO,
        cmd_ids::HISTORY_REDO,
        cmd_ids::TRANSACTION_BATCH,
        "extension.list",
        "extension.run",
        "track.nonexistent",
    ];
    for cmd in denied_cmds {
        assert!(check_command_allowed(ExtensionPermission::ReadOnly, cmd).is_err());
        assert!(check_command_allowed(ExtensionPermission::EditDocument, cmd).is_err());
        assert!(check_command_allowed(ExtensionPermission::RenderExport, cmd).is_err());
    }
}

#[test]
fn macro_param_resolution_and_typed_substitution_work() -> TestResult {
    let manifest = sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::TRACK_UPDATE);
    let specs = &manifest.actions[0].params;

    let mut provided = BTreeMap::new();
    provided.insert("gain".to_owned(), json!(1.25));
    provided.insert("muted".to_owned(), json!(true));
    let resolved = resolve_params(specs, &provided)?;
    assert_eq!(resolved.get("label"), Some(&json!("Lead")));
    assert_eq!(resolved.get("gain"), Some(&json!(1.25)));
    assert_eq!(resolved.get("muted"), Some(&json!(true)));

    let mut unknown = BTreeMap::new();
    unknown.insert("rogue".to_owned(), json!(1));
    assert!(matches!(
        resolve_params(specs, &unknown),
        Err(ExtensionError::InvalidParam(_))
    ));

    let ExtensionActionKind::Macro { commands } = &manifest.actions[0].kind else {
        return Err("应为宏动作".into());
    };
    let rendered = render_macro_commands(commands, &resolved)?;
    assert_eq!(rendered.len(), 1);
    assert_eq!(rendered[0].cmd, cmd_ids::TRACK_UPDATE);
    assert_eq!(rendered[0].args["name"], json!("Track Lead"));
    assert_eq!(rendered[0].args["gain"], json!(1.25));
    assert_eq!(rendered[0].args["muted"], json!(true));

    let missing_tpl = vec![MacroCommandTemplate::new(
        cmd_ids::TRACK_UPDATE,
        json!({ "name": "{{does_not_exist}}" }),
    )];
    assert!(matches!(
        render_macro_commands(&missing_tpl, &resolved),
        Err(ExtensionError::TemplateError(_))
    ));

    let readonly_ext = DiscoveredExtension::new(
        sample_macro_manifest(ExtensionPermission::ReadOnly, cmd_ids::TRACK_CREATE),
        ExtensionSource::User,
        None,
    );
    assert!(matches!(
        plan_extension_action(
            &readonly_ext,
            "run",
            &BTreeMap::new(),
            &ExtensionContext::new()
        ),
        Err(ExtensionError::PermissionDenied(_))
    ));
    Ok(())
}

#[test]
fn builtin_mastering_chain_and_mix_template_match_command_schemas() -> TestResult {
    let mastering = find_builtin(EXT_MASTERING_CHAIN)?;
    for style in ["clean", "warm", "punchy"] {
        let params = BTreeMap::from([("style".to_owned(), json!(style))]);
        let plan = plan_extension_action(
            &mastering,
            ACTION_APPLY_MASTERING_CHAIN,
            &params,
            &ExtensionContext::new(),
        )?;
        assert_eq!(plan.commands.len(), 3);
        let expected_groups = [
            "preset.fx.eq3",
            "preset.fx.compressor",
            "preset.fx.saturator",
        ];
        for (req, expected_group) in plan.commands.iter().zip(expected_groups) {
            assert_eq!(req.cmd, cmd_ids::DEVICE_ADD_GROUP);
            let parsed: DeviceAddGroupArgs = serde_json::from_value(req.args.clone())?;
            assert_eq!(
                parsed.bus_id.as_ref().map(BusId::as_str),
                Some("bus-master")
            );
            assert_eq!(parsed.group_id.as_str(), expected_group);
            assert!(parsed.params.len() >= 4);
        }
    }

    let mix_ext = find_builtin(EXT_MIX_TEMPLATE)?;
    let full = plan_extension_action(
        &mix_ext,
        ACTION_CREATE_MIX_TEMPLATE,
        &BTreeMap::new(),
        &ExtensionContext::new(),
    )?;
    assert_eq!(full.commands.len(), 4);
    let fx_bus: BusCreateArgs = serde_json::from_value(full.commands[2].args.clone())?;
    let reverb: DeviceAddGroupArgs = serde_json::from_value(full.commands[3].args.clone())?;
    assert_eq!(fx_bus.name, "FX Reverb");
    assert_eq!(reverb.bus_id, fx_bus.id);
    assert_eq!(reverb.group_id.as_str(), "preset.fx.reverb");

    let no_reverb = BTreeMap::from([("include_reverb_fx".to_owned(), json!(false))]);
    let minimal = plan_extension_action(
        &mix_ext,
        ACTION_CREATE_MIX_TEMPLATE,
        &no_reverb,
        &ExtensionContext::new(),
    )?;
    assert_eq!(minimal.commands.len(), 2);
    Ok(())
}

#[test]
fn builtin_chord_progression_creates_or_reuses_midi_track_with_valid_args() -> TestResult {
    let chords = find_builtin(EXT_CHORD_PROGRESSION)?;
    let plan_new = plan_extension_action(
        &chords,
        ACTION_GENERATE_CHORDS,
        &BTreeMap::new(),
        &ExtensionContext::new(),
    )?;
    assert_eq!(plan_new.commands.len(), 4);
    let track_args: TrackCreateArgs = serde_json::from_value(plan_new.commands[0].args.clone())?;
    let dev_args: DeviceAddGroupArgs = serde_json::from_value(plan_new.commands[1].args.clone())?;
    let clip_args: ClipCreateArgs = serde_json::from_value(plan_new.commands[2].args.clone())?;
    let note_args: NoteAddArgs = serde_json::from_value(plan_new.commands[3].args.clone())?;
    assert_eq!(track_args.name, "Chords");
    assert_eq!(dev_args.group_id.as_str(), "preset.piano.transparent");
    assert_eq!(clip_args.start.as_i64(), 0);
    assert_eq!(clip_args.duration.as_i64(), 4 * 4 * 960);
    let notes = note_args.notes.ok_or("应返回批量音符")?;
    assert_eq!(notes.len(), 16);
    assert!(notes.iter().all(|n| n.pitch.as_u8() <= 127));

    let mut custom = BTreeMap::new();
    custom.insert("root".to_owned(), json!("A"));
    custom.insert("mode".to_owned(), json!("minor"));
    custom.insert("progression".to_owned(), json!("i-VI-III-VII"));
    custom.insert("beats_per_chord".to_owned(), json!(2));
    custom.insert("start_bar".to_owned(), json!(3));
    let ctx = ExtensionContext::new()
        .with_selected_track("trk-existing", true)
        .with_time_signature(3, 4);
    let plan_reuse = plan_extension_action(&chords, ACTION_GENERATE_CHORDS, &custom, &ctx)?;
    assert_eq!(plan_reuse.commands.len(), 2);
    let reuse_clip: ClipCreateArgs = serde_json::from_value(plan_reuse.commands[0].args.clone())?;
    assert_eq!(reuse_clip.track_id.as_str(), "trk-existing");
    assert_eq!(reuse_clip.start.as_i64(), 2 * 3 * 960);
    assert_eq!(reuse_clip.duration.as_i64(), 4 * 2 * 960);
    Ok(())
}

#[test]
fn discover_extensions_loads_valid_project_dir_and_skips_malformed() -> TestResult {
    let temp = TempDir::new("discover")?;
    let ext_root = temp.path().join("extensions");

    let valid_dir = ext_root.join("good_macro");
    fs::create_dir_all(&valid_dir)?;
    let valid_manifest =
        sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::BUS_CREATE);
    fs::write(
        valid_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&valid_manifest)?,
    )?;

    let broken_dir = ext_root.join("broken_json");
    fs::create_dir_all(&broken_dir)?;
    fs::write(broken_dir.join("manifest.json"), "{not-valid-json")?;

    let shadow_dir = ext_root.join("shadow_builtin");
    fs::create_dir_all(&shadow_dir)?;
    let mut shadow = sample_macro_manifest(ExtensionPermission::EditDocument, cmd_ids::BUS_CREATE);
    shadow.id = EXT_MASTERING_CHAIN.to_owned();
    fs::write(
        shadow_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&shadow)?,
    )?;

    let discovered = discover_extensions(Some(temp.path()));
    let project_ext = discovered
        .iter()
        .find(|ext| ext.manifest.id == "user.sample")
        .ok_or("应发现合法工程扩展")?;
    assert_eq!(project_ext.source, ExtensionSource::Project);
    assert_eq!(project_ext.root_dir.as_deref(), Some(valid_dir.as_path()));

    let mastering = discovered
        .iter()
        .find(|ext| ext.manifest.id == EXT_MASTERING_CHAIN)
        .ok_or("应保留内置母带链扩展")?;
    assert_eq!(mastering.source, ExtensionSource::Builtin);
    Ok(())
}
