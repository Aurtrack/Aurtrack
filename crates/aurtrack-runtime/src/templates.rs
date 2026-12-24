//! 内置工程模板目录与一键开箱工程构建（`project.templates` / `project.create_from_template`）。

use aurtrack_command::args::{ProjectCreateFromTemplateArgs, ProjectTemplatesArgs};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse, cmd_ids};
use aurtrack_core::{
    BusId, ClipId, Gain, GroupId, MidiPitch, NodeId, NoteId, Pan, Tempo, Tick, TrackId, Velocity,
};
use aurtrack_doc::{
    Bus, BusSend, Clip, DeviceSlot, MixerChannel, Note, Project, SidechainSource, Track, TrackKind,
    validate_project,
};
use aurtrack_graph::{
    PRESET_DRUM_KICK, PRESET_DRUM_KIT, PRESET_FX_CHORUS, PRESET_FX_COMPRESSOR, PRESET_FX_EQ3,
    PRESET_FX_REVERB, PRESET_FX_SATURATOR, PRESET_FX_SIDECHAIN_COMPRESSOR,
    PRESET_PIANO_TRANSPARENT, PRESET_SYNTH_BASIC, PRESET_SYNTH_LEAD, PRESET_SYNTH_PAD,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::RuntimeSession;
use crate::commands::parse_args;

const FOUR_BARS: Tick = Tick(4 * 3_840);

/// 内置工程模板元数据摘要（供启动向导、CLI 与 MCP 查询）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSummary {
    pub id: String,
    pub name: String,
    pub name_en: String,
    pub description: String,
    pub description_en: String,
    pub bpm: f64,
    pub time_sig_num: u8,
    pub time_sig_den: u8,
    pub track_count: u32,
    pub bus_count: u32,
    pub category: String,
}

/// 返回全部 4 套内置可立即回放的工程模板目录。
pub fn list_project_templates() -> Vec<TemplateSummary> {
    let mk = |id: &str,
              name: &str,
              name_en: &str,
              desc: &str,
              desc_en: &str,
              bpm: f64,
              tracks: u32,
              buses: u32,
              cat: &str| {
        TemplateSummary {
            id: id.to_owned(),
            name: name.to_owned(),
            name_en: name_en.to_owned(),
            description: desc.to_owned(),
            description_en: desc_en.to_owned(),
            bpm,
            time_sig_num: 4,
            time_sig_den: 4,
            track_count: tracks,
            bus_count: buses,
            category: cat.to_owned(),
        }
    };
    vec![
        mk(
            "empty",
            "空白钢琴工程",
            "Blank Piano Project",
            "120 BPM 4/4 标准起步工程，预置 1 条透明多泛音钢琴轨道，开箱即弹。",
            "120 BPM 4/4 starter project with 1 transparent piano MIDI track.",
            120.0,
            1,
            0,
            "starter",
        ),
        mk(
            "electronic_sidechain",
            "电子侧链律动模板",
            "Electronic Sidechain Groove",
            "128 BPM 4/4 电子律动，四拍底鼓实时触发宽声场铺底侧链闪避，含子总线与母带链。",
            "128 BPM 4/4 four-on-the-floor kick sidechaining a wide synth pad with buses and mastering.",
            128.0,
            2,
            3,
            "electronic",
        ),
        mk(
            "lofi_piano",
            "Lo-Fi 钢琴律动模板",
            "Lo-Fi Piano Groove",
            "82 BPM 4/4 复古爵士钢琴配饱和与合唱效果、摇摆鼓组及混响发送总线。",
            "82 BPM 4/4 warm jazz piano with saturator, chorus, reverb send, and swung GM drum kit.",
            82.0,
            2,
            1,
            "lofi",
        ),
        mk(
            "band_submix",
            "多轨混音与母带模板",
            "Multi-Track Mix & Master",
            "110 BPM 4/4 四轨乐队编组路由至鼓组/乐器子混音与母带链，适合混音与分轨导出。",
            "110 BPM 4/4 four-track band routed through Drums Bus and Music Bus into a mastered chain.",
            110.0,
            4,
            2,
            "mixing",
        ),
    ]
}

