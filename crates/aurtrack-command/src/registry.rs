use crate::protocol::CommandSpec;
use crate::registry_catalog::COMMAND_REGISTRY;

/// 全部已注册命令的稳定标识常量，避免在分发器与上层调用中硬编码易错字符串。
pub mod cmd_ids {
    pub const SYSTEM_DESCRIBE: &str = "system.describe";
    pub const SYSTEM_NODE_TYPES: &str = "system.node_types";
    pub const SYSTEM_PROJECT_SCHEMA: &str = "system.project_schema";

    pub const PROJECT_CREATE: &str = "project.create";
    pub const PROJECT_TEMPLATES: &str = "project.templates";
    pub const PROJECT_CREATE_FROM_TEMPLATE: &str = "project.create_from_template";
    pub const PROJECT_SUMMARY: &str = "project.summary";
    pub const PROJECT_QUERY: &str = "project.query";
    pub const PROJECT_UPDATE: &str = "project.update";
    pub const PROJECT_SAVE: &str = "project.save";
    pub const PROJECT_OPEN: &str = "project.open";
    pub const PROJECT_EXPORT_ARCHIVE: &str = "project.export_archive";
    pub const PROJECT_IMPORT_ARCHIVE: &str = "project.import_archive";

    pub const TRACK_CREATE: &str = "track.create";
    pub const TRACK_DELETE: &str = "track.delete";
    pub const TRACK_UPDATE: &str = "track.update";
    pub const TRACK_DUPLICATE: &str = "track.duplicate";
    pub const TRACK_REORDER: &str = "track.reorder";
    pub const TRACK_SEND_SET: &str = "track.send_set";
    pub const TRACK_FREEZE: &str = "track.freeze";
    pub const TRACK_UNFREEZE: &str = "track.unfreeze";

    pub const BUS_CREATE: &str = "bus.create";
    pub const BUS_DELETE: &str = "bus.delete";
    pub const BUS_UPDATE: &str = "bus.update";
    pub const BUS_SEND_SET: &str = "bus.send_set";

    pub const DEVICE_ADD_GROUP: &str = "device.add_group";
    pub const DEVICE_ADD_CLAP: &str = "device.add_clap";
    pub const DEVICE_REMOVE: &str = "device.remove";
    pub const DEVICE_SET_PARAM: &str = "device.set_param";
    pub const DEVICE_SET_BYPASS: &str = "device.set_bypass";
    pub const DEVICE_SET_POLYPHONY: &str = "device.set_polyphony";
    pub const DEVICE_REBIND_GROUP: &str = "device.rebind_group";
    pub const DEVICE_REORDER: &str = "device.reorder";
    pub const DEVICE_SET_SIDECHAIN: &str = "device.set_sidechain";

    pub const GROUP_DUPLICATE: &str = "group.duplicate";
    pub const GROUP_SET_GRAPH: &str = "group.set_graph";
    pub const GROUP_ADD_NODE: &str = "group.add_node";
    pub const GROUP_ADD_REPEAT_ZONE: &str = "group.add_repeat_zone";
    pub const GROUP_REMOVE_NODES: &str = "group.remove_nodes";
    pub const GROUP_DUPLICATE_NODES: &str = "group.duplicate_nodes";
    pub const GROUP_SET_NODE_PARAM: &str = "group.set_node_param";
    pub const GROUP_SET_NODE_BYPASS: &str = "group.set_node_bypass";
    pub const GROUP_CONNECT: &str = "group.connect";
    pub const GROUP_DISCONNECT: &str = "group.disconnect";
    pub const GROUP_SET_CONNECTION_MUTED: &str = "group.set_connection_muted";
    pub const GROUP_SET_INTERFACE: &str = "group.set_interface";
    pub const GROUP_WRAP_SELECTION: &str = "group.wrap_selection";
    pub const GROUP_UNWRAP_NODE: &str = "group.unwrap_node";
    pub const GROUP_RESET_BUILTIN: &str = "group.reset_builtin";

