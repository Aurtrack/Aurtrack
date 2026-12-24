use std::path::{Path, PathBuf};

use aurtrack_core::{SampleRate, Tempo, Tick, TimeSignature};
use aurtrack_doc::{
    Project, export_archive, import_archive, load_folder, save_folder, validate_project,
    verify_media_files,
};
use serde_json::{Value, json};

use crate::args::{
    ProjectCreateArgs, ProjectExportArchiveArgs, ProjectImportArchiveArgs, ProjectOpenArgs,
    ProjectSaveArgs, ProjectUpdateArgs,
};
use crate::error::CommandError;

use super::summary::build_project_summary;
use super::{apply_mixer_patch, ensure_non_empty_name, parse_args};

/// 处理 `project.create`：构建包含内置透明节点组预设的新工程并完成静态校验。
pub(crate) fn handle_project_create(raw: Value) -> Result<(Project, Value), CommandError> {
    let args: ProjectCreateArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.name, "工程名称")?;

    let mut project = Project::new(args.name);
    if let Some(sample_rate) = args.sample_rate {
        project.sample_rate = SampleRate::new(sample_rate.as_u32())?;
    }
    if let Some(tempo) = args.tempo {
        project.tempo = Tempo::new(tempo.as_f64())?;
    }
    if let Some(ts) = args.time_signature {
        project.time_signature = TimeSignature::new(ts.numerator, ts.denominator)?;
    }
    if let Some(bars) = args.length_bars {
        project.length_bars = bars;
    }
    // 新建工程时让默认循环终点与工程总长度对齐，保证后续启用循环时开箱即合法。
    project.loop_start = Tick::ZERO;
    project.loop_end = project.total_ticks();

    validate_project(&project).map_err(CommandError::from_validation)?;
    let data = build_project_summary(&project, None);
    Ok((project, data))
}

/// 处理 `project.update`：更新工程全局时间、循环与主混音参数。
pub(crate) fn handle_project_update(
    project: &mut Project,
    raw: Value,
) -> Result<Value, CommandError> {
    let args: ProjectUpdateArgs = parse_args(raw)?;
    if let Some(name) = args.name {
        ensure_non_empty_name(&name, "工程名称")?;
        project.name = name;
    }
    if let Some(sample_rate) = args.sample_rate {
        project.sample_rate = SampleRate::new(sample_rate.as_u32())?;
    }
    if let Some(tempo) = args.tempo {
        project.tempo = Tempo::new(tempo.as_f64())?;
    }
    if let Some(ts) = args.time_signature {
        project.time_signature = TimeSignature::new(ts.numerator, ts.denominator)?;
    }
    if let Some(length_bars) = args.length_bars {
        project.length_bars = length_bars;
    }
    if let Some(loop_enabled) = args.loop_enabled {
        project.loop_enabled = loop_enabled;
    }
    if let Some(loop_start) = args.loop_start {
        project.loop_start = loop_start;
    }
    if let Some(loop_end) = args.loop_end {
        project.loop_end = loop_end;
    }
    if let Some(auto_crossfade) = args.auto_crossfade {
        project.auto_crossfade = auto_crossfade;
    }
    if let Some(master_patch) = &args.master {
        apply_mixer_patch(&mut project.master, master_patch);
    }

    Ok(json!({
        "name": project.name,
        "sample_rate": project.sample_rate,
        "tempo": project.tempo,
        "time_signature": project.time_signature,
        "length_bars": project.length_bars,
        "total_ticks": project.total_ticks(),
        "loop_enabled": project.loop_enabled,
        "loop_start": project.loop_start,
        "loop_end": project.loop_end,
        "auto_crossfade": project.auto_crossfade,
        "master": project.master,
    }))
}

/// 处理 `project.save`：校验工程并原子落盘至工程文件夹（`dry_run` 模式下仅校验不写盘）。
pub(crate) fn handle_project_save(
    project: &Project,
    current_dir: Option<&Path>,
    raw: Value,
    dry_run: bool,
) -> Result<(PathBuf, Value), CommandError> {
    let args: ProjectSaveArgs = parse_args(raw)?;
    let target_dir = resolve_target_dir(args.dir.as_deref(), current_dir)?;

    validate_project(project).map_err(CommandError::from_validation)?;
    if !dry_run {
        save_folder(project, &target_dir)?;
    }

    Ok((
        target_dir.clone(),
        json!({
            "dir": target_dir.to_string_lossy(),
            "saved": !dry_run,
            "name": project.name,
        }),
    ))
}

