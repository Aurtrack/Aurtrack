use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use aurtrack_command::args::{PluginInspectArgs, PluginScanArgs};
use aurtrack_command::{CommandError, CommandRequest, CommandResponse};
use aurtrack_host::{
    ScanReport, default_plugin_directory, inspect_plugin_in_process, scan_directory_with_config,
    scan_plugin_isolated_with_config,
};
use serde_json::json;

use super::{parse_args, to_json};
use crate::RuntimeSession;

impl RuntimeSession {
    pub(crate) fn execute_plugin_scan(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: PluginScanArgs = parse_args(request.args)?;
        let dirs: Vec<PathBuf> = if args.search_paths.is_empty() {
            default_plugin_directory()
                .filter(|dir| dir.exists())
                .into_iter()
                .collect()
        } else {
            args.search_paths
                .into_iter()
                .map(|raw| raw.trim().to_owned())
                .filter(|raw| !raw.is_empty())
                .map(PathBuf::from)
                .collect()
        };

        if request.dry_run {
            let paths: Vec<String> = dirs.iter().map(|dir| dir.display().to_string()).collect();
            let data = json!({
                "search_paths": paths,
                "plugins": [],
                "failures": [],
                "scanned": false,
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let mut merged = ScanReport::default();
        let mut seen = BTreeSet::new();
        for dir in &dirs {
            let report = scan_directory_with_config(dir, &self.config.scanner_config)
                .map_err(|err| CommandError::InternalError(err.to_string()))?;
            for plugin in report.plugins {
                let key = (plugin.path.clone(), plugin.id.clone());
                self.plugin_catalog.insert(key.clone(), plugin.clone());
                if seen.insert(key) {
                    merged.plugins.push(plugin);
                }
            }
            merged.failures.extend(report.failures);
        }

        merged
            .plugins
            .sort_by(|left, right| (&left.name, &left.id).cmp(&(&right.name, &right.id)));
        merged
            .failures
            .sort_by(|left, right| left.path.cmp(&right.path));

        let data = to_json(&merged)?;
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }

    pub(crate) fn execute_plugin_inspect(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: PluginInspectArgs = parse_args(request.args)?;
        if args.plugin_path.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "CLAP 插件文件路径不能为空".to_owned(),
            ));
        }
        let path = Path::new(&args.plugin_path);
        if !path.exists() {
            return Err(CommandError::NotFound(format!(
                "CLAP 插件文件不存在：{}",
                path.display()
            )));
        }

        if request.dry_run {
            let data = json!({
                "plugin_path": args.plugin_path,
                "plugin_id": args.plugin_id,
                "inspected": false,
            });
            return Ok(CommandResponse::ok(data, self.doc.revision(), true));
        }

        let discovered = scan_plugin_isolated_with_config(path, &self.config.scanner_config)
            .map_err(|err| CommandError::InternalError(err.to_string()))?;
        for info in &discovered {
            self.plugin_catalog
                .insert((info.path.clone(), info.id.clone()), info.clone());
        }

        let selected = match args.plugin_id.as_deref() {
            Some(wanted) => discovered
                .into_iter()
                .find(|info| info.id == wanted)
                .ok_or_else(|| {
                    CommandError::NotFound(format!(
                        "CLAP 文件 `{}` 中未找到插件 ID `{wanted}`",
                        path.display()
                    ))
                })?,
            None => discovered.into_iter().next().ok_or_else(|| {
                CommandError::NotFound(format!("CLAP 文件 `{}` 未导出任何可用插件", path.display()))
            })?,
        };

        let capabilities = inspect_plugin_in_process(path, &selected.id)
            .map_err(|err| CommandError::InternalError(err.to_string()))?;
        self.clap_capabilities_cache.insert(
            (selected.path.clone(), selected.id.clone()),
            capabilities.clone(),
        );

        let data = json!({
            "plugin": selected,
            "capabilities": capabilities,
        });
        Ok(CommandResponse::ok(data, self.doc.revision(), false))
    }
}