    pub const CLIP_CREATE: &str = "clip.create";
    pub const CLIP_DELETE: &str = "clip.delete";
    pub const CLIP_UPDATE: &str = "clip.update";
    pub const CLIP_SPLIT: &str = "clip.split";
    pub const CLIP_DUPLICATE: &str = "clip.duplicate";
    pub const CLIP_CONSOLIDATE: &str = "clip.consolidate";
    pub const CLIP_SLICE_TRANSIENTS: &str = "clip.slice_transients";

    pub const NOTE_ADD: &str = "note.add";
    pub const NOTE_UPDATE: &str = "note.update";
    pub const NOTE_DELETE: &str = "note.delete";
    pub const NOTE_QUANTIZE: &str = "note.quantize";

    pub const MIDI_CC_ADD: &str = "midi_cc.add";
    pub const MIDI_CC_UPDATE: &str = "midi_cc.update";
    pub const MIDI_CC_DELETE: &str = "midi_cc.delete";

    pub const MARKER_CREATE: &str = "marker.create";
    pub const MARKER_UPDATE: &str = "marker.update";
    pub const MARKER_DELETE: &str = "marker.delete";

    pub const TEMPO_CREATE: &str = "tempo.create";
    pub const TEMPO_UPDATE: &str = "tempo.update";
    pub const TEMPO_DELETE: &str = "tempo.delete";
    pub const TIMESIG_SET: &str = "timesig.set";

    pub const AUTOMATION_LANE_CREATE: &str = "automation.lane_create";
    pub const AUTOMATION_LANE_DELETE: &str = "automation.lane_delete";
    pub const AUTOMATION_LANE_SET_ENABLED: &str = "automation.lane_set_enabled";
    pub const AUTOMATION_POINT_ADD: &str = "automation.point_add";
    pub const AUTOMATION_POINT_UPDATE: &str = "automation.point_update";
    pub const AUTOMATION_POINT_DELETE: &str = "automation.point_delete";

    pub const HISTORY_UNDO: &str = "history.undo";
    pub const HISTORY_REDO: &str = "history.redo";
    pub const HISTORY_STATUS: &str = "history.status";
    pub const TRANSACTION_BATCH: &str = "transaction.batch";

    pub const TRANSPORT_PLAY: &str = "transport.play";
    pub const TRANSPORT_STOP: &str = "transport.stop";
    pub const TRANSPORT_SEEK: &str = "transport.seek";
    pub const TRANSPORT_STATE: &str = "transport.state";
    pub const TRANSPORT_AUDITION: &str = "transport.audition";
    pub const TRANSPORT_METRONOME_SET: &str = "transport.metronome_set";

    pub const RECORD_START: &str = "record.start";
    pub const RECORD_STOP: &str = "record.stop";
    pub const RECORD_STATE: &str = "record.state";

    pub const RENDER_WAV: &str = "render.wav";
    pub const RENDER_STEMS: &str = "render.stems";
    pub const MEDIA_IMPORT: &str = "media.import";
    pub const MIDI_IMPORT: &str = "midi.import";
    pub const MIDI_EXPORT: &str = "midi.export";
    pub const PLUGIN_SCAN: &str = "plugin.scan";
    pub const PLUGIN_INSPECT: &str = "plugin.inspect";

    pub const PRESET_EXPORT: &str = "preset.export";
    pub const PRESET_IMPORT: &str = "preset.import";

    pub const EXTENSION_LIST: &str = "extension.list";
    pub const EXTENSION_RUN: &str = "extension.run";
}

/// 返回全量静态命令注册表切片。
pub fn registry() -> &'static [CommandSpec] {
    COMMAND_REGISTRY.as_slice()
}

/// 按精确稳定命令 ID 查找命令规范（如 `"device.add_group"`）。
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    COMMAND_REGISTRY.iter().find(|entry| entry.id == id)
}

/// 按精确 MCP 工具名查表还原命令规范（不做任何脆弱的字符串替换还原）。
pub fn find_by_mcp_name(mcp_name: &str) -> Option<&'static CommandSpec> {
    COMMAND_REGISTRY
        .iter()
        .find(|entry| entry.mcp_name == mcp_name)
}
