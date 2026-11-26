# ADR 0000：仓库约定与工程门禁

- **状态：** 已接受
- **日期：** 2026-11-26

## 背景

开源音频工作站涉及实时线程、跨平台构建、插件 FFI 与复杂前端交互。仅靠文档约定无法阻止单文件膨胀、跨层耦合或测试退化，必须把底线落进自动化工具。

## 决定

1. **许可证**：永久采用 `GPL-3.0-or-later`，不设 CLA，通过 `deny.toml` 审计第三方依赖许可证。
2. **语言策略**：文档、注释、提交标题/正文与用户错误提示使用简体中文；代码标识符、协议字段、CLI 参数与文件路径保持英文。
3. **提交规范**：遵循 Conventional Commits（`type(scope): 中文标题`），由 `commitlint` 与 GitHub Actions 校验；每次合入 `main` 必须编译通过且测试全绿。
4. **自动化工程门禁**：
   - 跨平台 CI（Linux / macOS / Windows）执行 `fmt`、`clippy -D warnings`、`test`、`cargo-deny` 与前端检查；
   - `scripts/check-guardrails.mjs` 强制检查：单文件不超过 600 行、禁止 crate 顶层关闭 `clippy::too_many_lines`、所有 crate 必须继承 `[workspace.lints]`、纯 Rust crate 必须开启 `#![forbid(unsafe_code)]`。

## 后果

初期拆分模块会多一点样板，但能从根源杜绝巨石单文件、未激活的 lint 与隐形技术债。