impl RuntimeSession {
    /// 执行 `project.templates`：返回全部内置工程模板摘要目录。
    pub(crate) fn execute_project_templates(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: ProjectTemplatesArgs = parse_args(request.args)?;
        let data = json!({ "templates": list_project_templates() });
        Ok(CommandResponse::ok(data, self.revision(), request.dry_run))
    }

    /// 执行 `project.create_from_template`：构建、校验并载入指定工程模板，清空历史并同步实时引擎。
    pub(crate) fn execute_project_create_from_template(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ProjectCreateFromTemplateArgs = parse_args(request.args)?;
        let name_override = match args.name.as_deref() {
            Some(raw) if raw.trim().is_empty() => {
                return Err(CommandError::ValidationFailed(
                    "工程名称不能为空白字符串".to_owned(),
                ));
            },
            other => other.map(str::trim),
        };

        let project = build_template_project(&args.template_id, name_override)?;
        validate_project(&project)
            .map_err(|err| CommandError::ValidationFailed(err.to_string()))?;

        let data = json!({
            "template_id": args.template_id,
            "name": project.name,
            "track_count": project.tracks.len(),
            "bus_count": project.buses.len(),
            "tempo_bpm": project.tempo.as_f64(),
        });
        if request.dry_run {
            return Ok(CommandResponse::ok(data, self.revision(), true));
        }

        let warnings = self
            .install_fresh_project(project, None, cmd_ids::PROJECT_CREATE_FROM_TEMPLATE)
            .map_err(crate::RuntimeError::into_command_error)?;
        Ok(CommandResponse::ok(data, self.revision(), false).with_warnings(warnings))
    }
}

/// 按模板 ID 构建完整的内置工程文档（所有预设引用与参数均经静态校验）。
pub(crate) fn build_template_project(
    template_id: &str,
    name_override: Option<&str>,
) -> Result<Project, CommandError> {
    match template_id {
        "empty" => build_empty_template(name_override.unwrap_or("空白钢琴工程")),
        "electronic_sidechain" => {
            build_electronic_template(name_override.unwrap_or("电子侧链律动"))
        },
        "lofi_piano" => build_lofi_template(name_override.unwrap_or("Lo-Fi 钢琴律动")),
        "band_submix" => build_band_submix_template(name_override.unwrap_or("多轨混音与母带")),
        other => Err(CommandError::NotFound(format!("未找到工程模板 `{other}`"))),
    }
}

fn build_empty_template(name: &str) -> Result<Project, CommandError> {
    let piano = Track::new(TrackId::generate(), "钢琴", TrackKind::Midi)
        .with_device(dev(PRESET_PIANO_TRANSPARENT, &[])?);
    Ok(Project::new(name).with_length_bars(8).with_track(piano))
}

