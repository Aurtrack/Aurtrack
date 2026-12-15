//! CLAP 插件双向参数反馈回流（含单 tick 合并与手势折叠撤销）。

use std::collections::BTreeMap;

use aurtrack_command::{CommandRequest, cmd_ids};
use aurtrack_core::NodeId;
use aurtrack_doc::{DeviceSlot, Project};
use aurtrack_host::{ParamFeedbackEvent, ParamFeedbackKind};
use serde_json::json;

use crate::RuntimeSession;
use crate::config::RuntimeEvent;
use crate::realtime::find_device_slot;

/// 插件回传参数与文档现值的最小有效差值阈值，低于或等于该阈值视为无变化。
const PARAM_EPSILON: f64 = 1e-6;

/// 单条待处理的 CLAP 参数反馈记录（解耦 `#[non_exhaustive]` 宿主事件以支持内部批处理与测试）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FeedbackRecord {
    pub(crate) param_id: u32,
    pub(crate) value: Option<f64>,
    pub(crate) kind: ParamFeedbackKind,
}

impl From<ParamFeedbackEvent> for FeedbackRecord {
    fn from(event: ParamFeedbackEvent) -> Self {
        Self {
            param_id: event.param_id,
            value: event.value,
            kind: event.kind,
        }
    }
}

/// 按 `(slot_id, param_id)` 追踪 CLAP GUI 正在进行的参数拖拽手势标识（`"clap-gui-<seq>"`）。
#[derive(Debug, Default)]
pub(crate) struct ParamFeedbackTracker {
    active_gestures: BTreeMap<(NodeId, u32), String>,
    next_gesture_seq: u64,
}

impl ParamFeedbackTracker {
    pub(crate) fn clear(&mut self) {
        self.active_gestures.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.active_gestures.is_empty()
    }

    pub(crate) fn retain_slots(&mut self, mut keep: impl FnMut(&NodeId) -> bool) {
        self.active_gestures.retain(|(slot_id, _), _| keep(slot_id));
    }

    fn begin_gesture(&mut self, slot_id: &NodeId, param_id: u32) {
        self.next_gesture_seq = self.next_gesture_seq.saturating_add(1);
        let gesture_id = format!("clap-gui-{}", self.next_gesture_seq);
        self.active_gestures
            .insert((slot_id.clone(), param_id), gesture_id);
    }

    fn gesture_id(&self, slot_id: &NodeId, param_id: u32) -> Option<String> {
        self.active_gestures
            .get(&(slot_id.clone(), param_id))
            .cloned()
    }

    fn end_gesture(&mut self, slot_id: &NodeId, param_id: u32) {
        self.active_gestures.remove(&(slot_id.clone(), param_id));
    }
}

impl RuntimeSession {
    /// 排空全部活跃 CLAP 插件回传的参数反馈事件，按槽位与参数合并后写入文档会话。
    ///
    /// - 同一轮询周期内的多次 `Value` 事件仅保留最新有限值；
    /// - `GestureBegin`/`GestureEnd` 区间内共享 `"clap-gui-<seq>"` 手势 ID，在撤销栈中折叠为单步；
    /// - 仅更新文档并广播 `RuntimeEvent::ProjectChanged`，不回写或重建引擎会话以避免反馈环路。
    pub fn poll_plugin_param_feedback(&mut self) -> usize {
        let active_slots = self.gui_registry.active_slots();
        if !self.param_feedback.is_empty() {
            self.param_feedback
                .retain_slots(|slot_id| active_slots.iter().any(|(id, _)| id == slot_id));
        }

        let mut applied = 0_usize;
        for (slot_id, handle) in active_slots {
            let drained = handle.drain_param_feedback();
            if drained.is_empty() {
                continue;
            }
            applied += self
                .apply_feedback_records(&slot_id, drained.into_iter().map(FeedbackRecord::from));
        }
        if applied > 0 {
            self.emit_feedback_project_changed();
        }
        applied
    }

    #[cfg(test)]
    pub(crate) fn apply_param_feedback_batch(
        &mut self,
        slot_id: &NodeId,
        events: &[FeedbackRecord],
    ) -> usize {
        let applied = self.apply_feedback_records(slot_id, events.iter().copied());
        if applied > 0 {
            self.emit_feedback_project_changed();
        }
        applied
    }

    fn apply_feedback_records(
        &mut self,
        slot_id: &NodeId,
        events: impl IntoIterator<Item = FeedbackRecord>,
    ) -> usize {
        let mut pending: BTreeMap<u32, f64> = BTreeMap::new();
        let mut applied = 0_usize;

        for event in events {
            match event.kind {
                ParamFeedbackKind::GestureBegin | ParamFeedbackKind::GestureEnd => {
                    if let Some(value) = pending.remove(&event.param_id)
                        && self.commit_feedback_param(slot_id, event.param_id, value)
                    {
                        applied += 1;
                    }
                    if event.kind == ParamFeedbackKind::GestureBegin {
                        self.param_feedback.begin_gesture(slot_id, event.param_id);
                    } else {
                        self.param_feedback.end_gesture(slot_id, event.param_id);
                    }
                },
                ParamFeedbackKind::Value => {
                    if let Some(value) = event.value
                        && value.is_finite()
                    {
                        pending.insert(event.param_id, value);
                    }
                },
                _ => {},
            }
        }

        for (param_id, value) in pending {
            if self.commit_feedback_param(slot_id, param_id, value) {
                applied += 1;
            }
        }
        applied
    }

    fn commit_feedback_param(&mut self, slot_id: &NodeId, param_id: u32, value: f64) -> bool {
        if !value.is_finite()
            || !should_commit_clap_param(self.doc.project(), slot_id, param_id, value)
        {
            return false;
        }
        let mut request = CommandRequest::new(
            cmd_ids::DEVICE_SET_PARAM,
            json!({
                "device_id": slot_id,
                "param": param_id.to_string(),
                "value": value,
            }),
        );
        if let Some(gesture_id) = self.param_feedback.gesture_id(slot_id, param_id) {
            request = request.with_gesture_id(gesture_id);
        }
        self.doc.execute(request).is_ok()
    }

    fn emit_feedback_project_changed(&mut self) {
        self.events.emit(&RuntimeEvent::ProjectChanged {
            revision: self.doc.revision(),
            reason: cmd_ids::DEVICE_SET_PARAM.to_owned(),
        });
    }
}

fn should_commit_clap_param(
    project: Option<&Project>,
    slot_id: &NodeId,
    param_id: u32,
    value: f64,
) -> bool {
    let Some(project) = project else {
        return false;
    };
    let Some(DeviceSlot::ClapPlugin { params, .. }) = find_device_slot(project, slot_id) else {
        return false;
    };
    params
        .get(&param_id)
        .is_none_or(|&current| (current - value).abs() > PARAM_EPSILON)
}
