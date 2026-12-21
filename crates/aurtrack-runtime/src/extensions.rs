//! 扩展清单发现与受限权限动作规划执行（`extension.list` / `extension.run`）。

use aurtrack_command::args::{ExtensionListArgs, ExtensionRunArgs};
use aurtrack_command::{
    CommandError, CommandRequest, CommandResponse, CommandRoute, cmd_ids, find_command,
};
use aurtrack_core::Tick;
use aurtrack_doc::TrackKind;
use aurtrack_extension::{
    DiscoveredExtension, ExtensionContext, ExtensionError, discover_extensions,
    plan_extension_action,
};
use serde_json::{Value, json};

use crate::RuntimeSession;
use crate::commands::parse_args;

impl RuntimeSession {
    /// 执行 `extension.list`：按 `Builtin -> User -> Project` 优先级发现扩展并返回脱敏摘要。
    pub(crate) fn execute_extension_list(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: ExtensionListArgs = parse_args(request.args)?;
        let extensions: Vec<_> = discover_extensions(self.doc.project_dir())
            .iter()
            .map(DiscoveredExtension::to_summary)
            .collect();
        let data = json!({ "extensions": extensions });
        Ok(CommandResponse::ok(
            data,
            self.doc.revision(),
            request.dry_run,
        ))
    }

    /// 执行 `extension.run`：构建只读上下文、调用权限受限规划器并优先通过单步原子批处理提交。
    pub(crate) fn execute_extension_run(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let args: ExtensionRunArgs = parse_args(request.args)?;
        if args.extension_id.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "扩展标识 extension_id 不能为空".to_owned(),
            ));
        }
        if args.action_id.trim().is_empty() {
            return Err(CommandError::InvalidArgs(
                "扩展动作标识 action_id 不能为空".to_owned(),
            ));
        }

        let ctx = self.build_extension_context(&args)?;
        let discovered = discover_extensions(self.doc.project_dir());
        let Some(ext) = discovered
            .iter()
            .find(|item| item.manifest.id == args.extension_id)
        else {
            return Err(CommandError::NotFound(format!(
                "未找到扩展 `{}`",
                args.extension_id
            )));
        };

        let action_label = ext
            .manifest
            .actions
            .iter()
            .find(|action| action.id == args.action_id)
            .map_or(args.action_id.as_str(), |action| action.label.as_str());

        let plan = plan_extension_action(ext, &args.action_id, &args.params, &ctx)
            .map_err(|err| map_extension_error(&err))?;

        if plan.commands.is_empty() {
            let data = json!({
                "extension_id": args.extension_id,
                "action_id": args.action_id,
                "message": plan.message,
                "executed_commands": 0_usize,
                "results": [],
            });
            return Ok(CommandResponse::ok(
                data,
                self.doc.revision(),
                request.dry_run,
            ));
        }

        let batch_label = format!("扩展「{}」· {action_label}", ext.manifest.name);
        let dry_run = request.dry_run;
        let all_batchable = plan
            .commands
            .iter()
            .all(|cmd| is_batchable_document_command(&cmd.cmd));

        if all_batchable {
            let batch_resp = self.run_extension_batch(&plan.commands, &batch_label, dry_run)?;
            let results = extract_batch_results(&batch_resp.data);
            let data = json!({
                "extension_id": args.extension_id,
                "action_id": args.action_id,
                "message": plan.message,
                "executed_commands": plan.commands.len(),
                "results": results,
            });
            return Ok(CommandResponse::ok(data, batch_resp.revision, dry_run)
                .with_undo_token(batch_resp.undo_token)
                .with_warnings(batch_resp.warnings));
        }

        let prefix_len = plan
            .commands
            .iter()
            .take_while(|cmd| is_batchable_document_command(&cmd.cmd))
            .count();

        let mut results = Vec::with_capacity(plan.commands.len());
        let mut undo_token = None;
        let mut warnings = Vec::new();
        let mut latest_revision = self.doc.revision();

        if prefix_len > 0 {
            let batch_resp =
                self.run_extension_batch(&plan.commands[..prefix_len], &batch_label, dry_run)?;
            latest_revision = batch_resp.revision;
            undo_token = batch_resp.undo_token;
            warnings.extend(batch_resp.warnings);
            results.extend(extract_batch_results(&batch_resp.data));
        }

        for (offset, cmd) in plan.commands.into_iter().skip(prefix_len).enumerate() {
            let index = prefix_len + offset;
            let cmd_name = cmd.cmd.clone();
            let resp = self.execute(cmd.with_dry_run(dry_run))?;
            latest_revision = resp.revision;
            if resp.undo_token.is_some() {
                undo_token = resp.undo_token;
            }
            warnings.extend(resp.warnings);
            results.push(json!({
                "index": index,
                "cmd": cmd_name,
                "data": resp.data,
            }));
        }

        let executed_commands = results.len();
        let data = json!({
            "extension_id": args.extension_id,
            "action_id": args.action_id,
            "message": plan.message,
            "executed_commands": executed_commands,
            "results": results,
        });
        Ok(CommandResponse::ok(data, latest_revision, dry_run)
            .with_undo_token(undo_token)
            .with_warnings(warnings))
    }

    fn build_extension_context(
        &mut self,
        args: &ExtensionRunArgs,
    ) -> Result<ExtensionContext, CommandError> {
        let project = self.require_project_cmd()?;
        let selected_track_id = args
            .selected_track_id
            .as_ref()
            .map(|id| id.as_str().to_owned());
        let selected_track_is_midi = args.selected_track_id.as_ref().is_some_and(|tid| {
            project
                .find_track(tid)
                .is_some_and(|track| track.kind == TrackKind::Midi)
        });
        let selected_bus_id = args
            .selected_bus_id
            .as_ref()
            .map(|id| id.as_str().to_owned());
        let playhead_tick = args.playhead_tick.map_or(0, Tick::as_i64);
        let time_sig_num = u16::from(project.time_signature.numerator);
        let time_sig_den = u16::from(project.time_signature.denominator);

        let project_summary = self
            .doc
            .execute(CommandRequest::empty(cmd_ids::PROJECT_SUMMARY))
            .map_or(Value::Null, |resp| resp.data);

        let mut ctx = ExtensionContext::new()
            .with_project_summary(project_summary)
            .with_playhead_tick(playhead_tick)
            .with_time_signature(time_sig_num, time_sig_den);
        if let Some(tid) = selected_track_id {
            ctx = ctx.with_selected_track(tid, selected_track_is_midi);
        }
        if let Some(bid) = selected_bus_id {
            ctx = ctx.with_selected_bus(bid);
        }
        Ok(ctx)
    }

    fn run_extension_batch(
        &mut self,
        commands: &[CommandRequest],
        label: &str,
        dry_run: bool,
    ) -> Result<CommandResponse, CommandError> {
        let batch_items: Vec<Value> = commands
            .iter()
            .map(|cmd| {
                json!({
                    "cmd": cmd.cmd,
                    "args": cmd.args,
                })
            })
            .collect();
        let req = CommandRequest::new(
            cmd_ids::TRANSACTION_BATCH,
            json!({
                "commands": batch_items,
                "label": label,
            }),
        )
        .with_dry_run(dry_run);
        self.execute(req)
    }
}