fn build_electronic_template(name: &str) -> Result<Project, CommandError> {
    let bus_drums_id = BusId::new("bus-drums")?;
    let bus_music_id = BusId::new("bus-music")?;
    let bus_reverb_id = BusId::new("bus-fx-reverb")?;
    let reverb_bus = Bus::new(bus_reverb_id.clone(), "FX Reverb").with_device(dev(
        PRESET_FX_REVERB,
        &[
            ("room_ms", 56.0),
            ("decay", 0.68),
            ("damping", 4200.0),
            ("mix", 1.0),
        ],
    )?);

    let kick_id = TrackId::new("trk-kick")?;
    let kick_notes: Vec<Note> = (0..16_i64)
        .map(|beat| mk_note(36, beat * 960, 360, 0.92))
        .collect::<Result<_, _>>()?;
    let kick = Track::new(kick_id.clone(), "Kick", TrackKind::Midi)
        .with_output_bus(bus_drums_id.clone())
        .with_device(dev(
            PRESET_DRUM_KICK,
            &[
                ("pitch_hz", 52.0),
                ("sweep_hz", 170.0),
                ("decay", 0.30),
                ("drive", 1.8),
                ("click", 0.22),
            ],
        )?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "4-on-Floor",
            Tick::ZERO,
            FOUR_BARS,
            kick_notes,
        ));

    let pad_chords: &[(i64, &[u8])] = &[
        (0, &[57, 60, 64, 67]),
        (3_840, &[53, 57, 60, 64]),
        (7_680, &[48, 55, 59, 64]),
        (11_520, &[55, 59, 62, 64]),
    ];
    let pad_notes = chord_notes(pad_chords, 3_720, 0.78)?;
    let sc_comp = dev(
        PRESET_FX_SIDECHAIN_COMPRESSOR,
        &[
            ("threshold_db", -28.0),
            ("ratio", 8.0),
            ("attack_ms", 3.0),
            ("release_ms", 160.0),
        ],
    )?
    .with_sidechain_source(Some(SidechainSource::track(kick_id, true)));
    let pad = Track::new(TrackId::generate(), "Sidechain Pad", TrackKind::Midi)
        .with_output_bus(bus_music_id.clone())
        .with_send(BusSend::new(bus_reverb_id, Gain::new(0.25)))
        .with_device(dev(
            PRESET_SYNTH_PAD,
            &[
                ("detune", 0.01),
                ("width", 1.4),
                ("cutoff", 2400.0),
                ("attack", 0.12),
                ("release", 0.65),
            ],
        )?)
        .with_device(sc_comp)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Sidechain Chords",
            Tick::ZERO,
            FOUR_BARS,
            pad_notes,
        ));

    Ok(Project::new(name)
        .with_tempo(Tempo::new(128.0)?)
        .with_length_bars(4)
        .with_loop_range(true, Tick::ZERO, FOUR_BARS)
        .with_bus(Bus::new(bus_drums_id, "Drums"))
        .with_bus(Bus::new(bus_music_id, "Music"))
        .with_bus(reverb_bus)
        .with_master_device(dev(
            PRESET_FX_EQ3,
            &[("low_gain_db", 1.0), ("high_gain_db", 1.2)],
        )?)
        .with_master_device(dev(
            PRESET_FX_COMPRESSOR,
            &[
                ("threshold_db", -14.0),
                ("ratio", 2.5),
                ("attack_ms", 15.0),
                ("makeup_db", 1.0),
            ],
        )?)
        .with_master_device(dev(
            PRESET_FX_SATURATOR,
            &[
                ("drive", 1.4),
                ("tone", 10_000.0),
                ("mix", 0.25),
                ("output", 0.95),
            ],
        )?)
        .with_track(kick)
        .with_track(pad))
}

