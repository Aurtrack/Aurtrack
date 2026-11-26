use std::collections::VecDeque;

use aurtrack_doc::Project;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::protocol::UndoPolicy;

/// 默认有界撤销栈容量上限，防止长时间编辑导致内存无限增长。
pub const DEFAULT_MAX_HISTORY: usize = 200;

/// 撤销与重做栈的当前状态摘要（供 `history.status` 返回）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryStatus {
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub max_history: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_undo_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_redo_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_gesture: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct HistoryEntry {
    pub(crate) token: String,
    pub(crate) label: String,
    pub(crate) gesture_id: Option<String>,
    pub(crate) snapshot: Project,
}

/// 封装有界撤销栈、重做栈与 `gesture_id` 合并逻辑，确保所有历史不变量集中受控。
#[derive(Debug, Clone)]
pub(crate) struct HistoryStack {
    max_history: usize,
    undo_stack: VecDeque<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    last_gesture: Option<String>,
    next_undo_seq: u64,
}

impl HistoryStack {
    pub(crate) fn new(max_history: usize) -> Self {
        Self {
            max_history: max_history.max(1),
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            last_gesture: None,
            next_undo_seq: 1,
        }
    }

    pub(crate) fn set_max_history(&mut self, max_history: usize) {
        self.max_history = max_history.max(1);
        while self.undo_stack.len() > self.max_history {
            self.undo_stack.pop_front();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_gesture = None;
    }

    pub(crate) fn status(&self) -> HistoryStatus {
        HistoryStatus {
            undo_depth: self.undo_stack.len(),
            redo_depth: self.redo_stack.len(),
            max_history: self.max_history,
            can_undo: !self.undo_stack.is_empty(),
            can_redo: !self.redo_stack.is_empty(),
            last_undo_label: self.undo_stack.back().map(|entry| entry.label.clone()),
            last_redo_label: self.redo_stack.last().map(|entry| entry.label.clone()),
            last_gesture: self.last_gesture.clone(),
        }
    }

    pub(crate) fn peek_undo(&self) -> Option<&HistoryEntry> {
        self.undo_stack.back()
    }

    pub(crate) fn peek_redo(&self) -> Option<&HistoryEntry> {
        self.redo_stack.last()
    }

    /// 记录一次已通过校验的变更；若满足连续相同 `gesture_id` 条件则复用栈顶基线快照。
    pub(crate) fn record_commit(
        &mut self,
        label: String,
        policy: UndoPolicy,
        gesture_id: Option<&str>,
        previous: Project,
    ) -> String {
        let gesture = gesture_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);

        let coalesce_token = if policy == UndoPolicy::CoalesceByGesture
            && gesture.is_some()
            && self.last_gesture == gesture
        {
            self.undo_stack
                .back()
                .filter(|entry| entry.gesture_id == gesture)
                .map(|entry| entry.token.clone())
        } else {
            None
        };

        if let Some(token) = coalesce_token {
            self.redo_stack.clear();
            return token;
        }

        let token = self.next_token();
        let entry_gesture = if policy == UndoPolicy::CoalesceByGesture {
            gesture
        } else {
            None
        };
        self.push_undo(HistoryEntry {
            token: token.clone(),
            label,
            gesture_id: entry_gesture.clone(),
            snapshot: previous,
        });
        self.redo_stack.clear();
        self.last_gesture = entry_gesture;
        token
    }

    /// 弹出撤销栈顶并与当前工程就地交换，把旧当前工程推入重做栈。
    pub(crate) fn pop_undo(&mut self, current: &mut Project) -> Option<(String, String)> {
        let mut entry = self.undo_stack.pop_back()?;
        std::mem::swap(current, &mut entry.snapshot);
        let token = entry.token.clone();
        let label = entry.label.clone();
        entry.gesture_id = None;
        self.redo_stack.push(entry);
        self.last_gesture = None;
        Some((token, label))
    }

    /// 弹出重做栈顶并与当前工程就地交换，把旧当前工程推回撤销栈。
    pub(crate) fn pop_redo(&mut self, current: &mut Project) -> Option<(String, String)> {
        let mut entry = self.redo_stack.pop()?;
        std::mem::swap(current, &mut entry.snapshot);
        let token = entry.token.clone();
        let label = entry.label.clone();
        entry.gesture_id = None;
        self.push_undo(entry);
        self.last_gesture = None;
        Some((token, label))
    }

    fn push_undo(&mut self, entry: HistoryEntry) {
        self.undo_stack.push_back(entry);
        while self.undo_stack.len() > self.max_history {
            self.undo_stack.pop_front();
        }
    }

    fn next_token(&mut self) -> String {
        let seq = self.next_undo_seq;
        self.next_undo_seq = self.next_undo_seq.saturating_add(1);
        format!("undo-{seq}")
    }
}
