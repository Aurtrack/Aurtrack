use std::path::{Path, PathBuf};

use aurtrack_doc::{Project, validate_project};
use serde_json::{Value, json};

use crate::args::EmptyArgs;
use crate::error::CommandError;
use crate::handlers::{self, batch, parse_args, project as project_handlers, query};
use crate::protocol::{
    CommandRequest, CommandResponse, CommandRoute, CommandSpec, ErrorResponse, UndoPolicy,
};
use crate::registry::{cmd_ids, find_command};
use crate::session_history::HistoryStack;
pub use crate::session_history::{DEFAULT_MAX_HISTORY, HistoryStatus};

/// 纯数据工程文档命令会话：统一管理工程状态、有界撤销/重做栈、手势合并、事务批处理与 `dry_run`。
#[derive(Debug, Clone)]
pub struct DocumentSession {
    project: Option<Project>,
    project_dir: Option<PathBuf>,
    revision: u64,
    history: HistoryStack,
}

impl Default for DocumentSession {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentSession {
    /// 创建一个尚未打开工程的空文档会话（撤销栈上限默认为 `200`）。
    pub fn new() -> Self {
        Self {
            project: None,
            project_dir: None,
            revision: 0,
            history: HistoryStack::new(DEFAULT_MAX_HISTORY),
        }
    }

    /// 基于已有工程文档直接创建文档会话。
    pub fn with_project(project: Project) -> Self {
        let mut session = Self::new();
        session.project = Some(project);
        session.revision = 1;
        session
    }

    /// 配置有界撤销栈最大深度（最小为 `1`）。
    #[must_use]
    pub fn with_max_history(mut self, max_history: usize) -> Self {
        self.history.set_max_history(max_history);
        self
    }

    /// 返回当前已加载工程的只读引用。
    pub const fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    /// 返回当前工程关联的磁盘目录。
    pub fn project_dir(&self) -> Option<&Path> {
        self.project_dir.as_deref()
    }

    /// 显式更新关联的工程磁盘目录（供上层运行时加载/另存同步）。
    pub fn set_project_dir(&mut self, dir: Option<PathBuf>) {
        self.project_dir = dir;
    }

    /// 返回单调递增的文档修订号（仅在真实文档变更提交或切换时递增）。
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// 返回当前撤销栈与重做栈状态摘要。
    pub fn history_status(&self) -> HistoryStatus {
        self.history.status()
    }

    /// 供 `aurtrack-runtime` 在执行完带文档副作用的运行时命令（如 `media.import`）后原子提交新快照。
    pub fn commit_external_mutation(
        &mut self,
        label: impl Into<String>,
        next_project: Project,
    ) -> Result<(u64, String), CommandError> {
        if self.project.is_none() {
            return Err(CommandError::NotFound("当前尚未创建或打开工程".to_owned()));
        }
        validate_project(&next_project).map_err(CommandError::from_validation)?;
        let token = self.commit_draft(label.into(), UndoPolicy::Snapshot, None, next_project);
        Ok((self.revision, token))
    }