fn build_lofi_template(name: &str) -> Result<Project, CommandError> {
    let reverb_id = BusId::new("bus-fx-reverb")?;
    let reverb_bus = Bus::new(reverb_id.clone(), "FX Reverb").with_device(dev(
        PRESET_FX_REVERB,
        &[
            ("room_ms", 52.0),
            ("decay", 0.62),
            ("damping", 2800.0),
            ("mix", 1.0),
        ],
    )?);

    let chords: &[(i64, &[u8])] = &[
        (0, &[50, 53, 57, 60, 64]),
        (3_840, &[43, 53, 59, 64]),
        (7_680, &[48, 52, 55, 59, 62]),
        (11_520, &[45, 55, 60, 64]),
    ];
    let piano = Track::new(TrackId::generate(), "Lo-Fi Piano", TrackKind::Midi)
        .with_send(BusSend::new(reverb_id.clone(), Gain::new(0.32)))
        .with_device(dev(PRESET_PIANO_TRANSPARENT, &[])?)
        .with_device(dev(
            PRESET_FX_SATURATOR,
            &[
                ("drive", 2.0),
                ("tone", 4200.0),
                ("mix", 0.45),
                ("output", 0.85),
            ],
        )?)
        .with_device(dev(
            PRESET_FX_CHORUS,
            &[("rate", 0.65), ("depth_ms", 3.2), ("mix", 0.30)],
        )?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Jazz Chords",
            Tick::ZERO,
            FOUR_BARS,
            chord_notes(chords, 3_600, 0.68)?,
        ));

    let mut drum_notes = Vec::new();
    for bar in 0..4_i64 {
        let base = bar * 3_840;
        for &(pitch, off, vel) in &[
            (36_u8, 0_i64, 0.88_f32),
            (36, 1_520, 0.72),
            (36, 2_480, 0.80),
            (38, 960, 0.78),
            (38, 2_880, 0.82),
            (42, 0, 0.45),
            (42, 560, 0.32),
            (42, 960, 0.44),
            (42, 1_520, 0.30),
            (42, 1_920, 0.45),
            (42, 2_480, 0.32),
            (42, 2_880, 0.44),
            (42, 3_440, 0.30),
        ] {
            drum_notes.push(mk_note(pitch, base + off, 240, vel)?);
        }
    }
    let drums = Track::new(TrackId::generate(), "Lo-Fi Drums", TrackKind::Midi)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.82)))
        .with_send(BusSend::new(reverb_id, Gain::new(0.12)))
        .with_device(dev(
            PRESET_DRUM_KIT,
            &[("level", 0.85), ("snare_tone", 0.45), ("hat_decay", 0.22)],
        )?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Swing Beat",
            Tick::ZERO,
            FOUR_BARS,
            drum_notes,
        ));

    Ok(Project::new(name)
        .with_tempo(Tempo::new(82.0)?)
        .with_length_bars(4)
        .with_loop_range(true, Tick::ZERO, FOUR_BARS)
        .with_bus(reverb_bus)
        .with_track(piano)
        .with_track(drums))
}

fn build_band_submix_template(name: &str) -> Result<Project, CommandError> {
    let drums_bus_id = BusId::new("bus-drums")?;
    let music_bus_id = BusId::new("bus-music")?;
    let drums_bus = Bus::new(drums_bus_id.clone(), "Drums Bus").with_device(dev(
        PRESET_FX_COMPRESSOR,
        &[
            ("threshold_db", -18.0),
            ("ratio", 3.5),
            ("attack_ms", 8.0),
            ("makeup_db", 1.5),
            ("mix", 0.85),
        ],
    )?);
    let music_bus = Bus::new(music_bus_id.clone(), "Music Bus").with_device(dev(
        PRESET_FX_EQ3,
        &[
            ("low_freq", 140.0),
            ("low_gain_db", -1.0),
            ("mid_gain_db", 0.5),
            ("high_gain_db", 1.0),
        ],
    )?);

    let [drums, bass, keys, lead] = build_band_submix_tracks(drums_bus_id, music_bus_id)?;

    Ok(Project::new(name)
        .with_tempo(Tempo::new(110.0)?)
        .with_length_bars(4)
        .with_loop_range(true, Tick::ZERO, FOUR_BARS)
        .with_bus(drums_bus)
        .with_bus(music_bus)
        .with_master_device(dev(
            PRESET_FX_EQ3,
            &[("low_gain_db", 0.5), ("high_gain_db", 0.8)],
        )?)
        .with_master_device(dev(
            PRESET_FX_COMPRESSOR,
            &[
                ("threshold_db", -14.0),
                ("ratio", 2.0),
                ("attack_ms", 20.0),
                ("makeup_db", 0.8),
            ],
        )?)
        .with_track(drums)
        .with_track(bass)
        .with_track(keys)
        .with_track(lead))
}