fn is_batchable_document_command(cmd: &str) -> bool {
    let Some(spec) = find_command(cmd) else {
        return false;
    };
    if spec.route != CommandRoute::Document {
        return false;
    }
    !matches!(
        spec.id,
        cmd_ids::PROJECT_CREATE
            | cmd_ids::PROJECT_OPEN
            | cmd_ids::PROJECT_SAVE
            | cmd_ids::PROJECT_EXPORT_ARCHIVE
            | cmd_ids::PROJECT_IMPORT_ARCHIVE
            | cmd_ids::HISTORY_UNDO
            | cmd_ids::HISTORY_REDO
            | cmd_ids::TRANSACTION_BATCH
    )
}

fn extract_batch_results(data: &Value) -> Vec<Value> {
    data.get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn map_extension_error(err: &ExtensionError) -> CommandError {
    match err {
        ExtensionError::NotFound(_) | ExtensionError::ActionNotFound(_) => {
            CommandError::NotFound(err.to_string())
        },
        ExtensionError::InvalidParam(_) => CommandError::InvalidArgs(err.to_string()),
        ExtensionError::PermissionDenied(_)
        | ExtensionError::InvalidManifest(_)
        | ExtensionError::TemplateError(_) => CommandError::ValidationFailed(err.to_string()),
        ExtensionError::ProcessFailed(_)
        | ExtensionError::Timeout { .. }
        | ExtensionError::OutputTooLarge { .. }
        | ExtensionError::Io(_)
        | _ => CommandError::InternalError(err.to_string()),
    }
}