    /// 执行一条统一命令请求；所有失败或 `dry_run` 请求均严格保证零脏历史、不清空重做栈。
    pub fn execute(&mut self, request: CommandRequest) -> Result<CommandResponse, CommandError> {
        let Some(spec) = find_command(&request.cmd) else {
            return Err(CommandError::UnknownCommand(request.cmd));
        };
        if spec.route == CommandRoute::Runtime {
            return Err(CommandError::ValidationFailed(format!(
                "命令 `{}` 属于运行时路由（runtime），需通过运行时会话拦截执行",
                spec.id
            )));
        }

        match spec.id {
            cmd_ids::SYSTEM_DESCRIBE => {
                let data = handlers::handle_system_describe(request.args)?;
                Ok(CommandResponse::ok(data, self.revision, request.dry_run))
            },
            cmd_ids::SYSTEM_NODE_TYPES => {
                let data = handlers::handle_system_node_types(request.args)?;
                Ok(CommandResponse::ok(data, self.revision, request.dry_run))
            },
            cmd_ids::SYSTEM_PROJECT_SCHEMA => {
                let data = handlers::handle_system_project_schema(request.args)?;
                Ok(CommandResponse::ok(data, self.revision, request.dry_run))
            },
            cmd_ids::PROJECT_CREATE => self.execute_project_create(request),
            cmd_ids::PROJECT_SUMMARY => self.execute_project_summary(request),
            cmd_ids::PROJECT_QUERY => self.execute_project_query(request),
            cmd_ids::PROJECT_SAVE => self.execute_project_save(request),
            cmd_ids::PROJECT_OPEN => self.execute_project_open(request),
            cmd_ids::PROJECT_EXPORT_ARCHIVE => self.execute_project_export_archive(request),
            cmd_ids::PROJECT_IMPORT_ARCHIVE => self.execute_project_import_archive(request),
            cmd_ids::HISTORY_UNDO => self.execute_undo(request),
            cmd_ids::HISTORY_REDO => self.execute_redo(request),
            cmd_ids::HISTORY_STATUS => self.execute_history_status(request),
            cmd_ids::TRANSACTION_BATCH => self.execute_batch(request),
            id if handlers::is_project_mutation(id) => self.execute_mutation(spec, request),
            other => Err(CommandError::UnknownCommand(other.to_owned())),
        }
    }

    /// 执行请求并直接返回统一的成功或失败 JSON 信封（供 CLI、IPC 与 MCP 桥接层复用）。
    pub fn dispatch_to_json(&mut self, request: CommandRequest) -> Value {
        match self.execute(request) {
            Ok(resp) => serde_json::to_value(resp).unwrap_or_else(|err| {
                json!({
                    "ok": false,
                    "error": {
                        "code": "internal_error",
                        "message": format!("序列化成功响应失败：{err}"),
                    }
                })
            }),
            Err(err) => {
                let err_resp = ErrorResponse::from_error(&err);
                serde_json::to_value(err_resp).unwrap_or_else(|_| {
                    json!({
                        "ok": false,
                        "error": {
                            "code": err.code(),
                            "message": err.message(),
                        }
                    })
                })
            },
        }
    }

    fn require_project(&self) -> Result<&Project, CommandError> {
        self.project.as_ref().ok_or_else(|| {
            CommandError::NotFound(
                "当前尚未创建或打开工程，请先调用 project.create 或 project.open".to_owned(),
            )
        })
    }