fn build_band_submix_tracks(
    drums_bus_id: BusId,
    music_bus_id: BusId,
) -> Result<[Track; 4], CommandError> {
    let mut drum_notes = Vec::new();
    for bar in 0..4_i64 {
        let base = bar * 3_840;
        for off in [0_i64, 1_920] {
            drum_notes.push(mk_note(36, base + off, 240, 0.90)?);
        }
        for off in [960_i64, 2_880] {
            drum_notes.push(mk_note(38, base + off, 240, 0.84)?);
        }
        for step in 0..8_i64 {
            drum_notes.push(mk_note(42, base + step * 480, 180, 0.42)?);
        }
    }
    let drums = Track::new(TrackId::generate(), "Drums", TrackKind::Midi)
        .with_output_bus(drums_bus_id)
        .with_device(dev(PRESET_DRUM_KIT, &[])?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Drum Groove",
            Tick::ZERO,
            FOUR_BARS,
            drum_notes,
        ));

    let bass_notes: Vec<Note> = [
        (0, 36),
        (1_920, 36),
        (3_840, 31),
        (5_760, 31),
        (7_680, 33),
        (9_600, 33),
        (11_520, 29),
        (13_440, 29),
    ]
    .into_iter()
    .map(|(st, p)| mk_note(p, st, 1_680, 0.82))
    .collect::<Result<_, _>>()?;
    let bass = Track::new(TrackId::generate(), "Bass", TrackKind::Midi)
        .with_mixer(MixerChannel::new().with_gain(Gain::new(0.78)))
        .with_output_bus(music_bus_id.clone())
        .with_device(dev(
            PRESET_SYNTH_BASIC,
            &[("cutoff", 700.0), ("sub_mix", 0.5)],
        )?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Bassline",
            Tick::ZERO,
            FOUR_BARS,
            bass_notes,
        ));

    let keys_notes = chord_notes(
        &[
            (0, &[48, 52, 55, 60]),
            (3_840, &[43, 47, 50, 55]),
            (7_680, &[45, 48, 52, 57]),
            (11_520, &[41, 45, 48, 53]),
        ],
        3_600,
        0.70,
    )?;
    let keys = Track::new(TrackId::generate(), "Keys", TrackKind::Midi)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.72))
                .with_pan(Pan::new(-0.2)),
        )
        .with_output_bus(music_bus_id.clone())
        .with_device(dev(PRESET_PIANO_TRANSPARENT, &[])?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Keys Chords",
            Tick::ZERO,
            FOUR_BARS,
            keys_notes,
        ));

    let lead_notes: Vec<Note> = [
        (0, 64, 960),
        (960, 67, 960),
        (1_920, 69, 1_440),
        (3_840, 67, 960),
        (4_800, 64, 960),
        (5_760, 62, 1_440),
        (7_680, 60, 1_920),
        (11_520, 65, 960),
        (12_480, 64, 960),
        (13_440, 60, 1_680),
    ]
    .into_iter()
    .map(|(st, p, dur)| mk_note(p, st, dur, 0.72))
    .collect::<Result<_, _>>()?;
    let lead = Track::new(TrackId::generate(), "Lead", TrackKind::Midi)
        .with_mixer(
            MixerChannel::new()
                .with_gain(Gain::new(0.62))
                .with_pan(Pan::new(0.2)),
        )
        .with_output_bus(music_bus_id)
        .with_device(dev(PRESET_SYNTH_LEAD, &[("cutoff", 2200.0)])?)
        .with_clip(Clip::new_midi(
            ClipId::generate(),
            "Lead Melody",
            Tick::ZERO,
            FOUR_BARS,
            lead_notes,
        ));

    Ok([drums, bass, keys, lead])
}

fn dev(preset_id: &str, params: &[(&str, f64)]) -> Result<DeviceSlot, CommandError> {
    let mut slot = DeviceSlot::node_group(NodeId::generate(), GroupId::new(preset_id)?);
    for &(key, val) in params {
        slot = slot.with_node_param(key, val);
    }
    Ok(slot)
}

fn mk_note(pitch: u8, start: i64, duration: i64, velocity: f32) -> Result<Note, CommandError> {
    Ok(Note::new(
        NoteId::generate(),
        MidiPitch::new(pitch)?,
        Tick(start),
        Tick(duration),
    )
    .with_velocity(Velocity::new(velocity)))
}

fn chord_notes(chords: &[(i64, &[u8])], dur: i64, vel: f32) -> Result<Vec<Note>, CommandError> {
    let mut notes = Vec::new();
    for &(start, pitches) in chords {
        for &pitch in pitches {
            notes.push(mk_note(pitch, start, dur, vel)?);
        }
    }
    Ok(notes)
}
