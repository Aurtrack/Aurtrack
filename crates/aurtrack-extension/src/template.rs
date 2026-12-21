use std::collections::{BTreeMap, BTreeSet};

use aurtrack_command::CommandRequest;
use serde_json::{Map, Number, Value};

use crate::error::ExtensionError;
use crate::manifest::{ExtensionParamKind, ExtensionParamSpec, MacroCommandTemplate};

/// 依据动作参数规范补齐默认值并强类型校验调用方传入参数，拒绝未知键与越界数值。
pub fn resolve_params(
    specs: &[ExtensionParamSpec],
    provided: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, ExtensionError> {
    let known_keys: BTreeSet<&str> = specs.iter().map(|spec| spec.key.as_str()).collect();
    for key in provided.keys() {
        if !known_keys.contains(key.as_str()) {
            return Err(ExtensionError::InvalidParam(format!(
                "包含未声明的未知参数 `{key}`"
            )));
        }
    }

    let mut resolved = BTreeMap::new();
    for spec in specs {
        let value = match provided.get(&spec.key) {
            Some(raw) => validate_provided_param(&spec.key, &spec.kind, raw)?,
            None => default_param_value(&spec.key, &spec.kind)?,
        };
        resolved.insert(spec.key.clone(), value);
    }
    Ok(resolved)
}

/// 递归渲染声明式宏命令模板列表，将 `{{var}}` 替换为强类型 JSON 值或字符串插值结果。
pub fn render_macro_commands(
    templates: &[MacroCommandTemplate],
    vars: &BTreeMap<String, Value>,
) -> Result<Vec<CommandRequest>, ExtensionError> {
    let mut requests = Vec::with_capacity(templates.len());
    for tpl in templates {
        if tpl.command.trim().is_empty() {
            return Err(ExtensionError::TemplateError(
                "宏模板中的命令 ID 不能为空".to_owned(),
            ));
        }
        let rendered_args = if tpl.args.is_null() {
            Value::Object(Map::new())
        } else {
            render_value(&tpl.args, vars)?
        };
        requests.push(CommandRequest::new(tpl.command.clone(), rendered_args));
    }
    Ok(requests)
}

fn default_param_value(key: &str, kind: &ExtensionParamKind) -> Result<Value, ExtensionError> {
    match kind {
        ExtensionParamKind::Number { default, .. } => Number::from_f64(*default)
            .map(Value::Number)
            .ok_or_else(|| {
                ExtensionError::InvalidParam(format!("参数 `{key}` 的默认浮点值非法：{default}"))
            }),
        ExtensionParamKind::Integer { default, .. } => Ok(Value::from(*default)),
        ExtensionParamKind::Boolean { default } => Ok(Value::Bool(*default)),
        ExtensionParamKind::String { default } | ExtensionParamKind::Enum { default, .. } => {
            Ok(Value::String(default.clone()))
        },
    }
}

fn validate_provided_param(
    key: &str,
    kind: &ExtensionParamKind,
    raw: &Value,
) -> Result<Value, ExtensionError> {
    match kind {
        ExtensionParamKind::Number { min, max, .. } => {
            let Some(num) = raw.as_f64() else {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 须为数值类型"
                )));
            };
            if !num.is_finite() {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 须为有限实数"
                )));
            }
            if let Some(lo) = *min
                && num < lo
            {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 数值 {num} 小于下限 {lo}"
                )));
            }
            if let Some(hi) = *max
                && num > hi
            {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 数值 {num} 大于上限 {hi}"
                )));
            }
            Number::from_f64(num).map(Value::Number).ok_or_else(|| {
                ExtensionError::InvalidParam(format!("参数 `{key}` 数值无法表示为 JSON 数字"))
            })
        },
        ExtensionParamKind::Integer { min, max, .. } => {
            let Some(num) = raw.as_i64() else {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 须为整数类型"
                )));
            };
            if let Some(lo) = *min
                && num < lo
            {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 整数值 {num} 小于下限 {lo}"
                )));
            }
            if let Some(hi) = *max
                && num > hi
            {
                return Err(ExtensionError::InvalidParam(format!(
                    "参数 `{key}` 整数值 {num} 大于上限 {hi}"
                )));
            }
            Ok(Value::from(num))
        },
        ExtensionParamKind::Boolean { .. } => raw
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| ExtensionError::InvalidParam(format!("参数 `{key}` 须为布尔类型"))),
        ExtensionParamKind::String { .. } => raw
            .as_str()
            .map(|text| Value::String(text.to_owned()))
            .ok_or_else(|| ExtensionError::InvalidParam(format!("参数 `{key}` 须为字符串类型"))),
        ExtensionParamKind::Enum { options, .. } => {
            let Some(text) = raw.as_str() else {
                return Err(ExtensionError::InvalidParam(format!(
                    "枚举参数 `{key}` 须为字符串类型"
                )));
            };
            if !options.iter().any(|opt| opt == text) {
                return Err(ExtensionError::InvalidParam(format!(
                    "枚举参数 `{key}` 不支持取值 `{text}`"
                )));
            }
            Ok(Value::String(text.to_owned()))
        },
    }
}

fn render_value(value: &Value, vars: &BTreeMap<String, Value>) -> Result<Value, ExtensionError> {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(value.clone()),
        Value::String(text) => render_string(text, vars),
        Value::Array(items) => {
            let mut rendered = Vec::with_capacity(items.len());
            for item in items {
                rendered.push(render_value(item, vars)?);
            }
            Ok(Value::Array(rendered))
        },
        Value::Object(map) => {
            let mut rendered = Map::with_capacity(map.len());
            for (k, v) in map {
                rendered.insert(k.clone(), render_value(v, vars)?);
            }
            Ok(Value::Object(rendered))
        },
    }
}

fn render_string(text: &str, vars: &BTreeMap<String, Value>) -> Result<Value, ExtensionError> {
    if let Some(inner) = text
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
        && !inner.contains("{{")
        && !inner.contains("}}")
    {
        let var_name = inner.trim();
        if var_name.is_empty() {
            return Err(ExtensionError::TemplateError(
                "模板占位符 `{{}}` 变量名不能为空".to_owned(),
            ));
        }
        return vars
            .get(var_name)
            .cloned()
            .ok_or_else(|| ExtensionError::TemplateError(format!("模板变量 `{var_name}` 未定义")));
    }

    if !text.contains("{{") {
        return Ok(Value::String(text.to_owned()));
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(rel_start) = text[cursor..].find("{{") {
        let start = cursor + rel_start;
        out.push_str(&text[cursor..start]);

        let body_start = start + 2;
        let Some(rel_end) = text[body_start..].find("}}") else {
            return Err(ExtensionError::TemplateError(format!(
                "模板字符串 `{text}` 存在未闭合的 `{{{{` 占位符"
            )));
        };
        let end = body_start + rel_end;
        let var_name = text[body_start..end].trim();
        if var_name.is_empty() {
            return Err(ExtensionError::TemplateError(
                "模板占位符 `{{}}` 变量名不能为空".to_owned(),
            ));
        }
        let Some(val) = vars.get(var_name) else {
            return Err(ExtensionError::TemplateError(format!(
                "模板变量 `{var_name}` 未定义"
            )));
        };
        out.push_str(&stringify_value(val));
        cursor = end + 2;
    }
    out.push_str(&text[cursor..]);
    Ok(Value::String(out))
}

fn stringify_value(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            value.to_string()
        },
    }
}
