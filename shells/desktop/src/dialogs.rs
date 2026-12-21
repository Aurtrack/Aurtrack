//! 系统原生文件与文件夹选择对话框命令，全部在阻塞线程池中异步执行以免卡死 UI 线程。

use std::path::PathBuf;

/// 选择保存或打开 Aurtrack 工程的文件夹路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_project_folder(save_mode: bool) -> Result<Option<String>, String> {
    run_dialog(move || {
        let title = if save_mode {
            "选择保存工程的文件夹"
        } else {
            "打开 Aurtrack 工程文件夹"
        };
        rfd::FileDialog::new().set_title(title).pick_folder()
    })
    .await
}

/// 选择待导入工程的立体声或单声道音频素材文件。
#[tauri::command]
#[specta::specta]
pub async fn pick_audio_file() -> Result<Option<String>, String> {
    run_dialog(|| {
        rfd::FileDialog::new()
            .set_title("导入音频素材")
            .add_filter("音频文件", &["wav", "flac", "mp3", "ogg"])
            .pick_file()
    })
    .await
}

/// 选择离线渲染立体声 WAV 的导出保存路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_save_wav_path() -> Result<Option<String>, String> {
    run_dialog(|| {
        rfd::FileDialog::new()
            .set_title("导出立体声 WAV")
            .add_filter("WAV 音频", &["wav"])
            .set_file_name("export.wav")
            .save_file()
    })
    .await
}

/// 选择单文件工程归档（`.aurtrack` / `.zip`）的导出保存路径或导入源路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_archive_path(save_mode: bool) -> Result<Option<String>, String> {
    run_dialog(move || {
        let dialog = rfd::FileDialog::new()
            .set_title(if save_mode {
                "导出工程归档"
            } else {
                "导入工程归档"
            })
            .add_filter("Aurtrack 工程归档", &["aurtrack", "zip"]);
        if save_mode {
            dialog.set_file_name("project.aurtrack").save_file()
        } else {
            dialog.pick_file()
        }
    })
    .await
}

/// 选择透明预设包（`.aurpreset`）的导出保存路径或导入源路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_preset_path(
    save_mode: bool,
    default_name: Option<String>,
) -> Result<Option<String>, String> {
    run_dialog(move || {
        let mut dialog = rfd::FileDialog::new()
            .set_title(if save_mode {
                "导出透明预设包"
            } else {
                "导入透明预设包"
            })
            .add_filter("Aurtrack 预设包", &["aurpreset"]);
        if let Some(dir) = aurtrack_runtime::default_preset_directory()
            && dir.is_dir()
        {
            dialog = dialog.set_directory(dir);
        }
        if save_mode {
            let file_name = sanitize_preset_file_name(default_name.as_deref());
            dialog.set_file_name(file_name).save_file()
        } else {
            dialog.pick_file()
        }
    })
    .await
}

/// 选择标准 MIDI 文件（`.mid` / `.midi`）的导出保存路径或导入源路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_midi_file(
    save_mode: bool,
    default_name: Option<String>,
) -> Result<Option<String>, String> {
    run_dialog(move || {
        let dialog = rfd::FileDialog::new()
            .set_title(if save_mode {
                "导出标准 MIDI 文件"
            } else {
                "导入标准 MIDI 文件"
            })
            .add_filter("标准 MIDI 文件", &["mid", "midi"]);
        if save_mode {
            let file_name =
                sanitize_file_name(default_name.as_deref(), "aurtrack", &["mid", "midi"], "mid");
            dialog.set_file_name(file_name).save_file()
        } else {
            dialog.pick_file()
        }
    })
    .await
}

pub(crate) fn sanitize_preset_file_name(raw: Option<&str>) -> String {
    sanitize_file_name(raw, "preset", &["aurpreset"], "aurpreset")
}

fn sanitize_file_name(
    raw: Option<&str>,
    fallback_stem: &str,
    allowed_exts: &[&str],
    default_ext: &str,
) -> String {
    let cleaned: String = raw
        .unwrap_or_default()
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>') || ch.is_control() {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|ch: char| ch.is_whitespace() || ch == '.');
    if trimmed.is_empty() {
        return format!("{fallback_stem}.{default_ext}");
    }
    let has_ext = std::path::Path::new(trimmed)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| allowed_exts.iter().any(|ok| ext.eq_ignore_ascii_case(ok)));
    if has_ext {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.{default_ext}")
    }
}

/// 选择包含第三方 `.clap` 插件的本地目录。
#[tauri::command]
#[specta::specta]
pub async fn pick_plugin_folder() -> Result<Option<String>, String> {
    run_dialog(|| {
        rfd::FileDialog::new()
            .set_title("选择 CLAP 插件目录")
            .pick_folder()
    })
    .await
}

/// 选择批量分轨 WAV 导出目标文件夹路径。
#[tauri::command]
#[specta::specta]
pub async fn pick_export_directory() -> Result<Option<String>, String> {
    run_dialog(|| {
        rfd::FileDialog::new()
            .set_title("选择分轨 WAV 导出目录")
            .pick_folder()
    })
    .await
}

async fn run_dialog<F>(picker: F) -> Result<Option<String>, String>
where
    F: FnOnce() -> Option<PathBuf> + Send + 'static,
{
    let picked = tauri::async_runtime::spawn_blocking(picker)
        .await
        .map_err(|err| format!("文件对话框任务执行失败：{err}"))?;
    Ok(picked.map(|path| path.to_string_lossy().into_owned()))
}
