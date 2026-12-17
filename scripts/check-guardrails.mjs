#!/usr/bin/env node
// 仓库工程门禁：强制检查单文件行数、lint 继承、禁止屏蔽 too_many_lines 与 unsafe 红线。

import fs from 'node:fs';
import path from 'node:path';

const ROOT = process.cwd();
const MAX_LINES = 600;
const SOURCE_EXTENSIONS = new Set(['.rs', '.ts', '.svelte']);
const IGNORE_DIRS = new Set(['node_modules', 'target', 'dist', 'build', 'gen', '.git']);
const UNSAFE_ALLOWED_CRATES = new Set(['aurtrack-host', 'aurtrack-dsp-jit']);

const errors = [];

function walk(dir, files = []) {
  if (!fs.existsSync(dir)) return files;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (IGNORE_DIRS.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full, files);
    } else {
      files.push(full);
    }
  }
  return files;
}

function rel(filePath) {
  return path.relative(ROOT, filePath).replaceAll('\\', '/');
}

function checkSourceFiles() {
  const roots = ['crates', 'shells', 'ui/src'];
  for (const base of roots) {
    for (const file of walk(path.join(ROOT, base))) {
      const ext = path.extname(file);
      if (!SOURCE_EXTENSIONS.has(ext)) continue;
      // 跳过自动生成的 specta 绑定文件。
      if (file.endsWith('bindings.ts')) continue;
      const content = fs.readFileSync(file, 'utf8');
      const lines = content.split(/\r?\n/).length;
      if (lines > MAX_LINES) {
        errors.push(`${rel(file)} 有 ${lines} 行，超过单文件上限 ${MAX_LINES} 行`);
      }
      if (ext === '.rs' && /#!\[allow\([^)]*clippy::too_many_lines/.test(content)) {
        errors.push(`${rel(file)} 禁止在 crate 顶层屏蔽 clippy::too_many_lines`);
      }
      if (ext === '.rs' && /#\[ignore\s*=\s*"[^"]*不一致/.test(content)) {
        errors.push(`${rel(file)} 存在未修复的“已知不一致”忽略测试`);
      }
    }
  }
}

function checkCargoCrates() {
  for (const base of ['crates', 'shells']) {
    const baseDir = path.join(ROOT, base);
    if (!fs.existsSync(baseDir)) continue;
    for (const entry of fs.readdirSync(baseDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const crateDir = path.join(baseDir, entry.name);
      const manifestPath = path.join(crateDir, 'Cargo.toml');
      if (!fs.existsSync(manifestPath)) continue;
      const manifest = fs.readFileSync(manifestPath, 'utf8');
      if (!/\[lints\]\s*\r?\nworkspace\s*=\s*true/.test(manifest)) {
        errors.push(`${rel(manifestPath)} 缺少 [lints] workspace = true`);
      }
      // 纯 Rust 库 crate 必须声明 #![forbid(unsafe_code)]（CLAP FFI 宿主与测试夹具除外）。
      const isFixture = entry.name.includes('fixture');
      const libPath = path.join(crateDir, 'src', 'lib.rs');
      if (
        base === 'crates' &&
        !UNSAFE_ALLOWED_CRATES.has(entry.name) &&
        !isFixture &&
        fs.existsSync(libPath)
      ) {
        const libContent = fs.readFileSync(libPath, 'utf8');
        if (!/#!\[forbid\(unsafe_code\)\]/.test(libContent)) {
          errors.push(`${rel(libPath)} 必须声明 #![forbid(unsafe_code)]`);
        }
      }
    }
  }
}

checkSourceFiles();
checkCargoCrates();

if (errors.length > 0) {
  console.error('工程门禁未通过：');
  for (const err of errors) {
    console.error(`  - ${err}`);
  }
  process.exit(1);
}

console.log('工程门禁检查通过。');
