# 参与 Aurtrack 开发

感谢关注与贡献。Aurtrack 处于积极架构搭建阶段，接口仍会演进。

## 许可证

本项目永久采用 **GPL-3.0-or-later**，不使用 CLA（inbound = outbound）。

## 开发环境

- Rust 1.88 或更新（edition 2024）
- Node.js 24 或更新，pnpm 11 或更新
- 本地初始化：

```sh
pnpm install
pnpm exec lefthook install
git config --local core.quotepath false
git config --local i18n.commitEncoding utf-8
git config --local commit.template .gitmessage
```

## 提交前检查

```sh
node scripts/check-guardrails.mjs
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

GitHub Actions 会在 Linux、macOS、Windows 上跑同一套完整检查。

## 提交信息

采用 Conventional Commits：`type(scope): 中文标题`（不超过 60 字符、结尾不加句号）。
完整规则见 [`commitlint.config.mjs`](commitlint.config.mjs) 与 [`AGENTS.md`](AGENTS.md)。
