//! 离线 WAV 位深编码、归一化参数解析与批量分轨导出（`render.stems`）。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use aurtrack_command::args::RenderStemsArgs;
use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_core::{Frame, SampleRate, Tick};
use aurtrack_doc::{MASTER_BUS_ID, Project, validate_project};
use aurtrack_engine::{
    NormalizeMode, StemKind, WavBitDepth, analyze_audio, apply_normalization,
    render_stem_with_dsp_backend,
};
use aurtrack_media::{write_wav_f32, write_wav_i16, write_wav_i24};
use serde_json::{Value, json};

use crate::commands::parse_args;
use crate::engine_sync::compile_tempo_map_for_rate;
use crate::media;
use crate::{RuntimeError, RuntimeSession};

/// 清洗后分轨文件名主干的最大字符数（按 Unicode 标量值截断，避免破坏中文编码）。
const MAX_STEM_NAME_CHARS: usize = 48;

/// 归一化目标电平允许的合法闭区间（dBFS / LUFS）。
const MIN_NORMALIZE_DB: f64 = -60.0;
const MAX_NORMALIZE_DB: f64 = 0.0;

/// 峰值归一化默认目标电平（dBFS）。
const DEFAULT_PEAK_TARGET_DBFS: f64 = -1.0;

/// 响度归一化默认目标电平（LUFS）与真峰值天花板保护（dBFS）。
const DEFAULT_LUFS_TARGET: f64 = -14.0;
const DEFAULT_LUFS_CEILING_DBFS: f64 = -1.0;

struct StemTarget {
    kind: StemKind,
    kind_label: &'static str,
    id: String,
    name: String,
    filename: String,
}

/// 解析 WAV 输出位深字符串；缺省返回 16-bit PCM（`"i16"`）。
pub(crate) fn parse_bit_depth(raw: Option<&str>) -> Result<WavBitDepth, RuntimeError> {
    match raw.map(str::trim) {
        None | Some("i16") => Ok(WavBitDepth::Int16),
        Some("i24") => Ok(WavBitDepth::Int24),
        Some("f32") => Ok(WavBitDepth::Float32),
        Some(other) => Err(RuntimeError::InvalidArgs(format!(
            "不支持的 WAV 输出位深 `{other}`，仅支持 `i16`、`i24` 或 `f32`"
        ))),
    }
}

/// 将 `WavBitDepth` 格式化为统一协议字符串（`"i16"` | `"i24"` | `"f32"`）。
pub(crate) const fn bit_depth_as_str(depth: WavBitDepth) -> &'static str {
    match depth {
        WavBitDepth::Int24 => "i24",
        WavBitDepth::Float32 => "f32",
        WavBitDepth::Int16 | _ => "i16",
    }
}

/// 解析离线导出归一化模式与目标电平（校验有限且处于 `-60.0..=0.0`）。
pub(crate) fn parse_normalize_mode(
    mode: Option<&str>,
    target_db: Option<f64>,
) -> Result<NormalizeMode, RuntimeError> {
    match mode.map(str::trim) {
        None | Some("none") => Ok(NormalizeMode::None),
        Some("peak") => {
            let target_dbfs = target_db.unwrap_or(DEFAULT_PEAK_TARGET_DBFS);
            validate_normalize_target(target_dbfs, "峰值归一化目标电平（dBFS）")?;
            Ok(NormalizeMode::Peak { target_dbfs })
        },
        Some("lufs") => {
            let target_lufs = target_db.unwrap_or(DEFAULT_LUFS_TARGET);
            validate_normalize_target(target_lufs, "响度归一化目标电平（LUFS）")?;
            Ok(NormalizeMode::Lufs {
                target_lufs,
                ceiling_dbfs: DEFAULT_LUFS_CEILING_DBFS,
            })
        },
        Some(other) => Err(RuntimeError::InvalidArgs(format!(
            "不支持的归一化模式 `{other}`，仅支持 `none`、`peak` 或 `lufs`"
        ))),
    }
}

/// 按指定位深将立体声 `f32` 波形写入目标 WAV 文件。
pub(crate) fn write_wav_by_depth(
    path: &Path,
    sample_rate: SampleRate,
    left: &[f32],
    right: &[f32],
    depth: WavBitDepth,
) -> Result<(), RuntimeError> {
    match depth {
        WavBitDepth::Int24 => write_wav_i24(path, sample_rate, left, right)?,
        WavBitDepth::Float32 => write_wav_f32(path, sample_rate, left, right)?,
        WavBitDepth::Int16 | _ => write_wav_i16(path, sample_rate, left, right)?,
    }
    Ok(())
}

