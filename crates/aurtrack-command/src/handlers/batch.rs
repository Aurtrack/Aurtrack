use std::path::Path;

use aurtrack_doc::{Project, validate_project};
use serde_json::{Value, json};

use crate::args::{EmptyArgs, TransactionBatchArgs};
use crate::error::CommandError;
use crate::protocol::CommandRoute;
use crate::registry::{cmd_ids, find_command};
use crate::session_history::HistoryStatus;

use super::{
    execute_project_mutation, handle_system_describe, handle_system_node_types,
    handle_system_project_schema, is_project_mutation, parse_args, query, to_json,
};

/// 批量事务草稿执行结果：记录是否产生真实文档写入、自定义标签与各步输出载荷。
pub(crate) struct BatchExecution {
    pub(crate) draft: Project,
    pub(crate) mutated: bool,
    pub(crate) label: String,
    pub(crate) data: Value,
}

/// 在工程草稿上顺序执行 `transaction.batch` 全部步骤；任一步失败立即返回错误以保障原子回滚。
pub(crate) fn run_batch_on_draft(
    base_project: &Project,
    project_dir: Option<&Path>,
    history_status: &HistoryStatus,
    raw: Value,
) -> Result<BatchExecution, CommandError> {
    let args: TransactionBatchArgs = parse_args(raw)?;
    if args.commands.is_empty() {
        return Err(CommandError::InvalidArgs(
            "transaction.batch 的 commands 数组不能为空".to_owned(),
        ));
    }

    let mut draft = base_project.clone();
    let mut results = Vec::with_capacity(args.commands.len());
    let mut mutated = false;

    for (index, step) in args.commands.into_iter().enumerate() {
        let (step_id, step_data, step_mutated) = run_batch_step(
            index,
            &step.cmd,
            step.args,
            &mut draft,
            project_dir,
            history_status,
        )?;
        mutated |= step_mutated;
        results.push(json!({
            "index": index,
            "cmd": step_id,
            "data": step_data,
        }));
    }

    validate_project(&draft).map_err(CommandError::from_validation)?;

    let count = results.len();
    let label = args
        .label
        .unwrap_or_else(|| format!("transaction.batch({count})"));
    let data = json!({
        "count": count,
        "mutated": mutated,
        "results": results,
    });

    Ok(BatchExecution {
        draft,
        mutated,
        label,
        data,
    })
}

fn run_batch_step(
    index: usize,
    cmd: &str,
    args: Value,
    draft: &mut Project,
    project_dir: Option<&Path>,
    history_status: &HistoryStatus,
) -> Result<(&'static str, Value, bool), CommandError> {
    let Some(spec) = find_command(cmd) else {
        return Err(CommandError::UnknownCommand(cmd.to_owned()));
    };
    if spec.route == CommandRoute::Runtime {
        return Err(CommandError::ValidationFailed(format!(
            "批处理第 {} 步不允许包含运行时命令 `{}`",
            index + 1,
            spec.id
        )));
    }

    if is_project_mutation(spec.id) {
        let data = execute_project_mutation(spec.id, args, draft)
            .map_err(|err| annotate_batch_error(index, spec.id, err))?;
        validate_project(draft).map_err(|err| {
            annotate_batch_error(index, spec.id, CommandError::from_validation(err))
        })?;
        return Ok((spec.id, data, true));
    }

    let readonly_data = match spec.id {
        cmd_ids::SYSTEM_DESCRIBE => handle_system_describe(args),
        cmd_ids::SYSTEM_NODE_TYPES => handle_system_node_types(args),
        cmd_ids::SYSTEM_PROJECT_SCHEMA => handle_system_project_schema(args),
        cmd_ids::PROJECT_SUMMARY => query::handle_project_summary(draft, project_dir, args),
        cmd_ids::PROJECT_QUERY => query::handle_project_query(draft, args),
        cmd_ids::HISTORY_STATUS => {
            parse_args::<EmptyArgs>(args).and_then(|_| to_json(history_status))
        },
        _ => {
            return Err(CommandError::ValidationFailed(format!(
                "批处理第 {} 步不允许嵌套命令 `{}`",
                index + 1,
                spec.id
            )));
        },
    }
    .map_err(|err| annotate_batch_error(index, spec.id, err))?;

    Ok((spec.id, readonly_data, false))
}

fn annotate_batch_error(index: usize, cmd: &str, err: CommandError) -> CommandError {
    let prefix = format!("批处理第 {} 步（{cmd}）失败：", index + 1);
    match err {
        CommandError::UnknownCommand(msg) => CommandError::UnknownCommand(format!("{prefix}{msg}")),
        CommandError::InvalidArgs(msg) => CommandError::InvalidArgs(format!("{prefix}{msg}")),
        CommandError::NotFound(msg) => CommandError::NotFound(format!("{prefix}{msg}")),
        CommandError::ValidationFailed(msg) => {
            CommandError::ValidationFailed(format!("{prefix}{msg}"))
        },
        CommandError::NothingToUndo => CommandError::NothingToUndo,
        CommandError::NothingToRedo => CommandError::NothingToRedo,
        CommandError::DocError(inner) => CommandError::DocError(inner),
        CommandError::InternalError(msg) => CommandError::InternalError(format!("{prefix}{msg}")),
    }
}