/// 处理 `project.open`：从磁盘工程目录读取并静态校验工程文档。
pub(crate) fn handle_project_open(raw: Value) -> Result<(Project, PathBuf, Value), CommandError> {
    let args: ProjectOpenArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.dir, "工程目录路径")?;
    let dir = PathBuf::from(args.dir);
    let project = load_folder(&dir)?;
    let summary = build_project_summary(&project, Some(&dir));
    Ok((project, dir, summary))
}

/// 处理 `project.export_archive`：将工程文档与 `media/` 打包为单文件 ZIP 归档。
pub(crate) fn handle_project_export_archive(
    project: Option<&Project>,
    current_dir: Option<&Path>,
    raw: Value,
    dry_run: bool,
) -> Result<Value, CommandError> {
    let args: ProjectExportArchiveArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.archive_path, "归档文件路径")?;
    let source_dir = resolve_target_dir(args.project_dir.as_deref(), current_dir)?;
    let archive_path = PathBuf::from(args.archive_path);
    let same_as_session = current_dir.is_some_and(|dir| dir == source_dir.as_path());

    if dry_run {
        if same_as_session && let Some(mem_project) = project {
            validate_project(mem_project).map_err(CommandError::from_validation)?;
            verify_media_files(mem_project, &source_dir)?;
        } else {
            let disk_project = load_folder(&source_dir)?;
            verify_media_files(&disk_project, &source_dir)?;
        }
    } else {
        // 若导出的是当前已打开工程的关联目录，先将内存最新文档同步落盘再打包，避免导出旧版本。
        if same_as_session && let Some(mem_project) = project {
            save_folder(mem_project, &source_dir)?;
        }
        export_archive(&source_dir, &archive_path)?;
    }

    Ok(json!({
        "project_dir": source_dir.to_string_lossy(),
        "archive_path": archive_path.to_string_lossy(),
        "exported": !dry_run,
    }))
}

/// 处理 `project.import_archive`：安全解包单文件 ZIP 归档并可选加载到当前会话。
pub(crate) fn handle_project_import_archive(
    raw: Value,
    dry_run: bool,
) -> Result<(Option<(Project, PathBuf)>, Value), CommandError> {
    let args: ProjectImportArchiveArgs = parse_args(raw)?;
    ensure_non_empty_name(&args.archive_path, "归档文件路径")?;
    ensure_non_empty_name(&args.target_dir, "目标工程目录路径")?;

    let archive_path = PathBuf::from(&args.archive_path);
    let target_dir = PathBuf::from(&args.target_dir);

    if dry_run {
        if !archive_path.is_file() {
            return Err(CommandError::NotFound(format!(
                "归档文件不存在：{}",
                archive_path.display()
            )));
        }
        return Ok((
            None,
            json!({
                "archive_path": args.archive_path,
                "target_dir": args.target_dir,
                "open": args.open,
                "imported": false,
            }),
        ));
    }

    let project = import_archive(&archive_path, &target_dir)?;
    let summary = build_project_summary(&project, Some(&target_dir));
    let loaded = args.open.then_some((project, target_dir));

    Ok((
        loaded,
        json!({
            "archive_path": args.archive_path,
            "target_dir": args.target_dir,
            "open": args.open,
            "imported": true,
            "project": summary,
        }),
    ))
}

fn resolve_target_dir(
    explicit: Option<&str>,
    current_dir: Option<&Path>,
) -> Result<PathBuf, CommandError> {
    if let Some(dir) = explicit {
        ensure_non_empty_name(dir, "工程目录路径")?;
        return Ok(PathBuf::from(dir));
    }
    current_dir.map(Path::to_path_buf).ok_or_else(|| {
        CommandError::InvalidArgs("尚未关联工程目录，请显式传入 dir 参数".to_owned())
    })
}