/// 解析离线渲染的时间窗口（起止音乐刻与覆盖采样率），返回 `(start_frame, total_frames, render_sr)`。
pub(crate) fn resolve_render_window_ticks(
    project: &Project,
    start_tick_arg: Option<Tick>,
    end_tick_arg: Option<Tick>,
    sample_rate_arg: Option<SampleRate>,
) -> Result<(Frame, u64, SampleRate), CommandError> {
    let start_tick = start_tick_arg.unwrap_or(Tick::ZERO);
    let end_tick = end_tick_arg.unwrap_or_else(|| project.total_ticks());
    if start_tick < Tick::ZERO {
        return Err(CommandError::ValidationFailed(format!(
            "渲染起始音乐刻不能为负数：{}",
            start_tick.as_i64()
        )));
    }
    if end_tick <= start_tick {
        return Err(CommandError::ValidationFailed(format!(
            "渲染结束音乐刻（{}）必须严格大于起始音乐刻（{}）",
            end_tick.as_i64(),
            start_tick.as_i64()
        )));
    }

    let render_sr = match sample_rate_arg {
        Some(rate) => SampleRate::new(rate.as_u32())?,
        None => project.sample_rate,
    };
    let tempo_map = compile_tempo_map_for_rate(project, render_sr);
    let start_frame = tempo_map.tick_to_frame(start_tick);
    let end_frame = tempo_map.tick_to_frame(end_tick);
    if end_frame <= start_frame {
        return Err(CommandError::ValidationFailed(
            "换算后的渲染采样帧区间为空，请增大起止音乐刻差值".to_owned(),
        ));
    }

    let total_frames = (end_frame.as_i64() - start_frame.as_i64()) as u64;
    Ok((start_frame, total_frames, render_sr))
}

/// 将轨道或总线名称清洗为跨平台安全文件名主干，剔除路径分隔符、控制字符与 `..`。
pub(crate) fn sanitize_stem_filename(name: &str, fallback: &str) -> String {
    let mut cleaned = String::with_capacity(name.len().min(MAX_STEM_NAME_CHARS));
    let mut prev_underscore = false;

    for ch in name.trim().chars() {
        let allowed = ch.is_alphanumeric() || matches!(ch, '_' | '-' | ' ');
        let mapped = if allowed { ch } else { '_' };
        if mapped == '_' {
            if !prev_underscore {
                cleaned.push('_');
                prev_underscore = true;
            }
        } else {
            cleaned.push(mapped);
            prev_underscore = false;
        }
    }

    let trimmed = cleaned.trim_matches(|ch: char| matches!(ch, '.' | ' ' | '_'));
    let truncated: String = trimmed.chars().take(MAX_STEM_NAME_CHARS).collect();
    let final_name = truncated.trim_matches(|ch: char| matches!(ch, '.' | ' ' | '_'));
    if final_name.is_empty() || final_name.contains("..") {
        fallback.to_owned()
    } else {
        final_name.to_owned()
    }
}

struct StemRenderOptions {
    pre_fader: bool,
    start_frame: Frame,
    total_frames: u64,
    duration_seconds: f64,
    bit_depth: WavBitDepth,
    normalize_mode: NormalizeMode,
    analyze: bool,
}

