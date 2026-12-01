## 变更摘要

<!-- 简要说明本次 PR 解决的问题、核心设计取舍与测试覆盖 -->

## 检查清单

- [ ] 提交标题符合 `type(scope): 简短中文标题`（见 `commitlint.config.mjs`）
- [ ] 已运行 `node scripts/check-guardrails.mjs` 且全部文件 ≤ 600 行、未破坏 Crate 边界
- [ ] 已运行 `cargo fmt --all -- --check` 与 `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] 已运行 `cargo test --workspace`（如改 `shells/desktop` 契约已同步 `ui/src/lib/bindings.ts`）
- [ ] 如改前端代码，已运行 `pnpm --dir ui check`、`pnpm --dir ui test` 与 `pnpm --dir ui build`
- [ ] 确认本贡献按项目许可证 **GPL-3.0-or-later** 发布