    fn execute_project_create(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let (project, data) = project_handlers::handle_project_create(request.args)?;
        if !request.dry_run {
            self.reset_session(project, None);
        }
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_summary(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let project = self.require_project()?;
        let data =
            query::handle_project_summary(project, self.project_dir.as_deref(), request.args)?;
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_query(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let project = self.require_project()?;
        let data = query::handle_project_query(project, request.args)?;
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_save(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let project = self.require_project()?;
        let (dir, data) = project_handlers::handle_project_save(
            project,
            self.project_dir.as_deref(),
            request.args,
            request.dry_run,
        )?;
        if !request.dry_run {
            self.project_dir = Some(dir);
        }
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_open(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let (project, dir, data) = project_handlers::handle_project_open(request.args)?;
        if !request.dry_run {
            self.reset_session(project, Some(dir));
        }
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_export_archive(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let data = project_handlers::handle_project_export_archive(
            self.project.as_ref(),
            self.project_dir.as_deref(),
            request.args,
            request.dry_run,
        )?;
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_project_import_archive(
        &mut self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let (loaded, data) =
            project_handlers::handle_project_import_archive(request.args, request.dry_run)?;
        if !request.dry_run
            && let Some((project, dir)) = loaded
        {
            self.reset_session(project, Some(dir));
        }
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_history_status(
        &self,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let _: EmptyArgs = parse_args(request.args)?;
        let data = handlers::to_json(&self.history.status())?;
        Ok(CommandResponse::ok(data, self.revision, request.dry_run))
    }

    fn execute_undo(&mut self, request: CommandRequest) -> Result<CommandResponse, CommandError> {
        let _: EmptyArgs = parse_args(request.args)?;
        self.require_project()?;
        let Some(top) = self.history.peek_undo() else {
            return Err(CommandError::NothingToUndo);
        };
        if request.dry_run {
            let data = json!({
                "undone": false,
                "label": top.label,
                "history": self.history.status(),
            });
            return Ok(CommandResponse::ok(data, self.revision, true)
                .with_undo_token(Some(top.token.clone())));
        }

        let Some(current) = self.project.as_mut() else {
            return Err(CommandError::NothingToUndo);
        };
        let Some((token, label)) = self.history.pop_undo(current) else {
            return Err(CommandError::NothingToUndo);
        };
        self.revision = self.revision.saturating_add(1);

        let data = json!({
            "undone": true,
            "label": label,
            "history": self.history.status(),
        });
        Ok(CommandResponse::ok(data, self.revision, false).with_undo_token(Some(token)))
    }

    fn execute_redo(&mut self, request: CommandRequest) -> Result<CommandResponse, CommandError> {
        let _: EmptyArgs = parse_args(request.args)?;
        self.require_project()?;
        let Some(top) = self.history.peek_redo() else {
            return Err(CommandError::NothingToRedo);
        };
        if request.dry_run {
            let data = json!({
                "redone": false,
                "label": top.label,
                "history": self.history.status(),
            });
            return Ok(CommandResponse::ok(data, self.revision, true)
                .with_undo_token(Some(top.token.clone())));
        }

        let Some(current) = self.project.as_mut() else {
            return Err(CommandError::NothingToRedo);
        };
        let Some((token, label)) = self.history.pop_redo(current) else {
            return Err(CommandError::NothingToRedo);
        };
        self.revision = self.revision.saturating_add(1);

        let data = json!({
            "redone": true,
            "label": label,
            "history": self.history.status(),
        });
        Ok(CommandResponse::ok(data, self.revision, false).with_undo_token(Some(token)))
    }

    fn execute_mutation(
        &mut self,
        spec: &CommandSpec,
        request: CommandRequest,
    ) -> Result<CommandResponse, CommandError> {
        let mut draft = self.require_project()?.clone();
        let data = handlers::execute_project_mutation(spec.id, request.args, &mut draft)?;
        // 先完成全量文档静态校验，失败则丢弃草稿，绝不写入撤销栈也绝不清空重做栈。
        validate_project(&draft).map_err(CommandError::from_validation)?;

        if request.dry_run {
            return Ok(CommandResponse::ok(data, self.revision, true));
        }

        let token = self.commit_draft(
            spec.id.to_owned(),
            spec.undo,
            request.gesture_id.as_deref(),
            draft,
        );
        Ok(CommandResponse::ok(data, self.revision, false).with_undo_token(Some(token)))
    }

    fn execute_batch(&mut self, request: CommandRequest) -> Result<CommandResponse, CommandError> {
        let base = self.require_project()?;
        let history_status = self.history.status();
        let outcome = batch::run_batch_on_draft(
            base,
            self.project_dir.as_deref(),
            &history_status,
            request.args,
        )?;

        if request.dry_run || !outcome.mutated {
            return Ok(CommandResponse::ok(
                outcome.data,
                self.revision,
                request.dry_run,
            ));
        }

        let token = self.commit_draft(outcome.label, UndoPolicy::Snapshot, None, outcome.draft);
        Ok(CommandResponse::ok(outcome.data, self.revision, false).with_undo_token(Some(token)))
    }

    fn commit_draft(
        &mut self,
        label: String,
        policy: UndoPolicy,
        gesture_id: Option<&str>,
        next_project: Project,
    ) -> String {
        let token = if let Some(previous) = self.project.replace(next_project) {
            self.history
                .record_commit(label, policy, gesture_id, previous)
        } else {
            String::new()
        };
        self.revision = self.revision.saturating_add(1);
        token
    }

    fn reset_session(&mut self, project: Project, dir: Option<PathBuf>) {
        self.project = Some(project);
        self.project_dir = dir;
        self.history.clear();
        self.revision = self.revision.saturating_add(1);
    }
}