impl RuntimeSession {
    /// 执行 `render.stems`：批量离线导出指定轨道、总线与主总线的立体声分轨 WAV。
    pub(crate) fn execute_render_stems(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: RenderStemsArgs = parse_args(request.args)?;
        if args.output_dir.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "分轨输出目录 output_dir 不能为空".to_owned(),
            ));
        }

        let bit_depth =
            parse_bit_depth(args.bit_depth.as_deref()).map_err(RuntimeError::into_command_error)?;
        let normalize_mode =
            parse_normalize_mode(args.normalize_mode.as_deref(), args.normalize_target_db)
                .map_err(RuntimeError::into_command_error)?;

        let project = self.require_project_cmd()?.clone();
        let (start_frame, total_frames, render_sr) = resolve_render_window_ticks(
            &project,
            args.start_tick,
            args.end_tick,
            args.sample_rate,
        )?;
        let options = StemRenderOptions {
            pre_fader: args.pre_fader,
            start_frame,
            total_frames,
            duration_seconds: Frame(total_frames as i64).to_seconds(render_sr),
            bit_depth,
            normalize_mode,
            analyze: args.analyze,
        };
        let targets = collect_stem_targets(&project, &args)?;
        let out_dir = PathBuf::from(&args.output_dir);

        if request.dry_run {
            validate_project(&project)
                .map_err(|err| CommandError::ValidationFailed(err.to_string()))?;
            let stems = build_dry_run_stem_reports(&targets, &out_dir, &options);
            let data = build_stems_response(&args.output_dir, render_sr, &options, stems);
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        fs::create_dir_all(&out_dir).map_err(|err| {
            CommandError::InternalError(format!(
                "创建分轨输出目录 `{}` 失败：{err}",
                out_dir.display()
            ))
        })?;

        let (render_project, aligned_bank_opt) = if render_sr == project.sample_rate {
            (project, None)
        } else {
            let mut overridden = project;
            overridden.sample_rate = render_sr;
            let aligned =
                media::resample_media_bank_for_rate(&overridden, &self.media_bank, render_sr)
                    .map_err(RuntimeError::into_command_error)?;
            (overridden, Some(aligned))
        };
        let active_bank = aligned_bank_opt.as_ref().unwrap_or(&self.media_bank);

        let mut stem_reports = Vec::with_capacity(targets.len());
        for target in &targets {
            let report = self.render_single_stem_report(
                &render_project,
                active_bank,
                target,
                &out_dir,
                &options,
            )?;
            stem_reports.push(report);
        }

        let data = build_stems_response(&args.output_dir, render_sr, &options, stem_reports);
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    fn render_single_stem_report(
        &self,
        project: &Project,
        media_bank: &aurtrack_engine::LoadedMediaBank,
        target: &StemTarget,
        out_dir: &Path,
        options: &StemRenderOptions,
    ) -> Result<Value, CommandError> {
        let mut rendered = render_stem_with_dsp_backend(
            project,
            media_bank,
            self.plugin_factory.as_ref(),
            self.dsp_backend_factory.as_ref(),
            &target.kind,
            options.pre_fader,
            options.start_frame,
            options.total_frames,
        )
        .map_err(|err| CommandError::InternalError(err.to_string()))?;

        let applied_gain = apply_normalization(
            rendered.sample_rate,
            &mut rendered.left,
            &mut rendered.right,
            options.normalize_mode,
        );
        let analysis = if options.analyze {
            if matches!(options.normalize_mode, NormalizeMode::None) {
                Some(rendered.analysis)
            } else {
                Some(analyze_audio(
                    rendered.sample_rate,
                    &rendered.left,
                    &rendered.right,
                ))
            }
        } else {
            None
        };

        let out_path = out_dir.join(&target.filename);
        write_wav_by_depth(
            &out_path,
            rendered.sample_rate,
            &rendered.left,
            &rendered.right,
            options.bit_depth,
        )
        .map_err(RuntimeError::into_command_error)?;

        Ok(json!({
            "kind": target.kind_label,
            "id": target.id,
            "name": target.name,
            "output_path": out_path.to_string_lossy(),
            "frames": rendered.frames() as u64,
            "duration_seconds": options.duration_seconds,
            "applied_gain": applied_gain,
            "analysis": analysis,
        }))
    }
}

fn build_dry_run_stem_reports(
    targets: &[StemTarget],
    out_dir: &Path,
    options: &StemRenderOptions,
) -> Vec<Value> {
    targets
        .iter()
        .map(|target| {
            let out_path = out_dir.join(&target.filename);
            json!({
                "kind": target.kind_label,
                "id": target.id,
                "name": target.name,
                "output_path": out_path.to_string_lossy(),
                "frames": options.total_frames,
                "duration_seconds": options.duration_seconds,
                "applied_gain": 1.0_f32,
                "analysis": Value::Null,
            })
        })
        .collect()
}

fn build_stems_response(
    output_dir: &str,
    sample_rate: SampleRate,
    options: &StemRenderOptions,
    stems: Vec<Value>,
) -> Value {
    json!({
        "output_dir": output_dir,
        "sample_rate": sample_rate,
        "bit_depth": bit_depth_as_str(options.bit_depth),
        "pre_fader": options.pre_fader,
        "stems": Value::Array(stems),
    })
}

