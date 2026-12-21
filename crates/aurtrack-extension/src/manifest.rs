use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 扩展权限等级：采用最小权限白名单，严格限制扩展可规划生成的命令集合。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionPermission {
    /// 仅允许只读查询命令，禁止任何工程变更或外部 IO。
    ReadOnly,
    /// 允许只读查询与纯内存文档编辑命令，禁止磁盘读写、录音与插件扫描。
    EditDocument,
    /// 在文档编辑权限基础上额外允许离线渲染与 MIDI 导出命令。
    RenderExport,
}

/// 扩展来源层级：用于标识内置、用户级与工程级扩展及其安全优先级。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionSource {
    Builtin,
    User,
    Project,
}

/// 扩展动作参数的强类型声明与默认值定义。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExtensionParamKind {
    Number {
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
        #[serde(default)]
        step: Option<f64>,
        default: f64,
    },
    Integer {
        #[serde(default)]
        min: Option<i64>,
        #[serde(default)]
        max: Option<i64>,
        default: i64,
    },
    Boolean {
        default: bool,
    },
    String {
        #[serde(default)]
        default: String,
    },
    Enum {
        options: Vec<String>,
        default: String,
    },
}

/// 单个扩展动作参数的元数据规范。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionParamSpec {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub kind: ExtensionParamKind,
}

impl ExtensionParamSpec {
    /// 构造扩展动作参数规范。
    pub fn new(key: impl Into<String>, label: impl Into<String>, kind: ExtensionParamKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            description: String::new(),
            kind,
        }
    }

    /// 设置参数的简体中文补充说明。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
}

/// 声明式宏扩展中的单条命令模板项。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MacroCommandTemplate {
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

impl MacroCommandTemplate {
    /// 构造单条宏命令模板。
    pub fn new(command: impl Into<String>, args: Value) -> Self {
        Self {
            command: command.into(),
            args,
        }
    }
}

/// 扩展动作的实现形态：内置 Rust 生成器、声明式宏模板或隔离外部进程。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExtensionActionKind {
    Builtin,
    Macro {
        commands: Vec<MacroCommandTemplate>,
    },
    Process {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
}

impl ExtensionActionKind {
    /// 返回不含本地路径细节的动作类型标签，用于安全摘要展示。
    pub const fn kind_label(&self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::Macro { .. } => "macro",
            Self::Process { .. } => "process",
        }
    }
}

/// 扩展对外暴露的单个可执行动作定义。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub kind: ExtensionActionKind,
    #[serde(default)]
    pub params: Vec<ExtensionParamSpec>,
}

impl ExtensionAction {
    /// 构造扩展动作定义。
    pub fn new(id: impl Into<String>, label: impl Into<String>, kind: ExtensionActionKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            description: String::new(),
            kind,
            params: Vec::new(),
        }
    }

    /// 设置动作描述信息。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// 绑定动作参数规范列表。
    #[must_use]
    pub fn with_params(mut self, params: Vec<ExtensionParamSpec>) -> Self {
        self.params = params;
        self
    }

    /// 转换为脱敏后的轻量级动作摘要（不暴露进程路径与命令模板实现细节）。
    pub fn to_summary(&self) -> ExtensionActionSummary {
        ExtensionActionSummary {
            id: self.id.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            kind: self.kind.kind_label().to_owned(),
            params: self.params.clone(),
        }
    }
}

/// 扩展清单文件（`manifest.json`）的根数据结构。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub permissions: ExtensionPermission,
    pub actions: Vec<ExtensionAction>,
}

impl ExtensionManifest {
    /// 构造扩展清单。
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
        permissions: ExtensionPermission,
        actions: Vec<ExtensionAction>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            description: String::new(),
            author: String::new(),
            permissions,
            actions,
        }
    }

    /// 设置扩展简介说明。
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// 设置扩展作者信息。
    #[must_use]
    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }
}

/// 已发现并校验通过的扩展记录，附带来源层级与本地根目录（内置扩展为 `None`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveredExtension {
    pub manifest: ExtensionManifest,
    pub source: ExtensionSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_dir: Option<PathBuf>,
}

impl DiscoveredExtension {
    /// 构造已发现扩展记录。
    pub fn new(
        manifest: ExtensionManifest,
        source: ExtensionSource,
        root_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            manifest,
            source,
            root_dir,
        }
    }

    /// 转换为脱敏后的轻量级摘要，供 `extension.list` 与桌面端 UI 使用（不暴露本地路径）。
    pub fn to_summary(&self) -> ExtensionSummary {
        ExtensionSummary {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            version: self.manifest.version.clone(),
            description: self.manifest.description.clone(),
            author: self.manifest.author.clone(),
            source: self.source,
            permissions: self.manifest.permissions,
            actions: self
                .manifest
                .actions
                .iter()
                .map(ExtensionAction::to_summary)
                .collect(),
        }
    }
}

/// 面向 `extension.list` 与桌面端 UI 的脱敏扩展动作摘要（不含本地进程路径）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionActionSummary {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub kind: String,
    #[serde(default)]
    pub params: Vec<ExtensionParamSpec>,
}

/// 面向 `extension.list` 与桌面端 UI 的脱敏扩展摘要（不含本地根目录与进程路径）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExtensionSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub source: ExtensionSource,
    pub permissions: ExtensionPermission,
    #[serde(default)]
    pub actions: Vec<ExtensionActionSummary>,
}