fn validate_normalize_target(value: f64, label: &str) -> Result<(), RuntimeError> {
    if !value.is_finite() || !(MIN_NORMALIZE_DB..=MAX_NORMALIZE_DB).contains(&value) {
        return Err(RuntimeError::InvalidArgs(format!(
            "{label}必须为落在 [{MIN_NORMALIZE_DB}, {MAX_NORMALIZE_DB}] 范围内的有限数值，实际收到：{value}"
        )));
    }
    Ok(())
}

fn collect_stem_targets(
    project: &Project,
    args: &RenderStemsArgs,
) -> Result<Vec<StemTarget>, CommandError> {
    let export_all_default =
        args.track_ids.is_empty() && args.bus_ids.is_empty() && !args.include_master;
    let include_master = args.include_master || export_all_default;

    let mut used_names = BTreeSet::new();
    let mut targets = Vec::new();

    if include_master {
        let filename = allocate_unique_stem_filename("00_Master", &mut used_names);
        targets.push(StemTarget {
            kind: StemKind::Master,
            kind_label: "master",
            id: MASTER_BUS_ID.to_owned(),
            name: "Master".to_owned(),
            filename,
        });
    }

    if export_all_default {
        for (idx, track) in project.tracks.iter().enumerate() {
            let safe = sanitize_stem_filename(&track.name, track.id.as_str());
            let base = format!("{:02}_{safe}", idx + 1);
            let filename = allocate_unique_stem_filename(&base, &mut used_names);
            targets.push(StemTarget {
                kind: StemKind::Track(track.id.clone()),
                kind_label: "track",
                id: track.id.as_str().to_owned(),
                name: track.name.clone(),
                filename,
            });
        }
        for (idx, bus) in project.buses.iter().enumerate() {
            let safe = sanitize_stem_filename(&bus.name, bus.id.as_str());
            let base = format!("Bus_{:02}_{safe}", idx + 1);
            let filename = allocate_unique_stem_filename(&base, &mut used_names);
            targets.push(StemTarget {
                kind: StemKind::Bus(bus.id.clone()),
                kind_label: "bus",
                id: bus.id.as_str().to_owned(),
                name: bus.name.clone(),
                filename,
            });
        }
        return Ok(targets);
    }

    let mut seen_tracks = BTreeSet::new();
    for track_id in &args.track_ids {
        let Some(track) = project.find_track(track_id) else {
            return Err(CommandError::NotFound(format!("轨道 `{track_id}` 不存在")));
        };
        if !seen_tracks.insert(track.id.clone()) {
            continue;
        }
        let seq = seen_tracks.len();
        let safe = sanitize_stem_filename(&track.name, track.id.as_str());
        let base = format!("{seq:02}_{safe}");
        let filename = allocate_unique_stem_filename(&base, &mut used_names);
        targets.push(StemTarget {
            kind: StemKind::Track(track.id.clone()),
            kind_label: "track",
            id: track.id.as_str().to_owned(),
            name: track.name.clone(),
            filename,
        });
    }

    let mut seen_buses = BTreeSet::new();
    for bus_id in &args.bus_ids {
        if bus_id.as_str() == MASTER_BUS_ID {
            return Err(CommandError::InvalidArgs(
                "主总线请通过 `include_master: true` 导出，无需传入 `bus_ids`".to_owned(),
            ));
        }
        let Some(bus) = project.find_bus(bus_id) else {
            return Err(CommandError::NotFound(format!("总线 `{bus_id}` 不存在")));
        };
        if !seen_buses.insert(bus.id.clone()) {
            continue;
        }
        let seq = seen_buses.len();
        let safe = sanitize_stem_filename(&bus.name, bus.id.as_str());
        let base = format!("Bus_{seq:02}_{safe}");
        let filename = allocate_unique_stem_filename(&base, &mut used_names);
        targets.push(StemTarget {
            kind: StemKind::Bus(bus.id.clone()),
            kind_label: "bus",
            id: bus.id.as_str().to_owned(),
            name: bus.name.clone(),
            filename,
        });
    }

    Ok(targets)
}

fn allocate_unique_stem_filename(base: &str, used_lower: &mut BTreeSet<String>) -> String {
    let candidate = format!("{base}.wav");
    if used_lower.insert(candidate.to_ascii_lowercase()) {
        return candidate;
    }
    let mut suffix = 2_usize;
    loop {
        let numbered = format!("{base}_{suffix}.wav");
        if used_lower.insert(numbered.to_ascii_lowercase()) {
            return numbered;
        }
        suffix += 1;
    }
}
